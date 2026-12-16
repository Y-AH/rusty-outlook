use super::*;
use outlook_core::ReadingText;
use serde_json::json;

pub(super) fn startup() -> Value {
    json!({
        "owaUserConfig":{"SessionSettings":{
            "IsExplicitLogon":false,"IsShadowMailbox":false,
            "UserEmailAddress":"alex@example.invalid","LogonEmailAddress":"Alex@example.invalid",
            "ExternalDirectoryTenantGuid":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
            "ExternalDirectoryUserGuid":"bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
            "MailboxGuid":"cccccccc-cccc-cccc-cccc-cccccccccccc"
        }},
        "findFolders":single(json!({"RootFolder":{"Folders":[
            {"FolderId":{"Id":"C"},"FolderClass":"IPF.Appointment"},
            {"FolderId":{"Id":"S"},"FolderClass":"IPF.Note","DisplayName":"Inbox"},
            {"FolderId":{"Id":"In"},"FolderClass":"IPF.Note","DisplayName":"Entrée",
                "DistinguishedFolderId":"inbox","UnreadCount":3}
        ]}}))
    })
}

fn single(mut message: Value) -> Value {
    message["ResponseClass"] = json!("Success");
    message["ResponseCode"] = json!("NoError");
    json!({"Body":{"ResponseMessages":{"Items":[message]}}})
}

pub(super) fn page() -> Value {
    json!({"Body":{"ResponseClass":"Success","ResponseCode":"NoError",
    "FolderId":{"Id":"In"},"TotalConversationsInView":3,"IndexedOffset":2,
    "Conversations":[
        {"ConversationId":{"Id":"Ab"},"LastDeliveryTime":"2026-12-11T09:00:01+03:00",
        "ConversationTopic":"Morning","UnreadCount":1,"GlobalUnreadCount":1},
        {"ConversationId":{"Id":"ab"},"LastDeliveryTime":"2026-12-11T09:00:00Z",
        "UnreadCount":0,"GlobalUnreadCount":2}
    ]}})
}

pub(super) fn thread() -> Value {
    single(
        json!({"Conversation":{"ConversationId":{"Id":"Ab"},"TotalConversationNodesCount":3,
        "ConversationNodes":[{"Items":[
          {"__type":"Message:#Exchange","ItemId":{"Id":"one"},"ParentFolderId":{"Id":"S"},
           "UniqueBody":{"BodyType":"Text","Value":"https://track.invalid/link"}},
          {"__type":"MeetingRequest:#Exchange","ItemId":{"Id":"two"}},
          {"__type":"Message:#Exchange","ItemId":{"Id":"three"},"Preview":"Safe",
           "UniqueBody":{"BodyType":"HTML","Value":"<img src='https://track.invalid/1'><style>@import url(https://track.invalid/style)</style><script>fetch('/')</script>"}}
        ]}]}}),
    )
}

struct Fake(std::vec::IntoIter<(&'static str, Value)>);
impl Transport for Fake {
    fn read(&mut self, read: Read<'_>) -> Result<Value> {
        let (expected, reply) = self.0.next().expect("unexpected network operation");
        assert_eq!(read.request()["action"], expected);
        Ok(reply)
    }
}

#[test]
fn opening_mail_only_reads_and_preserves_folder_state() {
    let fake = Fake(
        vec![
            ("StartupData", startup()),
            ("FindConversation", page()),
            ("StartupData", startup()),
            ("GetConversationItems", thread()),
            ("StartupData", startup()),
        ]
        .into_iter(),
    );
    let (mut service, Inbox { mut mail, .. }) = Service::connect(fake).unwrap();
    assert_eq!(mail.folders().len(), 2);
    assert_eq!(
        mail.active_folder().unwrap().name.as_deref(),
        Some("Entrée")
    );
    assert_eq!(mail.next_page().unwrap().position(), &Position::Offset(2));
    let id = "Ab".parse().unwrap();
    let messages = service.thread(&id).unwrap();
    assert_eq!(messages.unsupported, 1);
    assert!(messages.truncated);
    mail.thread_mut(id.clone())
        .merge(messages.items.into_iter().map(Ok));
    let items = mail.thread(&id).unwrap().items();
    assert_eq!(
        items[0].reading_text(),
        ReadingText::Unique("https://track.invalid/link")
    );
    assert_eq!(items[0].folder.as_ref().unwrap().as_str(), "S");
    assert_eq!(items[1].reading_text(), ReadingText::Preview("Safe"));
    let inbox = mail.active_folder().unwrap();
    assert_eq!(inbox.unread, Some(3));
    assert!(inbox.rows()[0].unread.is_unread_in_folder());
    assert!(!inbox.rows()[1].unread.is_unread_in_folder());
    assert_eq!(service.transport.0.len(), 0);
}

#[test]
fn missing_delegated_or_changed_identity_never_publishes_mail() {
    for (key, value) in [
        ("IsExplicitLogon", json!(true)),
        ("IsShadowMailbox", json!(true)),
        ("LogonEmailAddress", json!("other@example.invalid")),
        ("MailboxGuid", Value::Null),
        (
            "ExternalDirectoryUserGuid",
            json!("dddddddd-dddd-dddd-dddd-dddddddddddd"),
        ),
        ("MailboxGuid", json!("eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee")),
    ] {
        let mut changed = startup();
        changed["owaUserConfig"]["SessionSettings"][key] = value;
        let fake = Fake(
            vec![
                ("StartupData", startup()),
                ("FindConversation", page()),
                ("StartupData", changed),
            ]
            .into_iter(),
        );
        assert!(Service::connect(fake).is_err());
    }
}

#[test]
fn mismatched_or_failed_responses_do_not_become_empty_mail() {
    assert!(matches!(
        wire::page(&page(), &"in".parse().unwrap()),
        Err(Error::Identity)
    ));
    assert!(matches!(
        wire::thread(&thread(), &"ab".parse().unwrap()),
        Err(Error::Identity)
    ));
    let mut denied = thread();
    denied["Body"]["ResponseMessages"]["Items"][0]["ResponseCode"] = json!("ErrorAccessDenied");
    assert!(matches!(
        wire::thread(&denied, &"Ab".parse().unwrap()),
        Err(Error::AccessDenied)
    ));
    let mut malformed = page();
    malformed["Body"]["Conversations"][1]["UnreadCount"] = json!(-1);
    assert!(wire::page(&malformed, &"In".parse().unwrap()).is_err());
}

#[test]
fn opaque_values_cannot_select_an_action_or_destination() {
    let value = "x\",&action=CreateItem#https://track.invalid";
    let thread = Read::Thread(&value.parse().unwrap()).request();
    assert_eq!(
        thread["path"],
        "/owa/service.svc?action=GetConversationItems&app=Mail"
    );
    assert_eq!(
        thread["body"]["Body"]["Conversations"][0]["ConversationId"]["Id"],
        value
    );
    assert_eq!(thread["body"]["Body"]["Action"], "ReturnRootNode");
    let page = Read::Page(&value.parse().unwrap(), 50).request();
    assert_eq!(
        page["path"],
        "/owa/service.svc?action=FindConversation&app=Mail"
    );
    assert_eq!(page["body"]["Body"]["Paging"]["Offset"], 50);
    assert_eq!(
        Read::Startup.request()["path"],
        "/owa/startupdata.ashx?app=Mail"
    );
}

#[test]
fn empty_folder_and_last_page_end_paging() {
    let mut response = page();
    let folder = "In".parse().unwrap();
    response["Body"]["TotalConversationsInView"] = json!(2);
    assert!(wire::page(&response, &folder).unwrap().next.is_none());
    response["Body"]["TotalConversationsInView"] = json!(0);
    response["Body"]["Conversations"] = Value::Null;
    response["Body"]["IndexedOffset"] = Value::Null;
    let empty = wire::page(&response, &folder).unwrap();
    assert!(empty.rows.is_empty());
    assert!(empty.next.is_none());
}

#[test]
fn reject_an_identity_change_while_opening_a_thread() {
    let mut changed = startup();
    changed["owaUserConfig"]["SessionSettings"]["MailboxGuid"] =
        json!("eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee");
    let fake = Fake(
        vec![
            ("StartupData", startup()),
            ("FindConversation", page()),
            ("StartupData", startup()),
            ("GetConversationItems", thread()),
            ("StartupData", changed),
        ]
        .into_iter(),
    );
    let (mut service, _) = Service::connect(fake).unwrap();
    assert!(matches!(
        service.thread(&"Ab".parse().unwrap()),
        Err(Error::Identity)
    ));
}
