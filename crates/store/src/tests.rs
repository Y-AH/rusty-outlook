use super::*;
use outlook_core::PageOutcome;

fn fixture(account: &str, mailbox: &str, label: &str) -> Mailbox {
    let mut mail = Mailbox::new(
        parse(account.into()).unwrap(),
        parse(mailbox.into()).unwrap(),
    );
    mail.synced_at = Some(UNIX_EPOCH);
    let folder = parse("In".into()).unwrap();
    mail.merge_folder(FolderUpdate {
        id: folder,
        name: Some(label.into()),
        parent: Change::Set(parse("Root".into()).unwrap()),
        unread: Some(2),
    });
    mail.select_folder(&"In".parse().unwrap());
    let row = Conversation {
        id: "Ab".parse().unwrap(),
        sender: "Test".into(),
        received_at: UNIX_EPOCH,
        subject: label.into(),
        preview: "Preview".into(),
        has_attachments: true,
        unread: UnreadCounts {
            in_folder: 0,
            global: 2,
        },
        flag: outlook_core::FlagStatus::NotFlagged,
        categories: Vec::new(),
    };
    mail.replace_page(vec![row], Some(Position::Offset(1)));
    let t = mail.thread_mut("Ab".parse().unwrap());
    t.merge_node(outlook_core::ConversationNode {
        message: "<A>".parse().unwrap(),
        parent: Some("<B>".parse().unwrap()),
        root: Some(false),
        items: vec!["item".parse().unwrap()],
    });
    t.sync_state = Some("opaque".into());
    t.merge([
        Ok(ItemUpdate {
            details: Default::default(),
            id: "item".parse().unwrap(),
            folder: Some("Sent".parse().unwrap()),
            sender: Some("Sender".into()),
            received_at: Some(UNIX_EPOCH),
            preview: None,
            unique_body: Change::Set(Body::Html("<img>".into())),
            normalized_body: Change::Set(Body::Text(label.into())),
        }),
        Err("Item".parse().unwrap()),
    ]);
    mail
}

#[test]
fn migration_from_v1_keeps_data_and_refuses_newer_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(V1).unwrap();
    db.execute_batch(
        "INSERT INTO snapshots VALUES(1,'demo','primary','all/delivery-desc','In',NULL);
    INSERT INTO folders VALUES(1,'In','Inbox',NULL,2,'[null,null,0,[]]');
    INSERT INTO threads VALUES(1,'Ab',0,0);",
    )
    .unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    let mail = db.load("demo", "primary", View::All).unwrap().unwrap();
    assert_eq!(mail.active_folder().unwrap().unread, Some(2));
    assert_eq!(
        mail.thread(&"Ab".parse().unwrap()).unwrap().sync_state,
        None
    );
    db.0.execute_batch("PRAGMA user_version=5").unwrap();
    drop(db);
    assert!(Store::open(&path).is_err());
}

#[test]
fn restart_keeps_overlap_history_representations_failures_and_omitted_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo");
    let mut mail = fixture("demo", "primary", "old");
    for key in ["first", "next"] {
        let req = mail.next_page().unwrap();
        let row = mail.active_folder().unwrap().rows()[0].clone();
        mail.merge_page(&req, [row], Some(Position::InstanceKey(key.into())));
    }
    for _ in 0..2 {
        Store::open(&path).unwrap().save(&mail, View::All).unwrap();
        mail = Store::open(&path)
            .unwrap()
            .load("demo", "primary", View::All)
            .unwrap()
            .unwrap();
        mail.merge_folder(FolderUpdate {
            id: "In".parse().unwrap(),
            name: None,
            parent: Change::Omitted,
            unread: Some(1),
        });
        mail.thread_mut("Ab".parse().unwrap())
            .merge([Ok(ItemUpdate {
                details: Default::default(),
                id: "item".parse().unwrap(),
                folder: None,
                sender: None,
                received_at: None,
                preview: Some("new".into()),
                unique_body: Change::Omitted,
                normalized_body: Change::Omitted,
            })]);
    }
    let f = mail.active_folder().unwrap();
    assert_eq!(f.name.as_deref(), Some("old"));
    assert_eq!(f.parent.as_ref().unwrap().as_str(), "Root");
    assert_eq!(f.rows().len(), 1);
    assert!(!f.rows()[0].unread.is_unread_in_folder());
    let t = mail.thread(&"Ab".parse().unwrap()).unwrap();
    assert_eq!(t.sync_state.as_deref(), Some("opaque"));
    assert_eq!(t.nodes()[0].parent.as_ref().unwrap().as_str(), "<B>");
    assert_eq!(t.nodes()[0].items[0], t.items()[0].id);
    assert_eq!(t.failed()[0].as_str(), "Item");
    assert_eq!(t.items()[0].received_at, Some(UNIX_EPOCH));
    assert_eq!(t.items()[0].folder.as_ref().unwrap().as_str(), "Sent");
    assert!(matches!(t.items()[0].unique_body(), Some(Body::Html(_))));
    assert_eq!(
        t.items()[0].reading_text(),
        outlook_core::ReadingText::Normalized("old")
    );
    let req = mail.next_page().unwrap();
    assert_eq!(
        mail.merge_page(&req, [], Some(Position::InstanceKey("first".into()))),
        PageOutcome::Stalled
    );
}

#[test]
fn interrupted_commit_rolls_back_rows_and_checkpoint_then_corrupt_cursor_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo");
    let mut db = Store::open(&path).unwrap();
    db.save(&fixture("demo", "primary", "old"), View::All)
        .unwrap();
    db.0.execute_batch("CREATE TEMP TRIGGER stop BEFORE INSERT ON bodies BEGIN SELECT RAISE(ABORT,'interrupt'); END;").unwrap();
    let mut changed = fixture("demo", "primary", "new");
    changed.replace_page(vec![], None);
    assert!(db.save(&changed, View::All).is_err());
    drop(db);
    let mut db = Store::open(&path).unwrap();
    let mail = db.load("demo", "primary", View::All).unwrap().unwrap();
    assert_eq!(mail.next_page().unwrap().position(), &Position::Offset(1));
    assert_eq!(mail.active_folder().unwrap().rows()[0].subject, "old");
    for bad in [
        "malformed",
        "[0,null,null,[]]",
        "[1,null,1,[]]",
        "[null,\"k\",1,[\"k\"]]",
    ] {
        db.0.execute("UPDATE folders SET checkpoint=?", [bad])
            .unwrap();
        let mail = db.load("demo", "primary", View::All).unwrap().unwrap();
        assert_eq!(mail.next_page().unwrap().position(), &Position::Offset(0));
        assert!(mail.synced_at.is_none());
        assert_eq!(mail.active_folder().unwrap().rows().len(), 1);
    }
}

#[test]
fn account_mailbox_and_view_are_independent_even_after_forget() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(&dir.path().join("demo")).unwrap();
    let cases = [
        ("demo", "primary", View::All, "A"),
        ("demo", "primary", View::Unread, "B"),
        ("demo-2", "primary", View::All, "C"),
        ("demo", "secondary", View::All, "D"),
    ];
    for (a, m, v, label) in cases {
        db.save(&fixture(a, m, label), v).unwrap();
    }
    assert!(
        db.save(&fixture("unverified", "primary", "X"), View::All)
            .is_err()
    );
    for (a, m, v, label) in cases {
        assert_eq!(
            db.load(a, m, v)
                .unwrap()
                .unwrap()
                .active_folder()
                .unwrap()
                .rows()[0]
                .subject,
            label
        );
    }
    db.forget("demo", "primary").unwrap();
    for (a, m, v, label) in cases {
        assert_eq!(
            db.load(a, m, v).unwrap().is_some(),
            matches!(label, "C" | "D")
        );
    }
    assert_eq!(
        db.0.query_row("SELECT count(*) FROM bodies", [], |r| r.get::<_, usize>(0))
            .unwrap(),
        4
    );
}

#[test]
fn migration_from_v2_preserves_thread_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(V1).unwrap();
    db.execute_batch(V2).unwrap();
    db.execute_batch(
        "INSERT INTO snapshots VALUES(1,'demo','primary','all/delivery-desc','In',NULL);
        INSERT INTO folders VALUES(1,'In','Inbox',NULL,2,'[null,null,0,[]]');
        INSERT INTO threads VALUES(1,'Ab',0,0,'state');",
    )
    .unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    let mail = db.load("demo", "primary", View::All).unwrap().unwrap();
    let thread = mail.thread(&"Ab".parse().unwrap()).unwrap();
    assert!(thread.nodes().is_empty());
    assert_eq!(thread.sync_state.as_deref(), Some("state"));
}

#[test]
fn v3_items_keep_text_without_inventing_a_timestamp() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo");
    let db = Connection::open(&path).unwrap();
    for sql in [V1, V2, V3] {
        db.execute_batch(sql).unwrap();
    }
    db.execute_batch(
        "INSERT INTO snapshots VALUES(1,'demo','primary','all/delivery-desc','In',NULL);
    INSERT INTO folders VALUES(1,'In','Inbox',NULL,2,'[null,null,0,[]]');
    INSERT INTO threads VALUES(1,'Ab',0,0,'state');
    INSERT INTO items VALUES(1,'Ab','a','In','Lee',NULL);
    INSERT INTO bodies VALUES(1,'Ab','a','normalized','text','Old body');",
    )
    .unwrap();
    drop(db);
    let mut store = Store::open(&path).unwrap();
    let mail = store.load("demo", "primary", View::All).unwrap().unwrap();
    let item = &mail.thread(&"Ab".parse().unwrap()).unwrap().items()[0];
    assert_eq!(item.received_at, None);
    assert_eq!(
        item.reading_text(),
        outlook_core::ReadingText::Normalized("Old body")
    );
    store.save(&mail, View::All).unwrap();
}
