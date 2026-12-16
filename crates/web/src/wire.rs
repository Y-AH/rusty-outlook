use jiff::Timestamp;
use outlook_core::{
    Body, Change, Conversation, ConversationId, FolderId, FolderUpdate, ItemUpdate, Position,
    UnreadCounts,
};
use serde_json::{Value, json};

use super::{Error, Identity, Messages, Page, Result, Startup};

// The complete service capability. Neither the caller nor a server response
// can supply an action name, URL, flags, headers, or an arbitrary request body.
pub(super) enum Read<'a> {
    Startup,
    Page(&'a FolderId, u32),
    Thread(&'a ConversationId),
}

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
            Self::Page(folder, offset) => (
                "FindConversation",
                "V2018_01_08",
                json!({
                    "ParentFolderId":{"__type":"TargetFolderId:#Exchange",
                        "BaseFolderId":{"__type":"FolderId:#Exchange","Id":folder.as_str()}},
                    "ConversationShape":{"__type":"ConversationResponseShape:#Exchange","BaseShape":"IdOnly"},
                    "ShapeName":"ReactConversationListView",
                    "Paging":{"__type":"IndexedPageView:#Exchange","BasePoint":"Beginning",
                        "Offset":offset,"MaxEntriesReturned":50},
                    "ViewFilter":"All","FocusedViewFilter":-1,"SortOrder":sort("Conversation")
                }),
            ),
            Self::Thread(id) => (
                "GetConversationItems",
                "V2017_08_18",
                json!({
                    "__type":"GetConversationItemsRequest:#Exchange",
                    "Conversations":[{"__type":"ConversationRequestType:#Exchange",
                        "ConversationId":{"__type":"ItemId:#Exchange","Id":id.as_str()}}],
                    "ItemShape":{"__type":"ItemResponseShape:#Exchange","BaseShape":"IdOnly",
                        "BodyType":"Text","UniqueBodyType":"Text","NormalizedBodyType":"Text",
                        "BlockExternalImagesIfSenderUntrusted":true,"FilterHtmlContent":true,
                        "MaximumBodySize":262144,"ExcludeBindForInlineAttachments":true},
                    "ShapeName":"ItemPart","SortOrder":"DateOrderDescending",
                    "MaxItemsToReturn":100,"Action":"ReturnRootNode"
                }),
            ),
        };
        json!({
            "action":action,"path":format!("/owa/service.svc?action={action}&app=Mail"),
            "body":{"__type":format!("{action}JsonRequest:#Exchange"),
                "Header":{"__type":"JsonRequestHeaders:#Exchange","RequestServerVersion":version,
                    "TimeZoneContext":{"__type":"TimeZoneContext:#Exchange",
                        "TimeZoneDefinition":{"__type":"TimeZoneDefinitionType:#Exchange","Id":"UTC"}}},
                "Body":body}
        })
    }
}

fn sort(prefix: &str) -> Vec<Value> {
    ["LastDeliveryOrRenewTime", "LastDeliveryTime"]
        .map(|field| {
            json!({
                "__type":"SortResults:#Exchange","Order":"Descending",
                "Path":{"__type":"PropertyUri:#Exchange","FieldURI":format!("{prefix}{field}")}
            })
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
    let mut inbox = None;
    let mut folders = Vec::new();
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
        if is_inbox && inbox.replace(folder.clone()).is_some() {
            return Err(Error::Identity);
        }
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
        folders,
        inbox,
    })
}

fn sender(v: &Value) -> Option<String> {
    let mailbox = &v["Mailbox"];
    mailbox["Name"]
        .as_str()
        .or_else(|| mailbox["EmailAddress"].as_str())
        .map(String::from)
}

fn row(v: &Value) -> Result<Conversation> {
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
        preview: v["Preview"].as_str().unwrap_or_default().into(),
        unread: UnreadCounts {
            in_folder: count(&v["UnreadCount"])?,
            global: count(&v["GlobalUnreadCount"])?,
        },
        has_attachments: v["HasAttachments"].as_bool().unwrap_or(false),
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
    let next = if rows.is_empty() {
        None
    } else {
        let offset = count(&body["IndexedOffset"])?;
        (offset < total).then_some(Position::Offset(offset))
    };
    Ok(Page { rows, next })
}

fn text(v: &Value) -> Change<Body> {
    match (v["BodyType"].as_str(), v["Value"].as_str()) {
        (Some("Text"), Some(value)) => Change::Set(Body::Text(value.into())),
        _ => Change::Omitted,
    }
}

pub(super) fn thread(data: &Value, requested: &ConversationId) -> Result<Messages> {
    let conversation = &single(data)?["Conversation"];
    if id::<ConversationId>(&conversation["ConversationId"])? != *requested {
        return Err(Error::Identity);
    }
    let nodes = array(&conversation["ConversationNodes"])?;
    let mut messages = Messages {
        items: Vec::new(),
        unsupported: 0,
        truncated: conversation["TotalConversationNodesCount"]
            .as_u64()
            .is_some_and(|n| n > nodes.len() as u64),
    };
    for node in nodes {
        if node["Items"].is_null() {
            continue;
        }
        for item in array(&node["Items"])? {
            if item["__type"] != "Message:#Exchange" {
                messages.unsupported += 1;
                continue;
            }
            if !item["ConversationId"].is_null()
                && id::<ConversationId>(&item["ConversationId"])? != *requested
            {
                return Err(Error::Identity);
            }
            messages.truncated |= item["UniqueBody"]["IsTruncated"] == true
                || item["NormalizedBody"]["IsTruncated"] == true;
            messages.items.push(ItemUpdate {
                id: id(&item["ItemId"])?,
                folder: if item["ParentFolderId"].is_null() {
                    None
                } else {
                    Some(id(&item["ParentFolderId"])?)
                },
                sender: sender(&item["From"]).or_else(|| sender(&item["Sender"])),
                preview: item["Preview"].as_str().map(String::from),
                unique_body: text(&item["UniqueBody"]),
                normalized_body: text(&item["NormalizedBody"]),
            });
        }
    }
    Ok(messages)
}
