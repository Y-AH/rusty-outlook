//! One command per user intent. Unknown write outcomes are never retryable reads.
use super::*;
use outlook_core::compose::Draft;
use wire::compose::{self as wire_mail, Operation};

#[derive(Clone, PartialEq, Eq)]
pub struct Version {
    pub item: ItemId,
    pub(crate) change_key: String,
    pub conversation: ConversationId,
    pub(crate) internet_id: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SavedDraft {
    pub version: Version,
    pub draft: Draft,
    pub attachments: Vec<outlook_core::Attachment>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum DraftCommand {
    Open(ConversationId, ItemId),
    Save(Draft, Option<Version>),
    Discard(Version),
    Send(SavedDraft),
    CheckSent(Version),
}

impl std::fmt::Debug for DraftCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DraftCommand")
    }
}

pub enum DraftResult {
    Opened(SavedDraft),
    Saved(SavedDraft),
    ReviewAttachments(SavedDraft),
    Discarded,
    Sent,
    Submitted,
    Uncertain,
    Rejected,
    LabelPolicyUnavailable,
    Conflict,
    Unavailable,
}

impl Startup {
    pub(crate) fn folder_for(&self, role: FolderRole) -> Result<&FolderId> {
        let mut ids = self
            .roles
            .iter()
            .filter_map(|(id, r)| (*r == role).then_some(id));
        let one = ids.next().ok_or(Error::Checkpoint)?;
        if ids.next().is_some() {
            return Err(Error::Checkpoint);
        }
        Ok(one)
    }
}

impl<T: Transport> Service<T> {
    pub(crate) fn inspect(&mut self, key: &ItemId) -> Result<Value> {
        let data = self.transport.compose(Operation::Inspect(key))?;
        Ok(wire_mail::inspected(&data, key)?.clone())
    }

    pub(crate) fn read_draft(&mut self, key: &ItemId, folder: &FolderId) -> Result<SavedDraft> {
        wire_mail::draft(&self.inspect(key)?, folder, &self.identity.address)
    }

    pub(crate) fn current_draft(&mut self, v: &Version, folder: &FolderId) -> Result<SavedDraft> {
        let saved = self.read_draft(&v.item, folder)?;
        if &saved.version != v {
            return Err(Error::Checkpoint);
        }
        Ok(saved)
    }

    fn sent_copy(&mut self, version: &Version, sent: &FolderId) -> Result<bool> {
        // Immutable Id is requested on every operation. Some stores assign
        // a new ID on submission. Only follow an exact message ID in that case.
        match self.inspect(&version.item) {
            Ok(item) if wire_mail::located(&item, sent, false) => return Ok(true),
            Ok(_) | Err(Error::Protocol | Error::Checkpoint) => (),
            Err(e) => return Err(e),
        }
        let Some(message_id) = version.internet_id.as_ref() else {
            return Ok(false);
        };
        let data = self.optional(Read::Thread(&version.conversation, None))?;
        let messages = wire::thread(&data, &version.conversation, &[])?;
        Ok(messages.nodes.iter().any(|node| {
            node.message.as_str() == message_id
                && messages.items.iter().any(|item| {
                    node.items.contains(&item.id)
                        && item.folder.as_ref() == Some(sent)
                        && item.details.is_draft == Some(false)
                })
        }))
    }

    fn compose(&mut self, mail: &Mailbox, command: &DraftCommand) -> Result<DraftResult> {
        if mail.account() != &self.identity.account || mail.id() != &self.identity.mailbox {
            return Err(Error::Identity);
        }
        if self.capabilities.lists != Access::Verified {
            return Err(Error::ReadUnavailable);
        }
        let startup = self.checked_startup()?;
        let drafts = startup.folder_for(FolderRole::Drafts)?;
        let mut dispatched = false;
        let mut accepted = false;
        let outcome = (|| {
            match command {
                DraftCommand::Open(conversation, id) => {
                    if !mail.thread(conversation).is_some_and(|t| {
                        t.items().iter().any(|i| {
                            i.id == *id
                                && i.folder.as_ref() == Some(drafts)
                                && i.details.is_draft == Some(true)
                        })
                    }) {
                        return Err(Error::Checkpoint);
                    }
                    let saved = self.read_draft(id, drafts)?;
                    if &saved.version.conversation != conversation {
                        return Err(Error::Checkpoint);
                    }
                    Ok(DraftResult::Opened(saved))
                }
                DraftCommand::Save(draft, previous) => {
                    draft.validate(false).map_err(|_| Error::Checkpoint)?;
                    let mut expected_files = Vec::new();
                    let mut created_key = None;
                    let key = if let Some(version) = previous {
                        expected_files = self.current_draft(version, drafts)?.attachments;
                        dispatched = true;
                        let data = self.transport.compose(Operation::Update(draft, version))?;
                        let id = wire_mail::saved_id(&data, "UpdateItem")?;
                        if id != version.item {
                            return Err(Error::Protocol);
                        }
                        id
                    } else {
                        let source = if let Some((_, id)) = &draft.reference {
                            let item = self.inspect(id)?;
                            let v = wire_mail::version(&item)?;
                            if item["IsDraft"] != false
                                || !mail.thread(&v.conversation).is_some_and(|t| {
                                    t.items().iter().any(|i| {
                                        i.id == *id
                                            && i.folder.as_ref().is_some_and(|f| {
                                                wire_mail::located(&item, f, false)
                                            })
                                    })
                                })
                            {
                                return Err(Error::Checkpoint);
                            }
                            Some(v)
                        } else {
                            None
                        };
                        dispatched = true;
                        let data = self.transport.compose(Operation::Create(
                            draft,
                            drafts,
                            source.as_ref().map(|v| v.change_key.as_str()),
                        ))?;
                        let id = wire_mail::saved_id(&data, "CreateItem")?;
                        created_key = wire_mail::result(&data, "CreateItem")?["Items"][0]["ItemId"]
                            ["ChangeKey"]
                            .as_str()
                            .map(String::from);
                        id
                    };
                    let mut saved = self.read_draft(&key, drafts)?;
                    let response = previous.is_none() && draft.reference.is_some();
                    if response && created_key.as_ref() != Some(&saved.version.change_key) {
                        return Err(Error::Checkpoint);
                    }
                    // A smart response may inherit inline or regular files.
                    // Surface them for explicit removal without a cascade of writes.
                    let inherited = response && !saved.attachments.is_empty();
                    if inherited {
                        expected_files = saved.attachments.clone();
                    }
                    if saved.attachments != expected_files {
                        return Err(Error::Checkpoint);
                    }
                    // Smart responses may append extra history. Restore exactly
                    // the editor's reviewed text and explicit recipients.
                    if response && !same_content(draft, &saved.draft) {
                        let data = self
                            .transport
                            .compose(Operation::Update(draft, &saved.version))?;
                        if wire_mail::saved_id(&data, "UpdateItem")? != key {
                            return Err(Error::Protocol);
                        }
                        saved = self.read_draft(&key, drafts)?;
                    }
                    if !same_content(draft, &saved.draft) || saved.attachments != expected_files {
                        return Err(Error::Checkpoint);
                    }
                    Ok(if inherited {
                        DraftResult::ReviewAttachments(saved)
                    } else {
                        DraftResult::Saved(saved)
                    })
                }
                DraftCommand::Discard(v) => {
                    self.current_draft(v, drafts)?;
                    dispatched = true;
                    let data = self.transport.compose(Operation::Discard(v))?;
                    wire_mail::result(&data, "DeleteItem")?;
                    Ok(DraftResult::Discarded)
                }
                DraftCommand::Send(saved) => {
                    let v = &saved.version;
                    saved.draft.validate(true).map_err(|_| Error::Checkpoint)?;
                    let sent = startup.folder_for(FolderRole::Sent)?;
                    if self.current_draft(v, drafts)? != *saved {
                        return Err(Error::Checkpoint);
                    }
                    dispatched = true;
                    let response = self
                        .transport
                        .compose(Operation::Send(&saved.draft, v, sent))
                        .and_then(|data| {
                            wire_mail::result(&data, "UpdateItem")?;
                            Ok(())
                        });
                    match response {
                        Ok(()) => accepted = true,
                        Err(Error::Http(400) | Error::Http(413)) => {
                            return Ok(DraftResult::Rejected);
                        }
                        Err(
                            Error::Offline
                            | Error::Protocol
                            | Error::Http(_)
                            | Error::WriteUnconfirmed,
                        ) => (),
                        Err(e) => return Err(e),
                    }
                    if self.sent_copy(v, sent)? {
                        Ok(DraftResult::Sent)
                    } else if accepted {
                        Ok(DraftResult::Submitted)
                    } else {
                        Ok(DraftResult::Uncertain)
                    }
                }
                DraftCommand::CheckSent(v) => Ok(
                    if self.sent_copy(v, startup.folder_for(FolderRole::Sent)?)? {
                        DraftResult::Sent
                    } else {
                        DraftResult::Uncertain
                    },
                ),
            }
        })();
        let result = match outcome {
            Ok(result) => result,
            Err(
                e @ (Error::Protocol
                | Error::Checkpoint
                | Error::Offline
                | Error::ReadUnavailable
                | Error::Http(_)
                | Error::WriteUnconfirmed),
            ) => {
                if accepted {
                    DraftResult::Submitted
                } else if dispatched {
                    DraftResult::Uncertain
                } else if e == Error::Checkpoint {
                    DraftResult::Conflict
                } else {
                    DraftResult::Unavailable
                }
            }
            Err(e) => return Err(e),
        };
        self.verify()?;
        Ok(result)
    }
}

fn same_content(a: &Draft, b: &Draft) -> bool {
    a.subject == b.subject
        && a.body.trim_end_matches(['\r', '\n']) == b.body.trim_end_matches(['\r', '\n'])
        && a.validate(false) == b.validate(false)
}

impl Session {
    /// The mailbox endpoint can accept mail without performing Outlook's
    /// mandatory sensitivity-label checks. Do not infer permission from that.
    pub const fn supports_label_policy() -> bool {
        false
    }

    pub fn compose(&mut self, mail: &Mailbox, command: &DraftCommand) -> Result<DraftResult> {
        if matches!(command, DraftCommand::Send(_)) && !Self::supports_label_policy() {
            return Ok(DraftResult::LabelPolicyUnavailable);
        }
        self.service.compose(mail, command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{page, single, startup};
    use serde_json::json;
    struct Mail {
        replies: std::collections::VecDeque<Result<Value>>,
        writes: Vec<Value>,
    }

    impl Transport for Mail {
        fn read(&mut self, read: Read<'_>) -> Result<Value> {
            match read {
                Read::Startup => {
                    let mut s = startup();
                    let f = s["findFolders"]["Body"]["ResponseMessages"]["Items"][0]["RootFolder"]
                        ["Folders"]
                        .as_array_mut()
                        .unwrap();
                    for role in ["drafts", "sentitems"] {
                        f.push(json!({"FolderId":{"Id":role},"DistinguishedFolderId":role,"FolderClass":"IPF.Note"}));
                    }
                    Ok(s)
                }
                Read::Page(..) => Ok(page()),
                _ => panic!("unexpected read"),
            }
        }
        fn compose(&mut self, op: Operation<'_>) -> Result<Value> {
            let request = op.request()?;
            if request["action"] != "GetItem" {
                self.writes.push(request["body"]["Body"].clone());
            }
            self.replies.pop_front().expect("unexpected dispatch")
        }
    }
    fn item(folder: &str, key: &str) -> Value {
        single(
            json!({"__type":"ItemInfoResponseMessage:#Exchange","Items":[{
                "__type":"Message:#Exchange","IsDraft":folder=="drafts","ItemId":{"Id":"D","ChangeKey":key},
                "ParentFolderId":{"Id":folder},"ConversationId":{"Id":"C"},
                "ToRecipients":[{"EmailAddress":"alex@example.invalid"}],"Subject":"draft",
                "Body":{"BodyType":"Text","Value":"body"}
            }]}),
        )
    }
    fn write(kind: &str) -> Value {
        single(
            json!({"__type":format!("{kind}ResponseMessage:#Exchange"),"Items":[{"ItemId":{"Id":"D"}}]}),
        )
    }
    fn edit() -> Draft {
        Draft {
            to: "alex@example.invalid".into(),
            subject: "draft".into(),
            body: "body".into(),
            ..Draft::default()
        }
    }
    #[test]
    fn save_updates_exact_version_and_ambiguous_delivery_only_checks_sent() {
        for folder in ["sentitems", "drafts"] {
            let fake = Mail {
                writes: vec![],
                replies: [
                    Ok(write("CreateItem")),
                    Ok(item("drafts", "one")),
                    Ok(item("drafts", "one")),
                    Ok(write("UpdateItem")),
                    Ok(item("drafts", "two")),
                    Ok(item("drafts", "two")),
                    Err(Error::Offline),
                    Ok(item(folder, "three")),
                    Ok(item("sentitems", "three")),
                ]
                .into(),
            };
            let (mut service, inbox) = Service::connect(fake).unwrap();
            let mut run = |command| service.compose(&inbox.mail, &command).unwrap();
            let DraftResult::Saved(first) = run(DraftCommand::Save(edit(), None)) else {
                panic!()
            };
            let DraftResult::Saved(next) = run(DraftCommand::Save(edit(), Some(first.version)))
            else {
                panic!()
            };
            let result = run(DraftCommand::Send(next.clone()));
            assert_eq!(matches!(result, DraftResult::Sent), folder == "sentitems");
            assert_eq!(matches!(result, DraftResult::Uncertain), folder == "drafts");
            assert!(matches!(
                run(DraftCommand::CheckSent(next.version)),
                DraftResult::Sent
            ));
            let w = &service.transport.writes;
            assert_eq!(w.len(), 3);
            assert_eq!(w[0]["MessageDisposition"], "SaveOnly");
            assert_eq!(w[1]["MessageDisposition"], "SaveOnly");
            assert_eq!(w[1]["ItemChanges"][0]["ItemId"]["ChangeKey"], "one");
            assert_eq!(w[2]["ItemChanges"][0]["ItemId"]["ChangeKey"], "two");
            assert_eq!(w[2]["MessageDisposition"], "SendAndSaveCopy");
            assert_eq!(w[2]["SendOnNotFoundError"], false);
        }
    }
    #[test]
    fn conflicting_draft_blocks_send_and_discard() {
        let fake = Mail {
            writes: vec![],
            replies: [Ok(item("drafts", "new")), Ok(item("drafts", "new"))].into(),
        };
        let (mut service, inbox) = Service::connect(fake).unwrap();
        let saved = wire_mail::draft(
            &item("drafts", "old")["Body"]["ResponseMessages"]["Items"][0]["Items"][0],
            &"drafts".parse().unwrap(),
            &inbox.address,
        )
        .unwrap();
        for command in [
            DraftCommand::Send(saved.clone()),
            DraftCommand::Discard(saved.version),
        ] {
            assert!(matches!(
                service.compose(&inbox.mail, &command),
                Ok(DraftResult::Conflict)
            ));
        }
        assert!(service.transport.writes.is_empty());
    }
    #[test]
    fn failed_draft_readback_is_uncertain_and_never_recreates() {
        let fake = Mail {
            writes: vec![],
            replies: [Ok(write("CreateItem")), Err(Error::Offline)].into(),
        };
        let (mut service, inbox) = Service::connect(fake).unwrap();
        let result = service
            .compose(&inbox.mail, &DraftCommand::Save(edit(), None))
            .unwrap();
        assert!(matches!(result, DraftResult::Uncertain));
        assert_eq!(service.transport.writes.len(), 1);
    }

    #[test]
    fn live_submission_requires_label_policy_support() {
        assert!(!Session::supports_label_policy());
    }

    #[test]
    fn response_creation_keeps_source_and_never_sends() {
        use outlook_core::compose::Response;
        for (kind, tag) in [
            (Response::Reply, "ReplyToItem"),
            (Response::ReplyAll, "ReplyAllToItem"),
            (Response::Forward, "ForwardItem"),
        ] {
            let mut draft = edit();
            draft.reference = Some((kind, "Message".parse().unwrap()));
            let request = Operation::Create(&draft, &"d".parse().unwrap(), Some("v"))
                .request()
                .unwrap();
            let b = &request["body"]["Body"];
            assert_eq!(b["MessageDisposition"], "SaveOnly");
            assert_eq!(b["Items"][0]["__type"], format!("{tag}:#Exchange"));
            assert_eq!(b["Items"][0]["ReferenceItemId"]["ChangeKey"], "v");
            assert!(b["Items"][0]["Attachments"].is_null());
            assert_eq!(b["SuppressMarkAsReadOnReplyOrForward"], true);
        }
    }
}
