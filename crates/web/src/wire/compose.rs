//! Fixed compose operations. Only Send can request transport submission.
use super::*;
use crate::{SavedDraft, SensitivityLabel, Version};
use outlook_core::compose::{Draft, Response};

pub(crate) enum Operation<'a> {
    Inspect(&'a ItemId),
    Create(&'a Draft, &'a FolderId, Option<&'a str>),
    Update(&'a Draft, &'a Version),
    Send(
        &'a Draft,
        &'a Version,
        &'a FolderId,
        Option<(&'a SensitivityLabel, &'a str, &'a str)>,
    ),
    Discard(&'a Version),
    Upload(&'a Version, &'a str, &'a [u8]),
    Remove(&'a outlook_core::AttachmentId),
    Download(&'a outlook_core::AttachmentId),
}

fn target(folder: &FolderId) -> Value {
    json!({"__type":"TargetFolderId:#Exchange",
        "BaseFolderId":{"__type":"FolderId:#Exchange","Id":folder.as_str()}})
}

fn item_id(id: &ItemId, key: &str) -> Value {
    json!({"__type":"ItemId:#Exchange","Id":id.as_str(),"ChangeKey":key})
}

fn fields(draft: &Draft, sending: bool) -> Result<Value> {
    let addresses = draft.validate(sending).map_err(|_| Error::Checkpoint)?;
    let recipients = addresses.map(|group| {
        group.into_iter().map(|address|
        json!({"Name":address,"EmailAddress":address,"RoutingType":"SMTP","MailboxType":"OneOff"})
    ).collect::<Vec<_>>()
    });
    Ok(json!({
        "ToRecipients":recipients[0],"CcRecipients":recipients[1],"BccRecipients":recipients[2],
        "Subject":draft.subject,"Body":{"BodyType":"Text","Value":draft.body},
        "IsDeliveryReceiptRequested":false,"IsReadReceiptRequested":false
    }))
}

impl Operation<'_> {
    pub(crate) fn request(&self) -> Result<Value> {
        let (action, body) = match *self {
            Self::Inspect(item) => {
                let mut shape = item_shape();
                shape["AdditionalProperties"] = json!(
                    [
                        "Body",
                        "Subject",
                        "ToRecipients",
                        "CcRecipients",
                        "BccRecipients",
                        "IsDraft",
                        "ItemParentId",
                        "ConversationId",
                        "InternetMessageId",
                        "HasAttachments",
                        "Attachments",
                        "IsSubmitted",
                        "ItemClass",
                        "From",
                        "ReplyTo"
                    ]
                    .map(|key| json!({"__type":"PropertyUri:#Exchange","FieldURI":key}))
                );
                (
                    "GetItem",
                    json!({"__type":"GetItemRequest:#Exchange","ItemShape":shape,
                    "ItemIds":[{"__type":"ItemId:#Exchange","Id":item.as_str()}]}),
                )
            }
            Self::Create(draft, drafts, source_key) => {
                let mut message = fields(draft, false)?;
                message["__type"] = json!("Message:#Exchange");
                if let Some((kind, id)) = &draft.reference {
                    message["ReferenceItemId"] = item_id(id, source_key.ok_or(Error::Checkpoint)?);
                    message["__type"] = json!(match kind {
                        Response::Reply => "ReplyToItem:#Exchange",
                        Response::ReplyAll => "ReplyAllToItem:#Exchange",
                        Response::Forward => "ForwardItem:#Exchange",
                    });
                    // The editor supplies the full plain-text quote. Never request
                    // server-generated recipients or copy an attachment list.
                    message["NewBodyContent"] = message["Body"].take();
                    message.as_object_mut().unwrap().remove("Body");
                }
                (
                    "CreateItem",
                    json!({"__type":"CreateItemRequest:#Exchange",
                    "Items":[message],"MessageDisposition":"SaveOnly","ComposeOperation":"newMail",
                    "SavedItemFolderId":target(drafts),"SendOnNotFoundError":false,
                    "ShouldSuppressReadReceipt":true,"SuppressMarkAsReadOnReplyOrForward":true,
                    "ItemShape":{"__type":"ItemResponseShape:#Exchange","BaseShape":"IdOnly"}}),
                )
            }
            Self::Update(draft, version) | Self::Send(draft, version, _, _) => {
                let sending = matches!(self, Self::Send(..));
                let values = fields(draft, sending)?;
                let mut updates = values
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(field, value)| {
                        json!({"__type":"SetItemField:#Exchange",
                        "Path":{"__type":"PropertyUri:#Exchange","FieldURI":field},
                        "Item":{"__type":"Message:#Exchange",(field):value}})
                    })
                    .collect::<Vec<_>>();
                if let Self::Send(_, _, _, Some((label, tenant_id, set_date))) = self {
                    updates.extend(label.update_fields(tenant_id, set_date));
                }
                let mut body = json!({"__type":"UpdateItemRequest:#Exchange",
                    "ConflictResolution":"NeverOverwrite","ComposeOperation":"newMail",
                    "MessageDisposition":"SaveOnly","SendOnNotFoundError":false,
                    "SuppressReadReceipts":true,"PromoteInlineAttachments":false,
                    "ItemChanges":[{"__type":"ItemChange:#Exchange",
                        "ItemId":item_id(&version.item,&version.change_key),"Updates":updates}],
                    "ItemShape":{"__type":"ItemResponseShape:#Exchange","BaseShape":"IdOnly"}});
                if let Self::Send(_, _, sent, _) = self {
                    body["MessageDisposition"] = json!("SendAndSaveCopy");
                    body["SavedItemFolderId"] = target(sent);
                }
                ("UpdateItem", body)
            }
            Self::Upload(v, name, bytes) => {
                use base64::prelude::*;
                (
                    "CreateAttachment",
                    json!({"__type":"CreateAttachmentRequest:#Exchange",
                    "ParentItemId":item_id(&v.item,&v.change_key),
                    "Attachments":[{"__type":"FileAttachment:#Exchange","Name":name,
                        "IsInline":false,"Content":BASE64_STANDARD.encode(bytes)}]}),
                )
            }
            Self::Remove(id) => (
                "DeleteAttachment",
                json!({"__type":"DeleteAttachmentRequest:#Exchange",
                "AttachmentIds":[{"__type":"AttachmentId:#Exchange","Id":id.as_str()}]}),
            ),
            Self::Download(id) => {
                let query = url::form_urlencoded::Serializer::new(String::new())
                    .append_pair("id", id.as_str())
                    .append_pair("isDownload", "true")
                    .finish();
                return Ok(
                    json!({"action":"GetFileAttachment","path":format!("/owa/service.svc/s/GetFileAttachment?{query}")}),
                );
            }
            Self::Discard(version) => (
                "DeleteItem",
                json!({"__type":"DeleteItemRequest:#Exchange",
                "DeleteType":"MoveToDeletedItems","SuppressReadReceipts":true,
                "ItemIds":[item_id(&version.item,&version.change_key)]}),
            ),
        };
        let mut request = service_request(action, "V2018_01_08", body);
        request["compose"] = json!(true);
        Ok(request)
    }
}

pub(crate) fn result<'a>(data: &'a Value, kind: &str) -> Result<&'a Value> {
    let msg = single(data)?;
    let common = matches!(kind, "GetItem" | "CreateItem")
        && msg["__type"] == "ItemInfoResponseMessage:#Exchange";
    let attachment =
        kind == "CreateAttachment" && msg["__type"] == "AttachmentInfoResponseMessage:#Exchange";
    if !common && !attachment && msg["__type"] != format!("{kind}ResponseMessage:#Exchange") {
        return Err(Error::Protocol);
    }
    Ok(msg)
}

pub(crate) fn saved_id(data: &Value, kind: &str) -> Result<ItemId> {
    let [item] = array(&result(data, kind)?["Items"])? else {
        return Err(Error::Protocol);
    };
    id(&item["ItemId"])
}

pub(crate) fn inspected<'a>(data: &'a Value, expected: &ItemId) -> Result<&'a Value> {
    let [item] = array(&result(data, "GetItem")?["Items"])? else {
        return Err(Error::Protocol);
    };
    if id::<ItemId>(&item["ItemId"])? != *expected
        || item["__type"] != "Message:#Exchange"
        || protected(item)
        || item["ItemClass"]
            .as_str()
            .is_some_and(|class| class != "IPM.Note")
    {
        return Err(Error::Checkpoint);
    }
    Ok(item)
}

pub(crate) fn version(item: &Value) -> Result<Version> {
    Ok(Version {
        item: id(&item["ItemId"])?,
        change_key: required(&item["ItemId"]["ChangeKey"])?.into(),
        conversation: id(&item["ConversationId"])?,
        internet_id: item["InternetMessageId"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(String::from),
    })
}

pub(crate) fn located(item: &Value, folder: &FolderId, draft: bool) -> bool {
    item["ParentFolderId"]["Id"] == folder.as_str() && item["IsDraft"] == draft
}

pub(crate) fn draft(item: &Value, folder: &FolderId, own: &str) -> Result<SavedDraft> {
    if !located(item, folder, true)
        || item["IsSubmitted"] == true
        || item["IsSendIndividually"] == true
        || (!item["From"].is_null()
            && !item["From"]["Mailbox"]["EmailAddress"]
                .as_str()
                .is_some_and(|a| a.eq_ignore_ascii_case(own)))
        || !item["ReplyTo"].as_array().is_none_or(Vec::is_empty)
    {
        return Err(Error::Checkpoint);
    }
    let addresses = |field: &str| -> Result<String> {
        if item[field].is_null() {
            return Ok(String::new());
        }
        array(&item[field])?
            .iter()
            .map(|r| {
                let r = r.get("Mailbox").unwrap_or(r);
                let a = required(&r["EmailAddress"])?;
                if !outlook_core::compose::suggestion(a) {
                    return Err(Error::Checkpoint);
                }
                Ok(a)
            })
            .collect::<Result<Vec<_>>>()
            .map(|a| a.join("; "))
    };
    let body = &item["Body"];
    if body["IsTruncated"] == true || body["BodyType"] != "Text" {
        return Err(Error::Checkpoint);
    }
    let draft = Draft {
        reference: None,
        to: addresses("ToRecipients")?,
        cc: addresses("CcRecipients")?,
        bcc: addresses("BccRecipients")?,
        subject: item["Subject"].as_str().unwrap_or_default().into(),
        body: body["Value"]
            .as_str()
            .ok_or(Error::Protocol)?
            .replace("\r\n", "\n"),
    };
    draft.validate(false).map_err(|_| Error::Checkpoint)?;
    let attachments = super::details(item).attachments.unwrap_or_default();
    let mut ids = HashSet::new();
    if (item["HasAttachments"] == true && attachments.is_empty())
        || item["Attachments"]
            .as_array()
            .is_some_and(|a| a.len() != attachments.len())
        || attachments
            .iter()
            .any(|a| a.id.as_ref().is_none_or(|id| !ids.insert(id)))
    {
        return Err(Error::Checkpoint);
    }
    Ok(SavedDraft {
        version: version(item)?,
        draft,
        attachments,
    })
}
