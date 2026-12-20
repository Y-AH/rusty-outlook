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

pub(super) fn single(mut message: Value) -> Value {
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
        "ConversationNodes":[{"InternetMessageId":"<synthetic>","ParentInternetMessageId":"<parent>","IsRootNode":false,"Items":[
          {"__type":"Message:#Exchange","ItemId":{"Id":"one"},"ParentFolderId":{"Id":"S"},"DateTimeReceived":"2026-12-11T09:00:01+03:00",
           "UniqueBody":{"BodyType":"Text","Value":"https://track.invalid/link"}},
          {"__type":"MeetingRequest:#Exchange","ItemId":{"Id":"two"}},
          {"__type":"Message:#Exchange","ItemId":{"Id":"three"},"Preview":"Safe",
           "UniqueBody":{"BodyType":"HTML","Value":"<img src='https://track.invalid/1'><style>@import url(https://track.invalid/style)</style><script>fetch('/')</script>"}}
        ]}]}}),
    )
}

pub(super) fn items() -> Value {
    single(
        json!({"Items":[{"__type":"Message:#Exchange","ItemId":{"Id":"three"},"ConversationId":{"Id":"Ab"},"Preview":"Safe"}]}),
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
fn connection_errors_preserve_stage_and_never_publish_an_inbox() {
    struct Replies(std::vec::IntoIter<Result<Value>>);
    impl Transport for Replies {
        fn read(&mut self, _: Read<'_>) -> Result<Value> {
            self.0.next().expect("unexpected retry")
        }
    }

    for (responses, expected) in [
        (
            vec![Err(Error::StartupUnauthorized)],
            Error::StartupUnauthorized,
        ),
        (vec![Err(Error::AccessDenied)], Error::AccessDenied),
        (vec![Err(Error::Protocol)], Error::StartupResponse),
        (
            vec![Ok(startup()), Err(Error::Expired)],
            Error::InboxUnauthorized,
        ),
        (
            vec![Ok(startup()), Err(Error::Protocol)],
            Error::InboxResponse,
        ),
        (
            vec![Ok(startup()), Ok(page()), Err(Error::AccessDenied)],
            Error::AccessDenied,
        ),
    ] {
        assert_eq!(
            Service::connect(Replies(responses.into_iter())).err(),
            Some(expected)
        );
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
            ("GetItem", items()),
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
    let messages = service.thread(&id, &Thread::default(), || true).unwrap();
    assert_eq!(messages.nodes[0].message.as_str(), "<synthetic>");
    assert_eq!(
        messages.nodes[0].parent.as_ref().unwrap().as_str(),
        "<parent>"
    );
    assert_eq!(messages.nodes[0].items.len(), 3);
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
    assert_eq!(
        items[0].received_at,
        Some(mail.active_folder().unwrap().rows()[0].received_at)
    );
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
        wire::thread(&thread(), &"ab".parse().unwrap(), &[]),
        Err(Error::Identity)
    ));
    let mut denied = thread();
    denied["Body"]["ResponseMessages"]["Items"][0]["ResponseCode"] = json!("ErrorAccessDenied");
    assert!(matches!(
        wire::thread(&denied, &"Ab".parse().unwrap(), &[]),
        Err(Error::AccessDenied)
    ));
    let mut malformed = page();
    malformed["Body"]["Conversations"][1]["UnreadCount"] = json!(-1);
    assert!(wire::page(&malformed, &"In".parse().unwrap()).is_err());
}

#[test]
fn opaque_values_cannot_select_an_action_or_destination() {
    let value = "x\",&action=CreateItem#https://track.invalid";
    let thread = Read::Thread(&value.parse().unwrap(), None).request();
    assert_eq!(
        thread["path"],
        "/owa/service.svc?action=GetConversationItems&app=Mail"
    );
    assert_eq!(
        thread["body"]["Body"]["Conversations"][0]["ConversationId"]["Id"],
        value
    );
    assert_eq!(thread["body"]["Body"]["Action"], "ReturnRootNode");
    let page = Read::Page(&value.parse().unwrap(), &Position::Offset(50)).request();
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
            ("GetItem", items()),
            ("StartupData", changed),
        ]
        .into_iter(),
    );
    let (mut service, _) = Service::connect(fake).unwrap();
    assert!(matches!(
        service.thread(&"Ab".parse().unwrap(), &Thread::default(), || true),
        Err(Error::Identity)
    ));
}

#[test]
fn inclusive_condition_uses_last_key_as_data() {
    let mut data = page();
    data["Body"]["Conversations"][1]["InstanceKey"] = json!("aB+/=");
    let folder = "In".parse().unwrap();
    let next = wire::page(&data, &folder).unwrap().next.unwrap();
    let request = Read::Page(&folder, &next).request();
    let paging = &request["body"]["Body"]["Paging"];
    assert_eq!(paging["__type"], "SeekToConditionPageView:#Exchange");
    assert_eq!(
        paging["Condition"]["Item"]["FieldURIOrConstant"]["Item"]["Value"],
        "aB+/="
    );
    data["Body"]["Conversations"] = json!([]);
    assert!(wire::page(&data, &folder).is_err());
}

#[test]
fn refresh_combines_named_hierarchy_and_sparse_counts() {
    let mut hierarchy = startup();
    hierarchy["findFolders"]["Body"]["ResponseMessages"]["Items"][0]["RootFolder"]["Folders"][2]
        ["ParentFolderId"] = json!({"Id":"root"});
    let data = single(
        json!({"RootFolder":{"ParentFolder":{"FolderId":{"Id":"root"}},
        "Folders":[{"FolderId":{"Id":"In"},"UnreadCount":7}]}}),
    );
    let fake = Fake(
        vec![
            ("StartupData", hierarchy),
            ("FindFolder", data),
            ("StartupData", startup()),
        ]
        .into_iter(),
    );
    let mut service = Service {
        guarded_inbox: None,
        capabilities: Capabilities::default(),
        identity: wire::identity(&startup()).unwrap(),
        transport: fake,
    };
    let folders = service.folders().unwrap();
    assert_eq!(folders[0].name.as_deref(), Some("Entrée"));
    assert_eq!(folders[0].unread, Some(7));
    assert!(matches!(&folders[0].parent,Change::Set(id) if id.as_str()=="root"));
    assert_eq!(folders[1].unread, None);
}

#[test]
fn item_statuses_are_correlated_by_case_sensitive_id() {
    let mut data = items();
    let responses = data["Body"]["ResponseMessages"]["Items"]
        .as_array_mut()
        .unwrap();
    responses[0]["Items"][0]["NormalizedBody"] = json!({"BodyType":"Text","Value":"response"});
    responses.push(json!({"ResponseClass":"Error","ResponseCode":"ErrorItemNotFound"}));
    let id = "Ab".parse().unwrap();
    let ids = ["Three".parse().unwrap(), "three".parse().unwrap()];
    let mut result = Messages::default();
    wire::batch(&data, &id, &ids, &mut result).unwrap();
    assert_eq!(result.failed, &ids[..1]);
    assert!(
        matches!(&result.items[0].normalized_body,Change::Set(outlook_core::Body::Text(body)) if body=="response")
    );
    assert_eq!(
        wire::batch(&data, &id, &ids[..1], &mut result),
        Err(Error::Identity)
    );
    data["Body"]["ResponseMessages"]["Items"][1]["ResponseCode"] = json!("ErrorAccessDenied");
    assert_eq!(
        wire::batch(&data, &id, &ids, &mut result),
        Err(Error::AccessDenied)
    );
}

#[test]
fn rejected_thread_state_retries_once_and_skips_cached_bodies() {
    let mut data = thread();
    data["Body"]["ResponseMessages"]["Items"][0]["Conversation"]["SyncState"] = json!("new");
    let mut rejected = thread();
    rejected["Body"]["ResponseMessages"]["Items"][0]["ResponseCode"] =
        json!("ErrorInvalidSyncStateData");
    let fake = Fake(
        vec![
            ("GetConversationItems", rejected),
            ("GetConversationItems", data),
            ("StartupData", startup()),
        ]
        .into_iter(),
    );
    let mut service = Service {
        guarded_inbox: None,
        capabilities: Capabilities::default(),
        identity: wire::identity(&startup()).unwrap(),
        transport: fake,
    };
    let id = "Ab".parse().unwrap();
    let request = Read::Thread(&id, Some("old")).request();
    assert_eq!(
        request["body"]["Body"]["Conversations"][0]["SyncState"],
        "old"
    );
    let mut previous = Thread::default();
    previous.sync_state = Some("old".into());
    let mut update = wire::thread(&thread(), &id, &[])
        .unwrap()
        .items
        .pop()
        .unwrap();
    update.normalized_body = Change::Set(outlook_core::Body::Text("cached".into()));
    previous.merge([Ok(update)]);
    let messages = service.thread(&id, &previous, || true).unwrap();
    assert_eq!(messages.sync_state.as_deref(), Some("new"));
    assert!(messages.failed.is_empty());
    assert!(messages.reset_sync);
    previous.apply(messages);
    assert!(previous.sync_state.is_none());
}

#[test]
fn malformed_nodes_and_unknown_item_kinds_are_distinct() {
    let id = "Ab".parse().unwrap();
    for bad in [Value::Null, json!({"Items":{}}), json!({"Items":[{}]})] {
        let mut data = thread();
        data["Body"]["ResponseMessages"]["Items"][0]["Conversation"]["ConversationNodes"] =
            json!([bad]);
        assert!(matches!(
            wire::thread(&data, &id, &[]),
            Err(Error::Protocol)
        ));
    }
    let mut data = thread();
    data["Body"]["ResponseMessages"]["Items"][0]["Conversation"]["ConversationNodes"][0]["Items"]
        [0]["__type"] = json!("FutureKind");
    assert_eq!(wire::thread(&data, &id, &[]).unwrap().unsupported, 2);
}

#[test]
fn shifted_condition_boundary_requires_replacement() {
    let mut data = page();
    data["Body"]["Conversations"][0]["InstanceKey"] = json!("Ab");
    let fake = Fake(vec![("FindConversation", data), ("StartupData", startup())].into_iter());
    let mut service = Service {
        guarded_inbox: None,
        capabilities: Capabilities::default(),
        identity: wire::identity(&startup()).unwrap(),
        transport: fake,
    };
    assert!(matches!(
        service.page(&"In".parse().unwrap(), &Position::InstanceKey("ab".into())),
        Err(Error::Checkpoint)
    ));
}

#[test]
fn missing_bodies_are_requested_in_bounded_batches() {
    struct Batches(Vec<usize>);
    impl Transport for Batches {
        fn read(&mut self, read: Read<'_>) -> Result<Value> {
            match read {
                Read::Startup => Ok(startup()),
                Read::Thread(..) => {
                    let items=(0..101).map(|n|json!({"__type":"Message:#Exchange","ItemId":{"Id":format!("i{n}")}})).collect::<Vec<_>>();
                    Ok(single(
                        json!({"Conversation":{"ConversationId":{"Id":"Ab"},"ConversationNodes":[{"Items":items}]}}),
                    ))
                }
                Read::Items(ids) => {
                    self.0.push(ids.len());
                    let items=ids.iter().map(|id|json!({"__type":"Message:#Exchange","ItemId":{"Id":id.as_str()},"NormalizedBody":{"BodyType":"Text","Value":"ok"}})).collect::<Vec<_>>();
                    Ok(single(json!({"Items":items})))
                }
                _ => panic!("unexpected read"),
            }
        }
    }
    let mut service = Service {
        guarded_inbox: None,
        capabilities: Capabilities::default(),
        identity: wire::identity(&startup()).unwrap(),
        transport: Batches(Vec::new()),
    };
    let messages = service
        .thread(&"Ab".parse().unwrap(), &Thread::default(), || true)
        .unwrap();
    assert_eq!(service.transport.0, [10; 10]);
    assert!(messages.truncated);
    let mut thread = outlook_core::Thread::default();
    thread.apply(messages);
    assert_eq!(thread.cached_bodies().len(), 100);
    assert_eq!(thread.items().len(), 101);
}

pub(super) fn boot_request() -> Value {
    json!({
        "url":"https://outlook.office.com/owa/startupdata.ashx?app=Mail&n=7",
        "method":"POST", "headers":{
            "action":"StartupData", "X-Message-Count":"25",
            "folderparams":json!({"TimeZoneStr":"UTC","FolderPaneBitFlags":2}).to_string(),
            "messageparams":json!({
                "TimeZoneStr":"UTC","InboxReadingPanePosition":1,
                "BootWithConversationView":true,"IsFocusedInboxOn":true,
                "IsSenderScreeningSettingEnabled":false,"SortResults":[
                    {"Order":"Descending","Path":{"__type":"PropertyUri:#Exchange","FieldURI":"conversation:LastDeliveryOrRenewTime"}},
                    {"Order":"Descending","Path":{"__type":"PropertyUri:#Exchange","FieldURI":"conversation:LastDeliveryTime"}}
                ]
            }).to_string()
        }
    })
}

#[test]
fn only_the_bounded_browser_startup_read_is_admitted() {
    let request = boot_request();
    Read::Startup.validate_bootstrap(&request).unwrap();
    for url in [
        "https://outlook.office.com/owa/startupdata.ashx?app=Mail&action=UpdateItem",
        "https://outlook.office.com/owa/startupdata.ashx?app=Mail&n=1&n=2",
        "https://outlook.office.com/owa/startupdata.ashx?app=Mail&app=Mail",
        "https://outlook.office.com/owa/startupdata.ashx?app=Mail&n=foo",
        "https://outlook.office.com/owa/service.svc?action=UpdateItem",
        "https://other.invalid/owa/startupdata.ashx?app=Mail",
    ] {
        let mut other = request.clone();
        other["url"] = json!(url);
        assert!(Read::Startup.validate_bootstrap(&other).is_err());
    }
    for (field, value) in [
        ("method", json!("GET")),
        ("hasPostData", json!(true)),
        ("postData", json!("{}")),
        ("postDataEntries", json!([{}])),
    ] {
        let mut other = request.clone();
        other[field] = value;
        assert!(Read::Startup.validate_bootstrap(&other).is_err());
    }
    for (header, value) in [
        ("Action", "StartupData"),
        ("action", "UpdateItem"),
        ("X-Message-Count", "200"),
        ("X-OWA-UrlPostData", "extra"),
        ("X-HTTP-Method-Override", "DELETE"),
        ("messageparams", r#"{"MarkAsRead":true}"#),
        ("folderparams", "{}"),
    ] {
        let mut other = request.clone();
        other["headers"][header] = json!(value);
        assert!(Read::Startup.validate_bootstrap(&other).is_err());
    }
}

pub(super) fn bundled() -> Value {
    let mut data = startup();
    data["findConversation"] = page();
    data["findConversation"]["Body"]["Conversations"][0]["ItemIds"] = json!([{"Id":"three"}]);
    data
}

#[test]
fn startup_page_is_bound_to_one_identity_and_folder_without_more_requests() {
    let (mut service, inbox) =
        Service::connect(Fake(vec![("StartupData", bundled())].into_iter())).unwrap();
    assert!(inbox.previews_only);
    assert_eq!(inbox.mail.active_folder().unwrap().rows().len(), 2);
    assert_eq!(inbox.single_items[&"Ab".parse().unwrap()].as_str(), "three");
    assert!(inbox.mail.next_page().is_none());
    let mut different = bundled();
    different["owaUserConfig"]["SessionSettings"]["MailboxGuid"] =
        json!("dddddddd-dddd-dddd-dddd-dddddddddddd");
    service.transport =
        Fake(vec![("StartupData", different), ("StartupData", startup())].into_iter());
    assert!(matches!(service.checked_startup(), Err(Error::Identity)));
    let mut changed = bundled();
    changed["findConversation"]["Body"]["FolderId"]["Id"] = json!("in");
    assert!(matches!(wire::startup(&changed), Err(Error::Identity)));
    let mut denied = bundled();
    denied["findConversation"]["Body"]["ResponseCode"] = json!("ErrorAccessDenied");
    assert!(matches!(wire::startup(&denied), Err(Error::AccessDenied)));
    assert!(matches!(
        service.checked_startup(),
        Err(Error::StartupResponse)
    ));
}

#[test]
fn first_start_does_not_require_cached_view_preferences() {
    for prefs in [
        vec![],
        vec!["folderparams"],
        vec!["messageparams"],
        vec!["folderparams", "messageparams"],
    ] {
        let mut request = boot_request();
        let headers = request["headers"].as_object_mut().unwrap();
        for key in prefs {
            headers.remove(key);
        }
        headers.remove("X-Message-Count");
        Read::Startup.validate_bootstrap(&request).unwrap();
        for n in [10, 17, 25] {
            request["headers"]["X-Message-Count"] = json!(n.to_string());
            Read::Startup.validate_bootstrap(&request).unwrap();
        }
        for n in ["9", "0", "-1", "26", "17,20"] {
            request["headers"]["X-Message-Count"] = json!(n);
            assert_eq!(
                Read::Startup.validate_bootstrap(&request),
                Err(StartupCheck::Count)
            );
        }
    }
    for (key, check) in [
        ("messageparams", StartupCheck::MessageSettings),
        ("folderparams", StartupCheck::FolderSettings),
    ] {
        let mut request = boot_request();
        request["headers"][key] = json!("invalid");
        assert_eq!(Read::Startup.validate_bootstrap(&request), Err(check));
    }
}

#[test]
fn metadata_only_repair_is_retryable_without_refetching_the_thread() {
    let id: ConversationId = "Ab".parse().unwrap();
    let mut repaired = items();
    repaired["Body"]["ResponseMessages"]["Items"][0]["Items"][0]["NormalizedBody"] =
        json!({"BodyType":"Text","Value":"Complete text"});
    let fake = Fake(
        vec![
            ("StartupData", startup()),
            ("FindConversation", page()),
            ("StartupData", startup()),
            ("GetConversationItems", thread()),
            ("GetItem", items()),
            ("StartupData", startup()),
            ("GetItem", repaired),
            ("StartupData", startup()),
        ]
        .into_iter(),
    );
    let (mut service, mut inbox) = Service::connect(fake).unwrap();
    let previous = inbox.mail.thread_mut(id.clone());
    previous.apply(service.thread(&id, previous, || true).unwrap());
    let failed = "three".parse().unwrap();
    assert_eq!(previous.failed(), std::slice::from_ref(&failed));
    assert_eq!(
        previous.items()[1].reading_text(),
        ReadingText::Preview("Safe")
    );
    assert!(
        service
            .retry_item(&id, previous, &"one".parse().unwrap())
            .is_err()
    );
    previous.apply_items(service.retry_item(&id, previous, &failed).unwrap());
    assert!(previous.failed().is_empty());
    assert_eq!(previous.items().len(), 2);
    assert_eq!(
        previous.items()[1].reading_text(),
        ReadingText::Normalized("Complete text")
    );
    assert!(previous.truncated);
    assert_eq!(previous.unsupported, 1);
    assert_eq!(service.transport.0.len(), 0);
}

#[test]
fn protected_items_displace_cached_text_and_never_trigger_get_item() {
    let mut data = thread();
    let items = &mut data["Body"]["ResponseMessages"]["Items"][0]["Conversation"]["ConversationNodes"]
        [0]["Items"];
    items[0]["IsRightsManaged"] = json!(true);
    items[2]["IsRightsManaged"] = json!(true);
    let fake = Fake(
        vec![
            ("StartupData", startup()),
            ("FindConversation", page()),
            ("StartupData", startup()),
            ("GetConversationItems", data),
            ("StartupData", startup()),
        ]
        .into_iter(),
    );
    let (mut service, mut inbox) = Service::connect(fake).unwrap();
    let id: ConversationId = "Ab".parse().unwrap();
    let previous = inbox.mail.thread_mut(id.clone());
    previous.apply(wire::thread(&thread(), &id, &[]).unwrap());
    assert_eq!(previous.items().len(), 2);
    previous.apply(service.thread(&id, previous, || true).unwrap());
    assert!(previous.items().is_empty());
    assert_eq!(previous.unsupported, 3);
    assert!(previous.failed().is_empty());
}

#[test]
fn changed_node_only_preserves_parent_text_and_advances_sync() {
    let id: ConversationId = "Ab".parse().unwrap();
    let snapshot = |nodes: Value, state: &str| {
        single(json!({"Conversation":{
            "ConversationId":{"Id":"Ab"},"TotalConversationNodesCount":2,
            "SyncState":state,"ConversationNodes":nodes
        }}))
    };
    let a = json!({"InternetMessageId":"parent","Items":[{"__type":"Message:#Exchange",
        "ItemId":{"Id":"a"},"UniqueBody":{"BodyType":"Text","Value":"Parent"}}]});
    let mut b = json!({"InternetMessageId":"reply","ParentInternetMessageId":"parent","Items":[
        {"__type":"Message:#Exchange","ItemId":{"Id":"b"},"UniqueBody":{"BodyType":"Text","Value":"Reply"}}]});
    let initial = snapshot(json!([b, a]), "one");
    b["Items"][0]["UniqueBody"] = Value::Null;
    let delta = snapshot(json!([b]), "two");
    let fake = Fake(
        vec![
            ("StartupData", startup()),
            ("FindConversation", page()),
            ("StartupData", startup()),
            ("GetConversationItems", initial),
            ("StartupData", startup()),
            ("GetConversationItems", delta),
            ("StartupData", startup()),
        ]
        .into_iter(),
    );
    let (mut service, mut inbox) = Service::connect(fake).unwrap();
    let previous = inbox.mail.thread_mut(id.clone());
    for state in ["one", "two"] {
        previous.apply(service.thread(&id, previous, || true).unwrap());
        assert_eq!(previous.sync_state.as_deref(), Some(state));
        assert_eq!(previous.nodes().len(), 2);
        let parent = previous.parent_item(&previous.items()[0].id).unwrap();
        assert_eq!(parent.reading_text(), ReadingText::Unique("Parent"));
        assert_eq!(
            previous.items()[0].reading_text(),
            ReadingText::Unique("Reply")
        );
    }
}

#[test]
fn superseded_read_stops_before_next_batch() {
    let fake = Fake(
        vec![
            ("StartupData", startup()),
            ("FindConversation", page()),
            ("StartupData", startup()),
            ("GetConversationItems", thread()),
        ]
        .into_iter(),
    );
    let (mut service, _) = Service::connect(fake).unwrap();
    assert!(matches!(
        service.thread(&"Ab".parse().unwrap(), &Thread::default(), || false),
        Err(Error::Cancelled)
    ));
}

// Model a guarded session where the independent startup probe always fails.
// Rechecking must use the original non-interactive browser path.
struct Guarded(std::vec::IntoIter<(&'static str, Result<Value>)>);

impl Transport for Guarded {
    fn startup(&mut self) -> Result<Startup> {
        wire::startup(&bundled())
    }

    fn recheck(&mut self) -> Result<Startup> {
        let (action, reply) = self.0.next().expect("unexpected recheck");
        assert_eq!(action, "recheck");
        wire::startup(&reply?)
    }

    fn read(&mut self, read: Read<'_>) -> Result<Value> {
        let (action, reply) = self.0.next().expect("unexpected service request");
        assert_eq!(read.request()["action"], action);
        reply
    }
}

fn guarded(steps: Vec<(&'static str, Result<Value>)>) -> Service<Guarded> {
    let (service, inbox) = Service::connect(Guarded(steps.into_iter())).unwrap();
    assert!(inbox.previews_only);
    assert!(inbox.mail.next_page().is_none());
    assert_eq!(service.capabilities, Capabilities::default());
    service
}

#[test]
fn ambiguous_or_protected_startup_references_leave_previews_intact() {
    for case in [
        "empty",
        "multiple",
        "malformed",
        "duplicate",
        "ambiguous",
        "repeated row",
        "protected",
        "global",
    ] {
        let mut data = bundled();
        let rows = &mut data["findConversation"]["Body"]["Conversations"];
        match case {
            "empty" => rows[0]["ItemIds"] = json!([]),
            "multiple" => rows[0]["ItemIds"] = json!([{"Id":"three"},{"Id":"other"}]),
            "malformed" => rows[0]["ItemIds"] = json!([{"Id":" "}]),
            "duplicate" => rows[1]["ItemIds"] = json!([{"Id":"three"}]),
            "ambiguous" => rows[1]["ItemIds"] = json!([{"Id":"other"},{"Id":"three"}]),
            "repeated row" => rows[1]["ConversationId"] = json!({"Id":"Ab"}),
            "protected" => rows[0]["IsRightsManaged"] = json!(true),
            _ => rows[0]["GlobalItemIds"] = rows[0]["ItemIds"].take(),
        }
        let startup = wire::startup(&data).unwrap();
        assert!(startup.single_items.is_empty());
        assert_eq!(startup.bundled.unwrap().rows.len(), 2);
    }
}

fn inbox_body() -> Value {
    let mut data = items();
    let item = &mut data["Body"]["ResponseMessages"]["Items"][0]["Items"][0];
    item["ParentFolderId"] = json!({"Id":"In"});
    item["NormalizedBody"] = json!({"BodyType":"Text","Value":"Synthetic message"});
    data
}

#[test]
fn one_inbox_item_is_authorized_independently_and_never_retries_a_thread() {
    let mut service = guarded(vec![
        ("GetConversationItems", Err(Error::Http(401))),
        ("recheck", Ok(bundled())),
        ("recheck", Ok(bundled())),
        ("GetItem", Ok(inbox_body())),
        ("recheck", Ok(bundled())),
        ("recheck", Ok(bundled())),
        ("GetItem", Err(Error::Http(401))),
    ]);
    let id = "Ab".parse().unwrap();
    let item = "three".parse().unwrap();
    assert!(matches!(
        service.thread(&id, &Thread::default(), || true),
        Err(Error::ReadUnavailable)
    ));
    let message = service.inbox_message(&id, &item, || true).unwrap().unwrap();
    assert_eq!(
        message.reading_text(),
        ReadingText::Normalized("Synthetic message")
    );
    assert_eq!(service.capabilities.items, Access::Verified);
    assert_eq!(service.capabilities.threads, Access::Unavailable);
    assert_eq!(service.capabilities.lists, Access::Untested);
    assert_eq!(
        service.inbox_message(&id, &item, || true),
        Err(Error::Expired)
    );
}

#[test]
fn standalone_item_refusal_is_sticky_and_does_not_grant_thread_access() {
    let mut service = guarded(vec![
        ("recheck", Ok(bundled())),
        ("GetItem", Err(Error::Http(401))),
        ("recheck", Ok(bundled())),
    ]);
    for _ in 0..2 {
        assert_eq!(
            service.inbox_message(&"Ab".parse().unwrap(), &"three".parse().unwrap(), || true),
            Err(Error::ReadUnavailable)
        );
    }
    assert_eq!(service.capabilities.items, Access::Unavailable);
    assert_eq!(service.capabilities.threads, Access::Untested);
    assert_eq!(service.transport.0.len(), 0);
}

#[test]
fn standalone_item_requires_a_current_binding_and_stable_identity() {
    let id = "Ab".parse().unwrap();
    let item = "three".parse().unwrap();
    let mut changed = bundled();
    changed["findConversation"]["Body"]["Conversations"][0]["ItemIds"] = json!([{"Id":"new"}]);
    let mut service = guarded(vec![
        ("recheck", Ok(bundled())),
        ("recheck", Ok(changed.clone())),
    ]);
    assert_eq!(
        service.inbox_message(&id, &item, || false),
        Err(Error::Cancelled)
    );
    assert_eq!(
        service.inbox_message(&id, &item, || true),
        Err(Error::Checkpoint)
    );
    let mut other = bundled();
    other["owaUserConfig"]["SessionSettings"]["MailboxGuid"] =
        json!("dddddddd-dddd-dddd-dddd-dddddddddddd");
    for (last, error) in [(changed, Error::Checkpoint), (other, Error::Identity)] {
        let mut service = guarded(vec![
            ("recheck", Ok(bundled())),
            ("GetItem", Ok(inbox_body())),
            ("recheck", Ok(last)),
        ]);
        assert_eq!(service.inbox_message(&id, &item, || true), Err(error));
        assert_eq!(service.capabilities.items, Access::Untested);
    }
}

#[test]
fn standalone_item_requires_matching_ids_and_complete_unprotected_text() {
    let read = |data: &Value| {
        wire::inbox_message(
            data,
            &"Ab".parse().unwrap(),
            &"three".parse().unwrap(),
            &"In".parse().unwrap(),
        )
    };
    for key in ["ItemId", "ConversationId", "ParentFolderId"] {
        let mut data = inbox_body();
        data["Body"]["ResponseMessages"]["Items"][0]["Items"][0][key]["Id"] = json!("other");
        assert_eq!(read(&data), Err(Error::Identity));
    }
    for (key, value) in [
        ("IsRightsManaged", json!(true)),
        ("IsEncrypted", json!(true)),
        ("RightsManagementLicenseData", json!({})),
        ("__type", json!("MeetingRequest:#Exchange")),
        (
            "NormalizedBody",
            json!({"BodyType":"Text","Value":"partial","IsTruncated":true}),
        ),
        ("NormalizedBody", json!({"BodyType":"HTML","Value":"<img>"})),
        ("ParentFolderId", Value::Null),
    ] {
        let mut data = inbox_body();
        data["Body"]["ResponseMessages"]["Items"][0]["Items"][0][key] = value;
        assert_eq!(read(&data), Ok(None));
    }
}

#[test]
fn preview_thread_is_independent_of_list_and_body_authorization() {
    let mut service = guarded(vec![
        ("GetConversationItems", Ok(thread())),
        ("GetItem", Err(Error::Http(401))),
        ("recheck", Ok(bundled())),
        ("FindConversation", Err(Error::Http(401))),
        ("recheck", Ok(bundled())),
        ("GetConversationItems", Ok(thread())),
        ("recheck", Ok(bundled())),
    ]);
    let mut previous = Thread::default();
    let id = "Ab".parse().unwrap();
    previous.apply(service.thread(&id, &previous, || true).unwrap());
    assert_eq!(service.capabilities.threads, Access::Verified);
    assert_eq!(service.capabilities.items, Access::Unavailable);
    assert_eq!(service.capabilities.lists, Access::Untested);
    assert_eq!(previous.failed(), ["three".parse().unwrap()]);
    assert!(matches!(
        previous.items()[0].reading_text(),
        ReadingText::Unique(_)
    ));
    for _ in 0..2 {
        assert!(matches!(
            service.page(&"In".parse().unwrap(), &Position::Offset(0)),
            Err(Error::ReadUnavailable)
        ));
        assert!(matches!(
            service.retry_item(&id, &previous, &previous.failed()[0]),
            Err(Error::ReadUnavailable)
        ));
    }
    previous.apply(service.thread(&id, &previous, || true).unwrap());
    assert_eq!(service.capabilities.lists, Access::Unavailable);
    assert_eq!(service.transport.0.len(), 0);
}

#[test]
fn independent_inbox_starts_at_zero_and_can_navigate_after_a_thread_refusal() {
    let mut sent = page();
    sent["Body"]["FolderId"]["Id"] = json!("S");
    let mut hierarchy = bundled();
    hierarchy["findFolders"]["Body"]["ResponseMessages"]["Items"][0]["RootFolder"]["Folders"][2]
        ["ParentFolderId"] = json!({"Id":"root"});
    let mut service = guarded(vec![
        ("GetConversationItems", Err(Error::Http(401))),
        ("recheck", Ok(bundled())),
        ("FindConversation", Ok(page())),
        ("recheck", Ok(bundled())),
        ("FindConversation", Ok(sent)),
        ("recheck", Ok(bundled())),
        ("recheck", Ok(hierarchy)),
        ("FindFolder", Err(Error::Http(401))),
        ("recheck", Ok(bundled())),
        ("FindConversation", Err(Error::Http(401))),
    ]);
    let inbox = "In".parse().unwrap();
    let other = "S".parse().unwrap();
    for (folder, position) in [
        (&inbox, Position::Offset(2)),
        (&inbox, Position::InstanceKey("startup".into())),
        (&other, Position::Offset(0)),
    ] {
        assert!(matches!(
            service.page(folder, &position),
            Err(Error::Protocol)
        ));
    }
    for _ in 0..2 {
        assert!(matches!(
            service.thread(&"Ab".parse().unwrap(), &Thread::default(), || true),
            Err(Error::ReadUnavailable)
        ));
    }
    assert_eq!(
        service.page(&inbox, &Position::Offset(0)).unwrap().next,
        Some(Position::Offset(2))
    );
    assert_eq!(
        service
            .page(&other, &Position::Offset(0))
            .unwrap()
            .rows
            .len(),
        2
    );
    assert_eq!(service.folders().unwrap()[0].unread, Some(3));
    assert_eq!(
        service.capabilities,
        Capabilities {
            lists: Access::Verified,
            threads: Access::Unavailable,
            items: Access::Untested,
            counts: Access::Unavailable
        }
    );
    assert!(matches!(
        service.page(&other, &Position::Offset(2)),
        Err(Error::Expired)
    ));
    assert_eq!(service.transport.0.len(), 0);
}

#[test]
fn preview_read_never_masks_denial_expiry_or_a_failed_identity_check() {
    let mut changed = bundled();
    changed["owaUserConfig"]["SessionSettings"]["MailboxGuid"] =
        json!("dddddddd-dddd-dddd-dddd-dddddddddddd");
    for (error, check, expected) in [
        (Error::Http(401), Some(Ok(changed)), Error::Identity),
        (
            Error::Http(401),
            Some(Err(Error::Offline)),
            Error::RecheckFailed,
        ),
        (Error::Http(401), Some(Err(Error::Expired)), Error::Expired),
        (Error::AccessDenied, None, Error::AccessDenied),
        (Error::Expired, None, Error::Expired),
    ] {
        let mut replies = vec![("GetConversationItems", Err(error))];
        if let Some(check) = check {
            replies.push(("recheck", check));
        }
        let mut service = guarded(replies);
        assert_eq!(
            service
                .thread(&"Ab".parse().unwrap(), &Thread::default(), || true)
                .err(),
            Some(expected)
        );
        assert_eq!(service.transport.0.len(), 0);
    }
}

#[test]
fn guarded_thread_and_normalized_body_survive_a_denied_list_check() {
    let mut body = items();
    body["Body"]["ResponseMessages"]["Items"][0]["Items"][0]["NormalizedBody"] =
        json!({"BodyType":"Text","Value":"Full text"});
    let mut service = guarded(vec![
        ("FindConversation", Err(Error::Http(401))),
        ("recheck", Ok(bundled())),
        ("GetConversationItems", Ok(thread())),
        ("GetItem", Ok(body)),
        ("recheck", Ok(bundled())),
        ("GetConversationItems", Err(Error::Http(401))),
    ]);
    assert!(matches!(
        service.page(&"In".parse().unwrap(), &Position::Offset(0)),
        Err(Error::ReadUnavailable)
    ));
    let id = "Ab".parse().unwrap();
    let mut previous = Thread::default();
    previous.apply(service.thread(&id, &previous, || true).unwrap());
    assert_eq!(
        previous.items()[1].reading_text(),
        ReadingText::Normalized("Full text")
    );
    assert_eq!(service.capabilities.items, Access::Verified);
    assert!(matches!(
        service.thread(&id, &previous, || true),
        Err(Error::Expired)
    ));
}

#[test]
fn a_truncated_body_is_only_a_preview_until_repaired() {
    let mut data = thread();
    let first = &mut data["Body"]["ResponseMessages"]["Items"][0]["Conversation"]["ConversationNodes"]
        [0]["Items"][0];
    first["UniqueBody"] = json!({"BodyType":"Text","Value":"Short","IsTruncated":true});
    let id = "Ab".parse().unwrap();
    let mut previous = Thread::default();
    previous.apply(wire::thread(&data, &id, &[]).unwrap());
    assert_eq!(
        previous.items()[0].reading_text(),
        ReadingText::Preview("Short")
    );
    assert!(previous.cached_bodies().is_empty());
    let mut body = items();
    let item = &mut body["Body"]["ResponseMessages"]["Items"][0]["Items"][0];
    item["ItemId"]["Id"] = json!("one");
    item["NormalizedBody"] = json!({"BodyType":"Text","Value":"Complete"});
    let mut service = guarded(vec![
        ("GetConversationItems", Ok(data)),
        ("GetItem", Ok(body)),
        ("recheck", Ok(bundled())),
    ]);
    previous.apply(service.thread(&id, &previous, || true).unwrap());
    assert_eq!(
        previous.items()[0].reading_text(),
        ReadingText::Normalized("Complete")
    );
    assert!(previous.truncated);
    assert!(previous.sync_state.is_none());
}

#[test]
fn body_access_is_not_published_when_identity_verification_fails() {
    let mut body = items();
    body["Body"]["ResponseMessages"]["Items"][0]["Items"][0]["NormalizedBody"] =
        json!({"BodyType":"Text","Value":"Unpublished"});
    let mut service = guarded(vec![
        ("GetConversationItems", Ok(thread())),
        ("GetItem", Ok(body)),
        ("recheck", Err(Error::Expired)),
    ]);
    assert!(matches!(
        service.thread(&"Ab".parse().unwrap(), &Thread::default(), || true),
        Err(Error::Expired)
    ));
    assert_eq!(service.capabilities, Capabilities::default());
}

#[test]
fn deep_count_refresh_ignores_missing_counts_and_preserves_named_hierarchy() {
    let mut hierarchy = bundled();
    hierarchy["findFolders"]["Body"]["ResponseMessages"]["Items"][0]["RootFolder"]["Folders"][2]
        ["ParentFolderId"] = json!({"Id":"root"});
    let counts = single(json!({"RootFolder":{"Folders":[
        {"FolderId":{"Id":"In"}}, {"FolderId":{"Id":"S"},"UnreadCount":0},
        {"FolderId":{"Id":"Other"},"UnreadCount":null}
    ]}}));
    let mut service = guarded(vec![
        ("recheck", Ok(hierarchy)),
        ("FindFolder", Ok(counts)),
        ("recheck", Ok(bundled())),
    ]);
    let folders = service.folders().unwrap();
    assert_eq!(folders[0].unread, Some(3));
    assert_eq!(
        folders
            .iter()
            .find(|f| f.id.as_str() == "S")
            .unwrap()
            .unread,
        Some(0)
    );
    assert_eq!(service.capabilities.counts, Access::Verified);
}

mod read_state {
    use super::*;

    fn change(scope: ReadScope, read: bool) -> SetRead {
        SetRead { scope, read }
    }

    fn message() -> ReadScope {
        ReadScope::Message("Ab".parse().unwrap(), "three".parse().unwrap())
    }

    #[test]
    fn requests_are_scoped_and_always_suppress_receipts() {
        for read in [false, true] {
            let folder = "In".parse().unwrap();
            let single = change(message(), read).request(&folder);
            let body = &single["body"]["Body"];
            assert_eq!(single["action"], "UpdateItem");
            assert_eq!(body["SuppressReadReceipts"], true);
            assert_eq!(body["MessageDisposition"], "SaveOnly");
            let item = &body["ItemChanges"][0];
            assert_eq!(item["ItemId"]["Id"], "three");
            assert_eq!(item["Updates"][0]["Path"]["FieldURI"], "IsRead");
            assert_eq!(item["Updates"][0]["Item"]["IsRead"], read);
            let thread = change(ReadScope::Conversations(vec!["Ab".parse().unwrap()]), read)
                .request(&folder);
            assert_eq!(thread["action"], "ApplyConversationAction");
            let action = &thread["body"]["Body"]["ConversationActions"][0];
            assert_eq!(action["Action"], "SetReadState");
            assert_eq!(action["ConversationId"]["Id"], "Ab");
            assert_eq!(action["ContextFolderId"]["BaseFolderId"]["Id"], "In");
            assert_eq!(action["SuppressReadReceipts"], true);
            assert_eq!(action["IsRead"], read);
        }
    }

    struct WriteTest {
        startup: Value,
        item: Value,
        writes: usize,
        response: Result<Value>,
    }

    impl Transport for WriteTest {
        fn recheck(&mut self) -> Result<Startup> {
            wire::startup(&self.startup)
        }
        fn read(&mut self, read: Read<'_>) -> Result<Value> {
            let Read::Items([id]) = read else {
                panic!("unexpected read")
            };
            assert_eq!(id.as_str(), "three");
            Ok(self.item.clone())
        }
        fn write_read_state(&mut self, _: &SetRead, folder: &FolderId) -> Result<Value> {
            assert_eq!(folder.as_str(), "In");
            self.writes += 1;
            self.response.clone()
        }
    }

    fn setup() -> (Service<WriteTest>, Mailbox) {
        let (identity, mut inbox) = wire::startup(&bundled()).unwrap().into_inbox().unwrap();
        let item = single(json!({"Items":[{
            "__type":"Message:#Exchange","ItemId":{"Id":"three"},"ParentFolderId":{"Id":"In"},
            "ConversationId":{"Id":"Ab"},"IsRead":false,"IsDraft":false,
            "From":{"Mailbox":{"EmailAddress":"lee@example.invalid"}},
            "ToRecipients":[{"Name":"Alex","EmailAddress":"alex@example.invalid"}],
            "Attachments":[{"Name":"hello.txt","Size":10,"IsInline":false}],
            "NormalizedBody":{"BodyType":"Text","Value":"Synthetic"}
        }]}));
        let mut messages = Messages::default();
        let id = "Ab".parse().unwrap();
        wire::batch(&item, &id, &["three".parse().unwrap()], &mut messages).unwrap();
        inbox.mail.thread_mut(id).apply(messages);
        let response = single(json!({"__type":"UpdateItemResponseMessage:#Exchange",
            "Items":[{"ItemId":{"Id":"three"}}]}));
        (
            Service {
                identity,
                guarded_inbox: Some("In".parse().unwrap()),
                capabilities: Capabilities {
                    lists: Access::Verified,
                    ..Default::default()
                },
                transport: WriteTest {
                    startup: bundled(),
                    item,
                    writes: 0,
                    response: Ok(response),
                },
            },
            inbox.mail,
        )
    }

    #[test]
    fn validate_authoritative_item_and_do_not_change_local_counts_on_ack() {
        let (mut service, mail) = setup();
        let change = change(message(), true);
        let details = &mail.thread(&change.conversations()[0]).unwrap().items()[0].details;
        assert_eq!(
            details.to.as_ref().unwrap()[0].to_string(),
            "Alex <alex@example.invalid>"
        );
        assert_eq!(details.attachments.as_ref().unwrap()[0].size, Some(10));
        service.set_read(&mail, &change).unwrap();
        assert_eq!(service.transport.writes, 1);
        assert!(!change.confirmed(&mail));
        assert_eq!(mail.active_folder().unwrap().unread, Some(3));
    }

    #[test]
    fn stale_moved_draft_protected_or_other_account_cannot_write() {
        for (k, v) in [
            ("IsRead", json!(true)),
            ("IsDraft", json!(true)),
            ("IsRightsManaged", json!(true)),
            ("ParentFolderId", json!({"Id":"S"})),
            ("ConversationId", json!({"Id":"ab"})),
            ("ItemId", json!({"Id":"Three"})),
        ] {
            let (mut service, mail) = setup();
            service.transport.item["Body"]["ResponseMessages"]["Items"][0]["Items"][0][k] = v;
            assert_eq!(
                service.set_read(&mail, &change(message(), true)),
                Err(Error::Checkpoint)
            );
            assert_eq!(service.transport.writes, 0);
        }
        let (mut service, mail) = setup();
        service.transport.startup["owaUserConfig"]["SessionSettings"]["MailboxGuid"] =
            json!("dddddddd-dddd-dddd-dddd-dddddddddddd");
        assert_eq!(
            service.set_read(
                &mail,
                &change(ReadScope::Conversations(vec!["Ab".parse().unwrap()]), true)
            ),
            Err(Error::Identity)
        );
        assert_eq!(service.transport.writes, 0);
    }

    #[test]
    fn bulk_read_requires_distinct_loaded_conversations_and_per_row_success() {
        let (mut service, mail) = setup();
        let batch = |ids: Vec<&str>| {
            change(
                ReadScope::Conversations(ids.into_iter().map(|id| id.parse().unwrap()).collect()),
                true,
            )
        };
        for invalid in [
            vec![],
            vec!["Ab", "Ab"],
            vec!["Ab", "other"],
            vec!["Ab"; SetRead::LIMIT + 1],
        ] {
            assert_eq!(
                service.set_read(&mail, &batch(invalid)),
                Err(Error::Checkpoint)
            );
        }
        assert_eq!(service.transport.writes, 0);
        let change = batch(vec!["Ab", "ab"]);
        let request = change.request(&"In".parse().unwrap());
        let actions = request["body"]["Body"]["ConversationActions"]
            .as_array()
            .unwrap();
        assert_eq!(actions.len(), 2);
        for (action, id) in actions.iter().zip(["Ab", "ab"]) {
            assert_eq!(action["ConversationId"]["Id"], id);
            assert_eq!(action["SuppressReadReceipts"], true);
            assert_eq!(action["ContextFolderId"]["BaseFolderId"]["Id"], "In");
        }
        assert!(!change.confirmed(&mail));
        let ok = json!({"__type":"ApplyConversationActionResponseMessage:#Exchange",
            "ResponseClass":"Success","ResponseCode":"NoError"});
        let results = |items: Vec<Value>| json!({"Body":{"ResponseMessages":{"Items":items}}});
        for (items, expected) in [
            (vec![ok.clone(), ok.clone()], Ok(())),
            (vec![ok.clone()], Err(Error::WriteUnconfirmed)),
            (
                vec![ok.clone(), json!({"ResponseCode":"ErrorServerBusy"})],
                Err(Error::WriteUnconfirmed),
            ),
            (
                vec![ok, json!({"ResponseCode":"ErrorAccessDenied"})],
                Err(Error::AccessDenied),
            ),
        ] {
            service.transport.response = Ok(results(items));
            service.transport.writes = 0;
            assert_eq!(service.set_read(&mail, &change), expected);
            assert_eq!(service.transport.writes, 1);
        }
    }

    #[test]
    fn ambiguous_writes_are_never_replayed_and_acknowledgements_are_correlated() {
        let (mut service, mail) = setup();
        service.transport.response = Err(Error::Offline);
        assert_eq!(
            service.set_read(&mail, &change(message(), true)),
            Err(Error::WriteUnconfirmed)
        );
        assert_eq!(service.transport.writes, 1);
        let (mut service, mail) = setup();
        service.transport.response.as_mut().unwrap()["Body"]["ResponseMessages"]["Items"][0]["Items"]
            [0]["ItemId"]["Id"] = json!("Three");
        assert_eq!(
            service.set_read(&mail, &change(message(), true)),
            Err(Error::Identity)
        );
        assert_eq!(service.transport.writes, 1);
    }
}

#[test]
fn moves_are_confined_to_a_current_named_destination_and_source() {
    struct MoveTest {
        hierarchy: Value,
        writes: usize,
    }

    impl Transport for MoveTest {
        fn read(&mut self, _: Read<'_>) -> Result<Value> {
            panic!("unexpected read")
        }
        fn startup(&mut self) -> Result<Startup> {
            wire::startup(&self.hierarchy)
        }
        fn recheck(&mut self) -> Result<Startup> {
            self.startup()
        }
        fn move_conversation(
            &mut self,
            change: &MoveConversation,
            folder: &FolderId,
        ) -> Result<Value> {
            let request = change.request(folder);
            assert_eq!(request["action"], "ApplyConversationAction");
            let body = &request["body"]["Body"];
            assert_eq!(body["ReturnMovedItemIds"], true);
            let action = &body["ConversationActions"][0];
            assert_eq!(action["Action"], "Move");
            assert_eq!(action["ConversationId"]["Id"], "Ab");
            assert_eq!(action["ContextFolderId"]["BaseFolderId"]["Id"], "In");
            assert_eq!(action["DestinationFolderId"]["BaseFolderId"]["Id"], "S");
            self.writes += 1;
            Ok(single(
                json!({"__type":"ApplyConversationActionResponseMessage:#Exchange"}),
            ))
        }
    }

    for (name, role) in [
        ("archive", FolderRole::Archive),
        ("deleteditems", FolderRole::Deleted),
        ("", FolderRole::Custom),
    ] {
        let mut hierarchy = bundled();
        hierarchy["findFolders"]["Body"]["ResponseMessages"]["Items"][0]["RootFolder"]["Folders"]
            [1]["DistinguishedFolderId"] = json!(name);
        let (mut service, inbox) = Service::connect(MoveTest {
            hierarchy,
            writes: 0,
        })
        .unwrap();
        let mut change = MoveConversation {
            conversation: "Ab".parse().unwrap(),
            destination: "S".parse().unwrap(),
            role,
        };
        assert_eq!(inbox.roles[&change.destination], role);
        assert_eq!(
            service.move_conversation(&inbox.mail, &change),
            Err(Error::Checkpoint)
        );
        service.capabilities.lists = Access::Verified;
        service.move_conversation(&inbox.mail, &change).unwrap();
        service.transport.hierarchy["findFolders"]["Body"]["ResponseMessages"]["Items"][0]["RootFolder"]
            ["Folders"][1]["DisplayName"] = json!("Renamed");
        assert_eq!(
            service.move_conversation(&inbox.mail, &change),
            Err(Error::Checkpoint)
        );
        change.destination = "In".parse().unwrap();
        change.role = FolderRole::Inbox;
        assert_eq!(
            service.move_conversation(&inbox.mail, &change),
            Err(Error::Checkpoint)
        );
        assert_eq!(service.transport.writes, 1);
    }
}
