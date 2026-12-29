//! User-selected files only. Downloads never follow attachment or message URLs.
use super::*;
use base64::prelude::*;
use outlook_core::{Attachment, AttachmentId};
use std::{
    fs::File,
    io::{Read as _, Write},
    path::{Path, PathBuf},
};
use wire::compose::{Operation, result};

const UPLOAD: u64 = 10 * 1024 * 1024;
pub const MAX_ATTACHMENT_BYTES: u64 = 25 * 1024 * 1024;
const MAX_DOWNLOAD_B64: usize = 35_000_000;

#[derive(Clone, PartialEq, Eq)]
pub enum Transfer {
    Upload(SavedDraft, PathBuf),
    Remove(SavedDraft, AttachmentId),
    Download(ConversationId, ItemId, AttachmentId, PathBuf),
}

impl std::fmt::Debug for Transfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Transfer")
    }
}

pub enum TransferResult {
    Changed(Box<SavedDraft>),
    Downloaded,
    Cancelled,
    Exists,
    Size,
    Failed,
    Uncertain,
}

pub fn safe_name(value: &str) -> String {
    let name = value.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut safe = String::new();
    for c in name.chars() {
        if safe.len() + c.len_utf8() > 200 {
            break;
        }
        if c.is_control()
            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|':'|'*'|'?'|'"'|'<'|'>'|'|')
        {
            safe.push('_');
        } else {
            safe.push(c);
        }
    }
    let safe = safe.trim_matches([' ', '.']);
    if safe.is_empty() {
        "attachment".into()
    } else {
        safe.to_owned()
    }
}

fn upload_file(path: &Path) -> std::result::Result<(String, Vec<u8>), TransferResult> {
    use rustix::fs::{Mode, OFlags, open};
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(TransferResult::Failed)?;
    let file = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| TransferResult::Failed)?,
    );
    let meta = file.metadata().map_err(|_| TransferResult::Failed)?;
    if !meta.is_file() {
        return Err(TransferResult::Failed);
    }
    if meta.len() > UPLOAD {
        return Err(TransferResult::Size);
    }
    let mut bytes = vec![];
    file.take(UPLOAD + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| TransferResult::Failed)?;
    if bytes.len() as u64 != meta.len() {
        return Err(TransferResult::Failed);
    }
    Ok((safe_name(name), bytes))
}

fn publish(path: &Path, bytes: &[u8], cancel: &impl Fn() -> bool) -> TransferResult {
    if cancel() {
        return TransferResult::Cancelled;
    }
    let Some(dir) = path.parent() else {
        return TransferResult::Failed;
    };
    let Ok(mut file) = tempfile::NamedTempFile::new_in(dir) else {
        return TransferResult::Failed;
    };
    if file.write_all(bytes).is_err() || file.as_file().sync_all().is_err() {
        return TransferResult::Failed;
    }
    if cancel() {
        return TransferResult::Cancelled;
    }
    match file.persist_noclobber(path) {
        Ok(_) => TransferResult::Downloaded,
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => TransferResult::Exists,
        Err(_) => TransferResult::Failed,
    }
}

fn file_id<'a>(reply: &'a Value, kind: &str) -> Result<(&'a Value, AttachmentId)> {
    let msg = result(reply, kind)?;
    let Some([file]) = msg["Attachments"].as_array().map(Vec::as_slice) else {
        return Err(Error::Protocol);
    };
    if file["__type"] != "FileAttachment:#Exchange" {
        return Err(Error::Protocol);
    }
    Ok((
        file,
        file["AttachmentId"]["Id"]
            .as_str()
            .ok_or(Error::Protocol)?
            .parse()
            .map_err(|_| Error::Protocol)?,
    ))
}

fn belongs(files: &[Attachment], id: &AttachmentId) -> bool {
    files.iter().filter(|a| a.id.as_ref() == Some(id)).count() == 1
}

impl<T: Transport> Service<T> {
    fn download(
        &mut self,
        mail: &Mailbox,
        task: &Transfer,
        cancel: &impl Fn() -> bool,
    ) -> Result<TransferResult> {
        let Transfer::Download(conversation, key, id, path) = task else {
            return Err(Error::Protocol);
        };
        let Some(item) = mail
            .thread(conversation)
            .and_then(|t| t.items().iter().find(|i| i.id == *key))
        else {
            return Err(Error::Checkpoint);
        };
        let files = item.details.attachments.as_deref().unwrap_or_default();
        if !belongs(files, id) {
            return Err(Error::Checkpoint);
        }
        if path.symlink_metadata().is_ok() {
            return Ok(TransferResult::Exists);
        }
        let fresh = self.inspect(key)?;
        let files = wire::details(&fresh).attachments.unwrap_or_default();
        if fresh["ConversationId"]["Id"] != conversation.as_str()
            || !item
                .folder
                .as_ref()
                .is_some_and(|f| fresh["ParentFolderId"]["Id"] == f.as_str())
            || !belongs(&files, id)
        {
            return Err(Error::Checkpoint);
        }
        if files
            .iter()
            .any(|a| a.id.as_ref() == Some(id) && a.size.is_some_and(|n| n > MAX_ATTACHMENT_BYTES))
        {
            return Ok(TransferResult::Size);
        }
        if cancel() {
            return Ok(TransferResult::Cancelled);
        }
        let reply = self.transport.compose(Operation::Download(id))?;
        if reply["tooLarge"] == true {
            return Ok(TransferResult::Size);
        }
        let encoded = reply["Content"].as_str().ok_or(Error::Protocol)?;
        if encoded.len() > MAX_DOWNLOAD_B64 {
            return Ok(TransferResult::Size);
        }
        let bytes = BASE64_STANDARD
            .decode(encoded)
            .map_err(|_| Error::Protocol)?;
        if bytes.len() as u64 > MAX_ATTACHMENT_BYTES {
            return Ok(TransferResult::Size);
        }
        self.verify()?;
        Ok(publish(path, &bytes, cancel))
    }

    fn transfer(
        &mut self,
        mail: &Mailbox,
        task: &Transfer,
        cancel: impl Fn() -> bool,
    ) -> Result<TransferResult> {
        if mail.account() != &self.identity.account || mail.id() != &self.identity.mailbox {
            return Err(Error::Identity);
        }
        if cancel() {
            return Ok(TransferResult::Cancelled);
        }
        let startup = self.checked_startup()?;
        let mut dispatched = false;
        let outcome = (|| {
            let saved = match task {
                Transfer::Download(..) => return self.download(mail, task, &cancel),
                Transfer::Upload(s, _) | Transfer::Remove(s, _) => s,
            };
            let folder = startup.folder_for(FolderRole::Drafts)?;
            if self.current_draft(&saved.version, folder)? != *saved {
                return Err(Error::Checkpoint);
            }
            let mut expected = saved.attachments.clone();
            let added = match task {
                Transfer::Upload(_, path) => {
                    let (name, bytes) = match upload_file(path) {
                        Ok(v) => v,
                        Err(e) => return Ok(e),
                    };
                    if cancel() {
                        return Ok(TransferResult::Cancelled);
                    }
                    if expected.len() >= 100 {
                        return Ok(TransferResult::Size);
                    }
                    dispatched = true;
                    let data =
                        self.transport
                            .compose(Operation::Upload(&saved.version, &name, &bytes))?;
                    let (_, key) = file_id(&data, "CreateAttachment")?;
                    Some((key, name))
                }
                Transfer::Remove(_, id) => {
                    if !belongs(&expected, id) {
                        return Err(Error::Checkpoint);
                    }
                    expected.retain(|f| f.id.as_ref() != Some(id));
                    if cancel() {
                        return Ok(TransferResult::Cancelled);
                    }
                    dispatched = true;
                    let data = self.transport.compose(Operation::Remove(id))?;
                    result(&data, "DeleteAttachment")?;
                    None
                }
                Transfer::Download(..) => unreachable!(),
            };
            let fresh = self.read_draft(&saved.version.item, folder)?;
            let mut remaining = fresh.attachments.clone();
            if let Some((key, name)) = added {
                if !belongs(&remaining, &key) {
                    return Err(Error::Checkpoint);
                }
                remaining.retain(|a| a.id.as_ref() != Some(&key) || a.name != name || a.inline);
            }
            if fresh.draft != saved.draft || remaining != expected {
                return Err(Error::Checkpoint);
            }
            self.verify()?;
            Ok(TransferResult::Changed(Box::new(fresh)))
        })();
        match outcome {
            Err(
                Error::Checkpoint
                | Error::Http(_)
                | Error::Protocol
                | Error::Offline
                | Error::ReadUnavailable,
            ) => {
                self.verify()?;
                Ok(if dispatched {
                    TransferResult::Uncertain
                } else if cancel() {
                    TransferResult::Cancelled
                } else {
                    TransferResult::Failed
                })
            }
            other => other,
        }
    }
}

impl Session {
    pub fn transfer(
        &mut self,
        mail: &Mailbox,
        task: &Transfer,
        cancel: impl Fn() -> bool,
    ) -> Result<TransferResult> {
        self.service.transfer(mail, task, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{page, single, startup, thread};
    use serde_json::json;

    struct AttachmentMailbox {
        inspected: Value,
        downloaded: bool,
        switch_after_download: bool,
    }

    impl Transport for AttachmentMailbox {
        fn read(&mut self, read: Read<'_>) -> Result<Value> {
            match read {
                Read::Startup => {
                    let mut data = startup();
                    if self.downloaded && self.switch_after_download {
                        data["owaUserConfig"]["SessionSettings"]["MailboxGuid"] =
                            json!("dddddddd-dddd-dddd-dddd-dddddddddddd");
                    }
                    Ok(data)
                }
                Read::Page(..) => Ok(page()),
                _ => panic!("unexpected read"),
            }
        }

        fn compose(&mut self, operation: Operation<'_>) -> Result<Value> {
            match operation {
                Operation::Inspect(key) if key.as_str() == "one" => Ok(single(json!({
                    "__type":"ItemInfoResponseMessage:#Exchange", "Items":[self.inspected]
                }))),
                Operation::Download(key) if key.as_str() == "file" => {
                    assert!(!self.downloaded);
                    self.downloaded = true;
                    Ok(json!({"Content": BASE64_STANDARD.encode(b"proof")}))
                }
                _ => panic!("unexpected operation"),
            }
        }
    }

    #[test]
    fn attachment_download_rechecks_membership_protection_size_and_identity() {
        let file = json!({"__type":"FileAttachment:#Exchange", "AttachmentId":{"Id":"file"},
            "Name":"proof.txt","Size":5});
        let mut data = thread();
        let item = &mut data["Body"]["ResponseMessages"]["Items"][0]["Conversation"]["ConversationNodes"]
            [0]["Items"][0];
        item["ConversationId"] = json!({"Id":"Ab"});
        item["Attachments"] = json!([file]);
        let original = item.clone();
        for case in [
            "ok",
            "moved",
            "missing",
            "duplicate",
            "protected",
            "restricted_file",
            "large",
            "switched",
        ] {
            let mut inspected = original.clone();
            match case {
                "moved" => inspected["ParentFolderId"]["Id"] = json!("other"),
                "missing" => inspected["Attachments"] = json!([]),
                "duplicate" => inspected["Attachments"] = json!([file, file]),
                "protected" => inspected["IsRestricted"] = json!(true),
                "restricted_file" => inspected["Attachments"][0]["IsEncrypted"] = json!(true),
                "large" => inspected["Attachments"][0]["Size"] = json!(MAX_ATTACHMENT_BYTES + 1),
                _ => (),
            }
            let (mut service, mut inbox) = Service::connect(AttachmentMailbox {
                inspected,
                downloaded: false,
                switch_after_download: case == "switched",
            })
            .unwrap();
            let id: ConversationId = "Ab".parse().unwrap();
            inbox
                .mail
                .thread_mut(id.clone())
                .apply(wire::thread(&data, &id, &[]).unwrap());
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("proof.txt");
            let task = Transfer::Download(
                id,
                "one".parse().unwrap(),
                "file".parse().unwrap(),
                path.clone(),
            );
            let result = service.transfer(&inbox.mail, &task, || false);
            assert_eq!(
                service.transport.downloaded,
                matches!(case, "ok" | "switched"),
                "{case}"
            );
            assert_eq!(path.exists(), case == "ok", "{case}");
            match case {
                "ok" => {
                    assert!(matches!(result, Ok(TransferResult::Downloaded)));
                    assert_eq!(std::fs::read(path).unwrap(), b"proof");
                }
                "switched" => assert!(matches!(result, Err(Error::Identity))),
                "large" => assert!(matches!(result, Ok(TransferResult::Size))),
                _ => assert!(matches!(result, Ok(TransferResult::Failed))),
            }
        }
    }

    #[test]
    fn downloads_are_private_and_never_replace_existing_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(safe_name("../a/..\\hidden\u{202e}.txt"));
        assert!(p.ends_with("hidden_.txt"));
        assert!(matches!(
            publish(&p, b"test", &|| true),
            TransferResult::Cancelled
        ));
        assert!(!p.exists());
        assert!(matches!(
            publish(&p, b"test", &|| false),
            TransferResult::Downloaded
        ));
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o077, 0);
        assert!(matches!(
            publish(&p, b"changed", &|| false),
            TransferResult::Exists
        ));
        assert_eq!(std::fs::read(p).unwrap(), b"test");
    }
    #[test]
    fn upload_rejects_links_and_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("file");
        File::create(&p).unwrap().set_len(UPLOAD + 1).unwrap();
        assert!(matches!(upload_file(&p), Err(TransferResult::Size)));
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(p, &link).unwrap();
        assert!(matches!(upload_file(&link), Err(TransferResult::Failed)));
    }
}
