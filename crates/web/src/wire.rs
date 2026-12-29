use jiff::Timestamp;
use outlook_core::{
    Body, Change, Conversation, ConversationId, FolderId, FolderUpdate, ItemId, ItemUpdate,
    Position, UnreadCounts,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

use super::{Error, Identity, Messages, Page, Result, Startup};

// The complete service capability. Neither the caller nor a server response
// can supply an action name, URL, flags, headers, or an arbitrary request body.
pub(super) enum Read<'a> {
    Startup,
    Counts(&'a FolderId, usize),
    Page(&'a FolderId, &'a Position),
    Thread(&'a ConversationId, Option<&'a str>),
    Items(&'a [ItemId]),
}

pub(crate) mod compose;

impl Read<'_> {
    pub(super) fn request(&self) -> Value {
        let (action, version, body) = match self {
            Self::Startup => {
                return json!({
                    "action":"StartupData", "path":"/owa/startupdata.ashx?app=Mail",
                    "headers":{
                        "x-message-count":"25",
                        "folderparams":json!({"TimeZoneStr":"UTC","FolderPaneBitFlags":2}).to_string(),
                        "messageparams":json!({"TimeZoneStr":"UTC","BootWithConversationView":true,
                            "IsFocusedInboxOn":false,"SortResults":sort("conversation:")}).to_string()
                    }
                });
            }
            Self::Counts(parent, limit) => (
                "FindFolder",
                "V2018_01_08",
                json!({
                    "__type":"FindFolderRequest:#Exchange",
                    "FolderShape":{"__type":"FolderResponseShape:#Exchange","BaseShape":"IdOnly",
                        "AdditionalProperties":[{"__type":"PropertyUri:#Exchange","FieldURI":"TotalCount"},
                                                {"__type":"PropertyUri:#Exchange","FieldURI":"UnreadCount"}]},
                    "Paging":{"__type":"IndexedPageView:#Exchange","BasePoint":"Beginning","Offset":0,"MaxEntriesReturned":limit},
                    "ParentFolderIds":[{"__type":"FolderId:#Exchange","Id":parent.as_str()}],
                    "ReturnParentFolder":true,"Traversal":"Deep"
                }),
            ),
            Self::Items(ids) => (
                "GetItem",
                "V2017_08_18",
                json!({
                    "__type":"GetItemRequest:#Exchange","ShapeName":"ItemNormalizedBody",
                    "ItemShape":item_shape(),
                    "ItemIds":ids.iter().map(|id|json!({"__type":"ItemId:#Exchange","Id":id.as_str()})).collect::<Vec<_>>()
                }),
            ),
            Self::Page(folder, position) => (
                "FindConversation",
                "V2018_01_08",
                json!({
                    "ParentFolderId":{"__type":"TargetFolderId:#Exchange",
                        "BaseFolderId":{"__type":"FolderId:#Exchange","Id":folder.as_str()}},
                    "ConversationShape":{"__type":"ConversationResponseShape:#Exchange","BaseShape":"IdOnly"},
                    "ShapeName":"ReactConversationListView",
                    "Paging":paging(position),
                    "ViewFilter":"All","FocusedViewFilter":-1,"SortOrder":sort("Conversation")
                }),
            ),
            Self::Thread(id, state) => {
                let mut group = json!({"__type":"ConversationRequestType:#Exchange",
                        "ConversationId":{"__type":"ItemId:#Exchange","Id":id.as_str()}});
                if let Some(state) = state {
                    group["SyncState"] = json!(state);
                }
                (
                    "GetConversationItems",
                    "V2017_08_18",
                    json!({
                        "__type":"GetConversationItemsRequest:#Exchange",
                        "Conversations":[group],"ItemShape":item_shape(),
                        "ShapeName":"ItemPart","SortOrder":"DateOrderDescending",
                        "MaxItemsToReturn":100,"Action":"ReturnRootNode"
                    }),
                )
            }
        };
        service_request(action, version, body)
    }
}

fn service_request(action: &str, version: &str, body: Value) -> Value {
    json!({
        "action":action,"path":format!("/owa/service.svc?action={action}&app=Mail"),
        "body":{"__type":format!("{action}JsonRequest:#Exchange"),
            "Header":{"__type":"JsonRequestHeaders:#Exchange","RequestServerVersion":version,
                "TimeZoneContext":{"__type":"TimeZoneContext:#Exchange",
                    "TimeZoneDefinition":{"__type":"TimeZoneDefinitionType:#Exchange","Id":"UTC"}}},
            "Body":body}
    })
}

mod read_state;

impl crate::MoveConversation {
    pub(crate) fn request(&self, source: &FolderId) -> Value {
        let folder = |id: &FolderId| {
            json!({"__type":"TargetFolderId:#Exchange",
            "BaseFolderId":{"__type":"FolderId:#Exchange","Id":id.as_str()}})
        };
        service_request(
            "ApplyConversationAction",
            "V2018_01_08",
            json!({
                "__type":"ApplyConversationActionRequest:#Exchange",
                "ConversationActions":[{
                    "__type":"ConversationAction:#Exchange",
                    "Action":"Move",
                    "ConversationId":{"__type":"ItemId:#Exchange","Id":self.conversation.as_str()},
                    "ContextFolderId":folder(source),
                    "DestinationFolderId":folder(&self.destination)
                }],
                "ReturnMovedItemIds":true
            }),
        )
    }

    pub(crate) fn validate_result(&self, data: &Value) -> Result<()> {
        if single(data)?["__type"] != "ApplyConversationActionResponseMessage:#Exchange" {
            return Err(Error::Protocol);
        }
        Ok(())
    }
}

impl crate::SetFlag {
    pub(crate) fn request(&self, source: &FolderId) -> Value {
        let status = match self.status {
            outlook_core::FlagStatus::NotFlagged => "NotFlagged",
            outlook_core::FlagStatus::Flagged => "Flagged",
            outlook_core::FlagStatus::Complete => "Complete",
        };
        service_request(
            "ApplyConversationAction",
            "V2018_01_08",
            json!({
                "__type":"ApplyConversationActionRequest:#Exchange",
                "ConversationActions":[{
                    "__type":"ConversationAction:#Exchange",
                    "Action":"Flag",
                    "ConversationId":{"__type":"ItemId:#Exchange","Id":self.conversation.as_str()},
                    "ContextFolderId":{"__type":"TargetFolderId:#Exchange",
                        "BaseFolderId":{"__type":"FolderId:#Exchange","Id":source.as_str()}},
                    "Flag":{"__type":"FlagType:#Exchange","FlagStatus":status}
                }]
            }),
        )
    }

    pub(crate) fn validate_result(&self, data: &Value) -> Result<()> {
        if single(data)?["__type"] != "ApplyConversationActionResponseMessage:#Exchange" {
            return Err(Error::Protocol);
        }
        Ok(())
    }
}

fn item_shape() -> Value {
    json!({"__type":"ItemResponseShape:#Exchange","BaseShape":"IdOnly",
        "BodyType":"Text","UniqueBodyType":"Text","NormalizedBodyType":"Text",
        "BlockContentFromUnknownSenders":true,
        "BlockExternalImagesIfSenderUntrusted":true,"FilterHtmlContent":true,
        "MaximumBodySize":262144,"ExcludeBindForInlineAttachments":true})
}

fn paging(position: &Position) -> Value {
    match position {
        Position::Offset(offset) => {
            json!({"__type":"IndexedPageView:#Exchange","BasePoint":"Beginning",
            "Offset":offset,"MaxEntriesReturned":50})
        }
        Position::InstanceKey(key) => {
            json!({"__type":"SeekToConditionPageView:#Exchange","BasePoint":"Beginning",
            "MaxEntriesReturned":50,"Condition":{"__type":"RestrictionType:#Exchange",
            "Item":{"__type":"IsEqualTo:#Exchange",
              "FieldURIOrConstant":{"__type":"FieldURIOrConstantType:#Exchange",
                  "Item":{"__type":"Constant:#Exchange","Value":key}},
              "Item":{"__type":"PropertyUri:#Exchange","FieldURI":"ConversationInstanceKey"}}}})
        }
    }
}

fn sort(prefix: &str) -> Vec<Value> {
    ["LastDeliveryOrRenewTime", "LastDeliveryTime"]
        .map(|field| {
            let mut result = json!({
                "Order":"Descending",
                "Path":{"__type":"PropertyUri:#Exchange","FieldURI":format!("{prefix}{field}")}
            });
            if prefix == "Conversation" {
                result["__type"] = json!("SortResults:#Exchange");
            }
            result
        })
        .into()
}

fn required(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(Error::Protocol)
}

fn id<T: std::str::FromStr>(v: &Value) -> Result<T> {
    required(&v["Id"])?.parse().map_err(|_| Error::Protocol)
}

fn count(v: &Value) -> Result<u32> {
    v.as_u64()
        .and_then(|n| n.try_into().ok())
        .ok_or(Error::Protocol)
}

fn array(v: &Value) -> Result<&[Value]> {
    v.as_array().map(Vec::as_slice).ok_or(Error::Protocol)
}

fn success(v: &Value) -> Result<&Value> {
    match v["ResponseCode"].as_str() {
        Some("NoError") if v["ResponseClass"] == "Success" => Ok(v),
        Some("ErrorAccessDenied" | "ErrorImpersonateUserDenied" | "ErrorAccountDisabled") => {
            Err(Error::AccessDenied)
        }
        Some(
            "ErrorInvalidClientAccessToken"
            | "ErrorInvalidAuthorizationContext"
            | "ErrorExpiredCredentials",
        ) => Err(Error::Expired),
        Some("ErrorInvalidSyncStateData") => Err(Error::Checkpoint),
        Some("ErrorServerBusy" | "ErrorTimeoutExpired") => Err(Error::Offline),
        _ => Err(Error::Protocol),
    }
}

fn single(v: &Value) -> Result<&Value> {
    // Startup lists one hierarchy. A thread call requests exactly one group.
    match array(&v["Body"]["ResponseMessages"]["Items"])? {
        [message] => success(message),
        _ => Err(Error::Protocol),
    }
}

pub(super) fn identity(data: &Value) -> Result<Identity> {
    let s = &data["owaUserConfig"]["SessionSettings"];
    if s["IsExplicitLogon"] != false || s["IsShadowMailbox"] != false {
        return Err(Error::Identity);
    }
    let address = required(&s["UserEmailAddress"])?;
    if !address.eq_ignore_ascii_case(required(&s["LogonEmailAddress"])?)
        || !address.contains('@')
        || address.chars().any(char::is_whitespace)
    {
        return Err(Error::Identity);
    }
    let guid = |name: &str| {
        let value = required(&s[name])?;
        if value.len() != 36
            || !value.bytes().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => b == b'-',
                _ => b.is_ascii_hexdigit(),
            })
            || value == "00000000-0000-0000-0000-000000000000"
        {
            return Err(Error::Identity);
        }
        Ok(value)
    };
    Ok(Identity {
        account: format!(
            "{}/{}",
            guid("ExternalDirectoryTenantGuid")?,
            guid("ExternalDirectoryUserGuid")?
        )
        .parse()
        .map_err(|_| Error::Identity)?,
        mailbox: guid("MailboxGuid")?.parse().map_err(|_| Error::Identity)?,
        address: address.into(),
    })
}

pub(super) fn startup(data: &Value) -> Result<Startup> {
    let identity = identity(data)?;
    let root = &single(&data["findFolders"])?["RootFolder"];
    let mut seen = HashSet::new();
    let mut inbox = None;
    let mut folders = Vec::new();
    let mut roles = HashMap::new();
    for f in array(&root["Folders"])? {
        let is_inbox = f["DistinguishedFolderId"] == "inbox";
        if !is_inbox
            && !f["FolderClass"]
                .as_str()
                .is_some_and(|s| s.starts_with("IPF.Note"))
        {
            continue;
        }
        let folder: FolderId = id(&f["FolderId"])?;
        if !seen.insert(folder.clone()) {
            return Err(Error::Protocol);
        }
        if is_inbox && inbox.replace(folder.clone()).is_some() {
            return Err(Error::Identity);
        }
        use crate::FolderRole;
        let role = match f["DistinguishedFolderId"].as_str() {
            Some("inbox") => FolderRole::Inbox,
            Some("archive") => FolderRole::Archive,
            Some("deleteditems") => FolderRole::Deleted,
            Some("sentitems") => FolderRole::Sent,
            Some("drafts") => FolderRole::Drafts,
            None | Some("") if f["FolderClass"] == "IPF.Note" && f["IsHidden"] != true => {
                FolderRole::Custom
            }
            _ => FolderRole::Other,
        };
        roles.insert(folder.clone(), role);
        folders.push(FolderUpdate {
            id: folder,
            name: f["DisplayName"].as_str().map(String::from),
            parent: if f["ParentFolderId"].is_null() {
                Change::Omitted
            } else {
                Change::Set(id(&f["ParentFolderId"])?)
            },
            unread: if f["UnreadCount"].is_null() {
                None
            } else {
                Some(count(&f["UnreadCount"])?)
            },
        });
    }
    let inbox = inbox.ok_or(Error::Protocol)?;
    folders.sort_by_key(|f| f.id != inbox);
    Ok(Startup {
        identity,
        roles,
        folders,
        single_items: single_items(&data["findConversation"]["Body"]["Conversations"]),
        bundled: data
            .get("findConversation")
            .map(|v| page(v, &inbox))
            .transpose()?,
        inbox,
    })
}

// An optional hint must never break the working preview path. Ignore
// GlobalItemIds, ambiguous rows and keys shared by multiple rows.
fn single_items(rows: &Value) -> HashMap<ConversationId, ItemId> {
    let mut result = HashMap::new();
    let mut conversations = HashSet::new();
    let mut items = HashSet::new();
    for row in rows.as_array().into_iter().flatten() {
        let Ok(conversation) = id::<ConversationId>(&row["ConversationId"]) else {
            continue;
        };
        let local = array(&row["ItemIds"]).unwrap_or_default();
        for item in local {
            if let Ok(key) = required(&item["Id"])
                && !items.insert(key)
            {
                return HashMap::new();
            }
        }
        if !conversations.insert(conversation.clone()) {
            result.remove(&conversation);
            continue;
        }
        let [one] = local else {
            continue;
        };
        if protected(row) || protected(one) {
            continue;
        }
        if let Ok(item) = id::<ItemId>(one) {
            result.insert(conversation, item);
        }
    }
    result
}

pub(super) fn counts(data: &Value, parent: &FolderId) -> Result<Vec<FolderUpdate>> {
    let root = &single(data)?["RootFolder"];
    if !root["ParentFolder"]["FolderId"].is_null()
        && id::<FolderId>(&root["ParentFolder"]["FolderId"])? != *parent
    {
        return Err(Error::Identity);
    }
    array(&root["Folders"])?
        .iter()
        .map(|folder| {
            Ok(FolderUpdate {
                id: id(&folder["FolderId"])?,
                name: None,
                parent: Change::Omitted,
                // Some entries (including non-mail folders returned by a
                // deep traversal) have no count. Omission never means zero.
                unread: folder
                    .get("UnreadCount")
                    .filter(|v| !v.is_null())
                    .map(count)
                    .transpose()?,
            })
        })
        .collect()
}

fn sender(v: &Value) -> Option<String> {
    let mailbox = &v["Mailbox"];
    mailbox["Name"]
        .as_str()
        .or_else(|| mailbox["EmailAddress"].as_str())
        .map(String::from)
}

fn row(v: &Value) -> Result<Conversation> {
    let hide_preview = protected(v)
        || v["ItemIds"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(protected));
    Ok(Conversation {
        id: id(&v["ConversationId"])?,
        subject: v["ConversationTopic"]
            .as_str()
            .unwrap_or("(No subject)")
            .into(),
        sender: sender(&v["LastSender"])
            .or_else(|| v["UniqueSenders"][0].as_str().map(String::from))
            .unwrap_or_else(|| "Unknown sender".into()),
        received_at: required(&v["LastDeliveryTime"])?
            .parse::<Timestamp>()
            .map_err(|_| Error::Protocol)?
            .into(),
        preview: if hide_preview {
            String::new()
        } else {
            v["Preview"].as_str().unwrap_or_default().into()
        },
        unread: UnreadCounts {
            in_folder: count(&v["UnreadCount"])?,
            global: count(&v["GlobalUnreadCount"])?,
        },
        has_attachments: v["HasAttachments"].as_bool().unwrap_or(false),
        flag: match v["FlagStatus"].as_str() {
            Some("Flagged") => outlook_core::FlagStatus::Flagged,
            Some("Complete") => outlook_core::FlagStatus::Complete,
            _ => outlook_core::FlagStatus::NotFlagged,
        },
        categories: v["Categories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str().map(str::trim).filter(|s| !s.is_empty()))
            .take(20)
            .map(String::from)
            .collect(),
    })
}

pub(super) fn page(data: &Value, folder: &FolderId) -> Result<Page> {
    let body = success(&data["Body"])?;
    if id::<FolderId>(&body["FolderId"])? != *folder {
        return Err(Error::Identity);
    }
    let total = count(&body["TotalConversationsInView"])?;
    let rows = if total == 0 && body["Conversations"].is_null() {
        Vec::new()
    } else {
        array(&body["Conversations"])?
            .iter()
            .map(row)
            .collect::<Result<Vec<_>>>()?
    };
    if rows.is_empty() && total > 0 {
        return Err(Error::Protocol);
    }
    let next = if rows.is_empty() {
        None
    } else {
        let offset = count(&body["IndexedOffset"])?;
        if rows.len() > total as usize {
            return Err(Error::Protocol);
        }
        if offset >= total {
            None
        } else {
            let key = &body["Conversations"][rows.len() - 1]["InstanceKey"];
            Some(if key.is_null() {
                Position::Offset(offset)
            } else {
                Position::InstanceKey(required(key)?.into())
            })
        }
    };
    Ok(Page { rows, next })
}

fn text(v: &Value) -> Change<Body> {
    if v["IsTruncated"] == true {
        // An excerpt must not replace cached text or prevent a GetItem read.
        return Change::Omitted;
    }
    match (v["BodyType"].as_str(), v["Value"].as_str()) {
        (Some("Text"), Some(value)) if !value.trim().is_empty() => {
            Change::Set(Body::Text(value.into()))
        }
        (Some("HTML"), Some(value)) => crate::html::plain(value)
            .map(|text| Change::Set(Body::Text(text)))
            .unwrap_or_default(),
        _ => Change::Omitted,
    }
}

fn conversation<'a>(data: &'a Value, requested: &ConversationId) -> Result<&'a Value> {
    let conversation = &single(data)?["Conversation"];
    if id::<ConversationId>(&conversation["ConversationId"])? != *requested {
        return Err(Error::Identity);
    }
    Ok(conversation)
}

/// Read only delivery metadata from an ordinary, full GetConversationItems
/// response. Body truncation has no bearing on delivery completeness.
pub(super) fn deliveries(
    data: &Value,
    requested: &ConversationId,
    inbox: &FolderId,
) -> Result<outlook_core::arrivals::Deliveries> {
    use outlook_core::arrivals::{Deliveries, Delivery};
    let conversation = conversation(data, requested)?;
    let nodes = array(&conversation["ConversationNodes"])?;
    let total = &conversation["TotalConversationNodesCount"];
    let mut result = Deliveries {
        incomplete: !total.is_null() && count(total)? as usize > nodes.len(),
        ..Default::default()
    };
    for node in nodes {
        if !node.is_object() {
            return Err(Error::Protocol);
        }
        if node["Items"].is_null() {
            continue;
        }
        for item in array(&node["Items"])? {
            if !item["ConversationId"].is_null()
                && id::<ConversationId>(&item["ConversationId"])? != *requested
            {
                return Err(Error::Identity);
            }
            if required(&item["__type"])? != "Message:#Exchange"
                || protected(item)
                || item["IsDraft"] == true
            {
                continue;
            }
            if item["ParentFolderId"].is_null() {
                result.incomplete = true;
                continue;
            }
            if id::<FolderId>(&item["ParentFolderId"])? != *inbox {
                continue;
            }
            let Some(received) = item["DateTimeReceived"]
                .as_str()
                .and_then(|v| v.parse::<Timestamp>().ok())
            else {
                result.incomplete = true;
                continue;
            };
            result.items.push(Delivery {
                item: id(&item["ItemId"])?,
                received: received.into(),
                has_attachments: item["HasAttachments"].as_bool().or_else(|| {
                    item["Attachments"]
                        .as_array()
                        .map(|files| !files.is_empty())
                }),
            });
        }
    }
    result.items.sort_by_key(|item| item.received);
    Ok(result)
}

pub(super) fn thread(
    data: &Value,
    requested: &ConversationId,
    known: &[outlook_core::ConversationNode],
) -> Result<Messages> {
    let conversation = conversation(data, requested)?;
    let nodes = array(&conversation["ConversationNodes"])?;
    let mut messages = Messages {
        sync_state: conversation
            .get("SyncState")
            .filter(|v| !v.is_null())
            .map(required)
            .transpose()?
            .map(String::from),
        ..Messages::default()
    };
    for node in nodes {
        if !node.is_object() {
            return Err(Error::Protocol);
        }
        let items = if node["Items"].is_null() {
            &[][..]
        } else {
            array(&node["Items"])?
        };
        if !node["InternetMessageId"].is_null() {
            let message = required(&node["InternetMessageId"])?
                .parse()
                .map_err(|_| Error::Protocol)?;
            let parent = if node["ParentInternetMessageId"].is_null() {
                None
            } else {
                Some(
                    required(&node["ParentInternetMessageId"])?
                        .parse()
                        .map_err(|_| Error::Protocol)?,
                )
            };
            messages.nodes.push(outlook_core::ConversationNode {
                message,
                parent,
                root: node["IsRootNode"].as_bool(),
                items: items
                    .iter()
                    .filter(|i| !i["ItemId"].is_null())
                    .map(|i| id(&i["ItemId"]))
                    .collect::<Result<_>>()?,
            });
        } else if items.is_empty() {
            return Err(Error::Protocol);
        }
        for item in items {
            append_item(&mut messages, item, requested)?;
        }
    }
    // A delta can contain just the changed nodes. Count prior nodes only
    // when the whole delta can be correlated by Internet message ID.
    if let Some(total) = conversation.get("TotalConversationNodesCount") {
        let covered = if messages.nodes.len() == nodes.len() {
            known
                .iter()
                .chain(&messages.nodes)
                .map(|n| &n.message)
                .collect::<std::collections::HashSet<_>>()
                .len()
        } else {
            nodes.len()
        };
        messages.truncated |= count(total)? as usize > covered;
    }
    Ok(messages)
}

fn protected(value: &Value) -> bool {
    [
        "IsRightsManaged",
        "IsEncrypted",
        "IsRestricted",
        "RightsManagementLicenseData",
    ]
    .iter()
    .any(|key| !value[key].is_null() && value[key] != false)
}

pub(crate) fn details(item: &Value) -> outlook_core::MessageDetails {
    let recipients = |key: &str| {
        item[key].as_array().map(|values| {
            values
                .iter()
                .take(100)
                .filter_map(|r| {
                    let r = r.get("Mailbox").unwrap_or(r);
                    let address = r["EmailAddress"].as_str().map(String::from);
                    let name = r["Name"].as_str().map(String::from);
                    (address.is_some() || name.is_some())
                        .then_some(outlook_core::Recipient { name, address })
                })
                .collect()
        })
    };
    outlook_core::MessageDetails {
        is_read: item["IsRead"].as_bool(),
        is_draft: item["IsDraft"].as_bool(),
        from: item["From"]["Mailbox"]["EmailAddress"]
            .as_str()
            .map(String::from),
        reply_to: recipients("ReplyTo"),
        to: recipients("ToRecipients"),
        cc: recipients("CcRecipients"),
        attachments: item["Attachments"].as_array().map(|values| {
            values
                .iter()
                .take(100)
                .filter_map(|a| {
                    Some(outlook_core::Attachment {
                        id: (a["__type"] == "FileAttachment:#Exchange" && !protected(a))
                            .then(|| id(&a["AttachmentId"]).ok())
                            .flatten(),
                        content_type: a["ContentType"].as_str().map(String::from),
                        name: a["Name"].as_str()?.into(),
                        size: a["Size"].as_u64(),
                        inline: a["IsInline"].as_bool().unwrap_or(false),
                    })
                })
                .collect()
        }),
    }
}

fn append_item(messages: &mut Messages, item: &Value, requested: &ConversationId) -> Result<()> {
    if !item["ConversationId"].is_null()
        && id::<ConversationId>(&item["ConversationId"])? != *requested
    {
        return Err(Error::Identity);
    }
    if required(&item["__type"])? != "Message:#Exchange" || protected(item) {
        messages.unsupported += 1;
        if !item["ItemId"].is_null() {
            messages.withheld.push(id(&item["ItemId"])?);
        }
        return Ok(());
    }
    messages.truncated |=
        item["UniqueBody"]["IsTruncated"] == true || item["NormalizedBody"]["IsTruncated"] == true;
    messages.items.push(ItemUpdate {
        details: details(item),
        id: id(&item["ItemId"])?,
        folder: if item["ParentFolderId"].is_null() {
            None
        } else {
            Some(id(&item["ParentFolderId"])?)
        },
        received_at: item["DateTimeReceived"]
            .as_str()
            .and_then(|s| s.parse::<Timestamp>().ok())
            .map(Into::into),
        sender: sender(&item["From"]).or_else(|| sender(&item["Sender"])),
        preview: item["Preview"].as_str().map(String::from).or_else(|| {
            [&item["UniqueBody"], &item["NormalizedBody"]]
                .into_iter()
                .find(|v| v["IsTruncated"] == true && v["BodyType"] == "Text")
                .and_then(|v| v["Value"].as_str())
                .map(String::from)
        }),
        unique_body: text(&item["UniqueBody"]),
        normalized_body: text(&item["NormalizedBody"]),
    });
    Ok(())
}

/// Correlate by identifier, never by response order. Missing and failed
/// results remain retryable. Identity and authorization errors fail closed.
pub(super) fn batch(
    data: &Value,
    conversation: &ConversationId,
    requested: &[ItemId],
    messages: &mut Messages,
) -> Result<()> {
    let mut missing = requested.to_vec();
    for response in array(&data["Body"]["ResponseMessages"]["Items"])? {
        match success(response) {
            Ok(_) => (),
            Err(e @ (Error::Expired | Error::AccessDenied)) => return Err(e),
            Err(_) => continue,
        }
        for item in array(&response["Items"])? {
            let key = id::<ItemId>(&item["ItemId"])?;
            let index = missing
                .iter()
                .position(|i| i == &key)
                .ok_or(Error::Identity)?;
            append_item(messages, item, conversation)?;
            if messages.withheld.contains(&key)
                || messages.items.iter().any(|i| i.id == key && has_text(i))
            {
                missing.swap_remove(index);
            } else {
                // Metadata-only success still needs a body. Keep the preview.
                messages.failed.push(missing.swap_remove(index));
            }
        }
    }
    messages.failed.extend(missing);
    Ok(())
}

pub(super) fn inbox_message(
    data: &Value,
    conversation: &ConversationId,
    requested: &ItemId,
    folder: &FolderId,
) -> Result<Option<outlook_core::Item>> {
    let [result] = array(&data["Body"]["ResponseMessages"]["Items"])? else {
        return Err(Error::Protocol);
    };
    let mut messages = Messages::default();
    batch(
        data,
        conversation,
        std::slice::from_ref(requested),
        &mut messages,
    )?;
    if !messages.failed.is_empty() || !messages.withheld.is_empty() || messages.truncated {
        return Ok(None);
    }
    let [item] = array(&result["Items"])? else {
        return Err(Error::Protocol);
    };
    if item["ConversationId"].is_null() || item["ParentFolderId"].is_null() {
        return Ok(None);
    }
    if id::<ConversationId>(&item["ConversationId"])? != *conversation
        || id::<FolderId>(&item["ParentFolderId"])? != *folder
    {
        return Err(Error::Identity);
    }
    let mut message = outlook_core::Thread::default();
    message.apply_items(messages);
    Ok(message.items().first().cloned())
}

pub(super) fn has_text(item: &ItemUpdate) -> bool {
    matches!(item.unique_body, Change::Set(Body::Text(_)))
        || matches!(item.normalized_body, Change::Set(Body::Text(_)))
}

pub(super) fn check_target(
    data: &Value,
    key: &ItemId,
    folder: &FolderId,
    conversation: &ConversationId,
    read: bool,
) -> Result<()> {
    let [item] = array(&single(data)?["Items"])? else {
        return Err(Error::Protocol);
    };
    if item["__type"] != "Message:#Exchange"
        || protected(item)
        || id::<ItemId>(&item["ItemId"])? != *key
        || id::<FolderId>(&item["ParentFolderId"])? != *folder
        || id::<ConversationId>(&item["ConversationId"])? != *conversation
        || item["IsDraft"] != false
        || item["IsRead"] != !read
    {
        return Err(Error::Checkpoint);
    }
    Ok(())
}

#[cfg(test)]
mod arrival_tests {
    use super::*;
    use crate::{
        Service, Transport,
        tests::{page, single, startup},
    };

    #[test]
    fn arrivals_verify_inbox_and_skip_other_folders_protection_and_body_repair() {
        struct Fake(std::vec::IntoIter<(&'static str, Value)>);
        impl Transport for Fake {
            fn read(&mut self, read: Read<'_>) -> Result<Value> {
                let (expected, response) = self.0.next().unwrap();
                assert_eq!(read.request()["action"], expected);
                Ok(response)
            }
        }
        let message = |id: &str, folder: &str| {
            json!({
                "__type":"Message:#Exchange", "ItemId":{"Id":id}, "ParentFolderId":{"Id":folder},
                "IsRead":true, "DateTimeReceived":"2026-12-27T08:01:00Z","HasAttachments":true
            })
        };
        let mut protected = message("restricted", "In");
        protected["IsRestricted"] = json!(true);
        let mut draft = message("draft", "In");
        draft["IsDraft"] = json!(true);
        let mut undated = message("partial", "In");
        undated["DateTimeReceived"] = Value::Null;
        let thread = single(json!({"Conversation":{
            "ConversationId":{"Id":"Ab"},
            "ConversationNodes":[
                {"Items":[message("reply", "In"), message("copy", "S"), protected]},
                {"Items":[message("reply2", "In"), draft, undated]}
            ]
        }}));
        let fake = Fake(
            vec![
                ("StartupData", startup()),
                ("FindConversation", page()),
                ("StartupData", startup()),
                ("GetConversationItems", thread.clone()),
                ("StartupData", startup()),
                ("GetConversationItems", thread),
                ("StartupData", startup()),
            ]
            .into_iter(),
        );
        let (mut service, _) = Service::connect(fake).unwrap();
        let thread_id = "Ab".parse().unwrap();
        let found = service
            .deliveries(&thread_id, &"In".parse().unwrap())
            .unwrap();
        assert!(found.incomplete);
        assert_eq!(
            found
                .items
                .iter()
                .map(|d| d.item.as_str())
                .collect::<Vec<_>>(),
            ["reply", "reply2"]
        );
        assert_eq!(found.items[0].has_attachments, Some(true));
        assert_eq!(
            service.deliveries(&thread_id, &"S".parse().unwrap()).err(),
            Some(Error::Identity)
        );
        assert_eq!(service.transport.0.len(), 0);
    }
}
