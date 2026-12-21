use std::time::SystemTime;

use outlook_core::{
    Change, Conversation, FolderUpdate, Mailbox, PageOutcome, Position, UnreadCounts,
};

fn folder(id: &str) -> FolderUpdate {
    FolderUpdate {
        id: id.parse().unwrap(),
        name: Some(id.into()),
        parent: Change::Omitted,
        unread: None,
    }
}

fn mailbox(account: &str, id: &str) -> Mailbox {
    let mut mail = Mailbox::new(account.parse().unwrap(), id.parse().unwrap());
    mail.merge_folder(folder("Inbox"));
    mail.merge_folder(folder("Sent"));
    assert!(mail.select_folder(&"Inbox".parse().unwrap()));
    mail
}

fn row(id: &str, unread: u32) -> Conversation {
    Conversation {
        id: id.parse().unwrap(),
        subject: id.to_owned(),
        sender: "Ari".into(),
        preview: "Preview".into(),
        received_at: SystemTime::UNIX_EPOCH,
        unread: UnreadCounts {
            in_folder: unread,
            global: 2,
        },
        has_attachments: false,
        flag: outlook_core::FlagStatus::NotFlagged,
        categories: Vec::new(),
    }
}

#[test]
fn count_only_updates_keep_hierarchy_and_do_not_invent_names() {
    let mut mail = mailbox("one", "primary");
    let parent = "Inbox".parse().unwrap();
    mail.merge_folder(FolderUpdate {
        parent: Change::Set(parent),
        ..folder("Projects")
    });
    for id in ["Projects", "unknown"] {
        mail.merge_folder(FolderUpdate {
            name: None,
            unread: Some(3),
            ..folder(id)
        });
    }
    let projects = mail.folder(&"Projects".parse().unwrap()).unwrap();
    assert_eq!(projects.name.as_deref(), Some("Projects"));
    assert_eq!(projects.parent.as_ref().unwrap().as_str(), "Inbox");
    assert_eq!(projects.unread, Some(3));
    assert_eq!(mail.folder(&"unknown".parse().unwrap()).unwrap().name, None);
}

#[test]
fn inclusive_boundary_updates_in_place_and_replayed_responses_are_inert() {
    let mut mail = mailbox("one", "primary");
    let first = mail.next_page().unwrap();
    let key = Position::InstanceKey("b-key".into());
    assert_eq!(
        mail.merge_page(&first, [row("A", 1), row("B", 0)], Some(key.clone())),
        PageOutcome::Applied
    );
    let second = mail.next_page().unwrap();
    assert_eq!(second.position(), &key);
    assert_eq!(
        mail.merge_page(&second, [row("B", 2), row("C", 1)], None),
        PageOutcome::Applied
    );
    for request in [first, second] {
        assert_eq!(
            mail.merge_page(&request, [row("B", 0)], None),
            PageOutcome::Stale
        );
    }
    let rows = mail.active_folder().unwrap().rows();
    assert_eq!(
        rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["A", "B", "C"]
    );
    assert_eq!(rows[1].unread.in_folder, 2);
    assert!(mail.next_page().is_none());
}

#[test]
fn repeated_keys_cycles_and_backwards_offsets_stop_paging() {
    let key = |s: &str| Position::InstanceKey(s.into());
    for positions in [
        vec![key("one"), key("one")],
        vec![key("one"), key("two"), key("one")],
        vec![Position::Offset(10), Position::Offset(5)],
        vec![Position::Offset(10), key("one"), Position::Offset(5)],
        vec![Position::Offset(0)],
    ] {
        let mut mail = mailbox("one", "primary");
        let len = positions.len();
        for (i, next) in positions.into_iter().enumerate() {
            let request = mail.next_page().unwrap();
            let outcome = mail.merge_page(&request, [row("A", 0)], Some(next));
            assert_eq!(
                outcome,
                if i + 1 == len {
                    PageOutcome::Stalled
                } else {
                    PageOutcome::Applied
                }
            );
        }
        assert!(mail.next_page().is_none());
        assert_eq!(mail.active_folder().unwrap().rows().len(), 1);
    }
}

#[test]
fn old_requests_cannot_change_another_view_even_after_switching_back() {
    let mut mail = mailbox("one", "primary");
    let old = mail.next_page().unwrap();
    assert!(mail.select_folder(&"Sent".parse().unwrap()));
    let sent = mail.next_page().unwrap();
    mail.merge_page(&sent, [row("B", 0)], None);
    assert_eq!(
        mail.merge_page(&old, [row("A", 1)], None),
        PageOutcome::Stale
    );
    let folder = mail.active_folder().unwrap();
    assert_eq!(folder.id.as_str(), "Sent");
    assert_eq!(folder.rows(), [row("B", 0)]);

    assert!(mail.select_folder(&"Inbox".parse().unwrap()));
    assert_eq!(
        mail.merge_page(&old, [row("A", 1)], None),
        PageOutcome::Stale
    );
    assert!(mail.active_folder().unwrap().rows().is_empty());
}

#[test]
fn page_requests_are_bound_to_the_account_and_mailbox() {
    let request = mailbox("one", "primary").next_page().unwrap();
    for mut other in [mailbox("two", "primary"), mailbox("one", "other")] {
        assert_eq!(
            other.merge_page(&request, [row("A", 1)], None),
            PageOutcome::Stale
        );
        assert!(other.active_folder().unwrap().rows().is_empty());
    }
}

#[test]
fn tree_orders_descendants_and_breaks_cycles() {
    let mut mail = mailbox("demo", "primary");
    for (name, parent) in [
        ("leaf", "branch"),
        ("branch", "Inbox"),
        ("orphan", "missing"),
        ("one", "two"),
        ("two", "one"),
    ] {
        mail.merge_folder(FolderUpdate {
            parent: Change::Set(parent.parse().unwrap()),
            ..folder(name)
        });
    }
    assert_eq!(
        mail.folder_tree(),
        [(0, 0), (3, 1), (2, 2), (1, 0), (4, 0), (5, 0), (6, 1)]
    );
}

#[test]
fn snapshots_share_loaded_rows_until_that_folder_changes() {
    let mut mail = mailbox("demo", "primary");
    mail.replace_page(
        (0..5000).map(|n| row(&n.to_string(), 0)).collect(),
        Some(Position::Offset(5000)),
    );
    let mut candidate = mail.clone();
    candidate.merge_folder(FolderUpdate {
        unread: Some(1),
        ..folder("Inbox")
    });
    let original = mail.active_folder().unwrap();
    assert!(std::ptr::eq(
        original.rows(),
        candidate.active_folder().unwrap().rows()
    ));
    let request = candidate.next_page().unwrap();
    candidate.merge_page(&request, [row("4999", 1), row("5000", 0)], None);
    let changed = candidate.active_folder().unwrap();
    assert_eq!(changed.rows().len(), 5001);
    assert_eq!(changed.index_of(&"5000".parse().unwrap()), Some(5000));
    assert!(changed.rows()[4999].unread.is_unread_in_folder());
    assert!(!original.rows()[4999].unread.is_unread_in_folder());
    assert_eq!(original.rows().len(), 5000);
    assert!(mail.next_page().is_some());
    assert!(candidate.next_page().is_none());
}
