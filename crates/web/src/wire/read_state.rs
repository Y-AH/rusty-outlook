//! Fixed OWA operations. A message ID and a conversation ID are never interchangeable.
use super::{Error, Result, array, id, service_request, single};
use crate::{ReadScope, SetRead};
use outlook_core::{FolderId, ItemId};
use serde_json::{Value, json};

impl SetRead {
    pub(crate) fn request(&self, folder: &FolderId) -> Value {
        match &self.scope {
            ReadScope::Message(item) => service_request(
                "UpdateItem",
                "V2018_01_08",
                json!({
                    "__type":"UpdateItemRequest:#Exchange",
                    "ItemChanges":[{
                        "__type":"ItemChange:#Exchange",
                        "ItemId":{"__type":"ItemId:#Exchange","Id":item.as_str()},
                        "Updates":[{
                            "__type":"SetItemField:#Exchange",
                            "Path":{"__type":"PropertyUri:#Exchange","FieldURI":"IsRead"},
                            "Item":{"__type":"Message:#Exchange","IsRead":self.read}
                        }]
                    }],
                    "ConflictResolution":"AlwaysOverwrite",
                    "MessageDisposition":"SaveOnly",
                    "SuppressReadReceipts":true
                }),
            ),
            ReadScope::ConversationInFolder => service_request(
                "ApplyConversationAction",
                "V2018_01_08",
                json!({
                    "__type":"ApplyConversationActionRequest:#Exchange",
                    "ConversationActions":[{
                        "__type":"ConversationAction:#Exchange",
                        "Action":"SetReadState",
                        "ConversationId":{"__type":"ItemId:#Exchange","Id":self.conversation.as_str()},
                        "IsRead":self.read,
                        "SuppressReadReceipts":true,
                        "ContextFolderId":{"__type":"TargetFolderId:#Exchange",
                            "BaseFolderId":{"__type":"FolderId:#Exchange","Id":folder.as_str()}}
                    }],
                    "ReturnMovedItemIds":false
                }),
            ),
        }
    }

    pub(crate) fn validate_result(&self, data: &Value) -> Result<()> {
        let result = single(data)?;
        match &self.scope {
            ReadScope::Message(expected) => {
                if result["__type"] != "UpdateItemResponseMessage:#Exchange" {
                    return Err(Error::Protocol);
                }
                let [item] = array(&result["Items"])? else {
                    return Err(Error::Protocol);
                };
                if id::<ItemId>(&item["ItemId"])? != *expected {
                    return Err(Error::Identity);
                }
            }
            ReadScope::ConversationInFolder => {
                if result["__type"] != "ApplyConversationActionResponseMessage:#Exchange" {
                    return Err(Error::Protocol);
                }
            }
        }
        Ok(())
    }
}
