//! Synthetic provider shared by the terminal and desktop demos.
use std::time::{Duration, SystemTime};

use outlook_core::{
    Body, Change, Conversation, FolderUpdate, ItemUpdate, Mailbox, Page, PageOutcome, Position,
    UnreadCounts,
};

const DESIGN: &str = "design";
const LUNCH: &str = "lunch";
const PROOF: &str = "proof";
pub const PROOF_FILE: &[u8] = b"Field guide proofs\nCheck the cover in daylight.\n";

fn row(
    id: &str,
    sender: &str,
    subject: &str,
    time: (u64, u64),
    unread: (u32, u32),
    preview: &str,
) -> Conversation {
    Conversation {
        id: id.parse().unwrap(),
        sender: sender.into(),
        subject: subject.into(),
        received_at: SystemTime::UNIX_EPOCH + Duration::from_secs(time.0 * 3600 + time.1 * 60),
        unread: UnreadCounts {
            in_folder: unread.0,
            global: unread.1,
        },
        preview: preview.into(),
        has_attachments: false,
        flag: outlook_core::FlagStatus::NotFlagged,
        categories: Vec::new(),
    }
}

fn message(id: &str, folder: &str, sender: &str, text: &str) -> ItemUpdate {
    ItemUpdate {
        details: Default::default(),
        received_at: None,
        id: id.parse().unwrap(),
        folder: Some(folder.parse().unwrap()),
        sender: Some(sender.into()),
        preview: None,
        unique_body: Change::Set(Body::Text(text.into())),
        normalized_body: Change::Omitted,
    }
}

fn page(mail: &mut Mailbox, rows: Vec<Conversation>, next: Option<Position>) {
    let request = mail.next_page().unwrap();
    assert_eq!(mail.merge_page(&request, rows, next), PageOutcome::Applied);
}

fn lunch() -> Conversation {
    row(
        LUNCH,
        "Sam Rivera",
        "Lunch plans",
        (10, 15),
        (0, 2),
        "The terrace is open again.\r\n\r\nShall we meet there?",
    )
}

pub fn mailbox(second: bool) -> Mailbox {
    let account = if second { "demo-2" } else { "demo" };
    let mut mail = Mailbox::new(account.parse().unwrap(), "primary".parse().unwrap());
    for (id, name, unread) in [
        ("inbox", "Inbox", 3),
        ("studio", "Studio", 2),
        ("sent", "Sent Items", 0),
        ("archive", "Archive", 0),
        ("deleted", "Deleted Items", 0),
    ] {
        mail.merge_folder(FolderUpdate {
            id: id.parse().unwrap(),
            name: Some(name.into()),
            parent: if id == "studio" {
                Change::Set("inbox".parse().unwrap())
            } else {
                Change::Omitted
            },
            unread: Some(unread),
        });
    }

    if second {
        for folder in ["inbox", "studio", "archive", "sent", "deleted"] {
            let id = folder.parse().unwrap();
            mail.merge_folder(FolderUpdate {
                id,
                name: None,
                parent: Change::Omitted,
                unread: Some(u32::from(folder == "inbox")),
            });
            mail.select_folder(&folder.parse().unwrap());
            let rows = if folder == "inbox" {
                vec![row(
                    "design",
                    "ريم سالم",
                    "موعد اجتماع الفريق",
                    (10, 30),
                    (1, 1),
                    "الاجتماع يوم الأحد في Studio 2. ",
                )]
            } else {
                vec![]
            };
            page(&mut mail, rows, None);
        }
        mail.thread_mut("design".parse().unwrap()).merge([Ok(message("d1","inbox","ريم سالم","مرحباً نورة،\n\nالاجتماع يوم الأحد في Studio 2 الساعة 10:30.\n\nPlease bring the final sketches.\n\nشكراً،\nريم"))]);
    } else {
        load_pages(&mut mail);
        load_threads(&mut mail);
    }
    mail.thread_mut(DESIGN.parse().unwrap()).sync_state = Some("demo-1".into());
    mail.select_folder(&"inbox".parse().unwrap());
    mail
}

pub fn populate_showcase(mail: &mut Mailbox) {
    use outlook_core::{Attachment, Recipient};

    let id = "showcase".parse().unwrap();
    let mut rows = mail.active_folder().unwrap().rows().to_vec();
    let mut summary = row(
        "showcase",
        "نور حمد · Noor Hamad",
        "Facilities briefing · إحاطة الفريق",
        (12, 15),
        (1, 1),
        "Please review the room allocations for next week.",
    );
    summary.has_attachments = true;
    rows.insert(0, summary);
    rows.insert(
        1,
        row(
            "showcase-invite",
            "Noor Hamad",
            "Invitation: Facilities review",
            (13, 0),
            (0, 0),
            "Review the room allocations in Atlas.",
        ),
    );
    mail.replace_page(rows, None);
    mail.merge_folder(FolderUpdate {
        id: "inbox".parse().unwrap(),
        name: None,
        parent: Change::Omitted,
        unread: Some(4),
    });
    for (folder, name) in [
        ("sync-issues", "Sync Issues"),
        ("conversation-history", "Conversation History"),
    ] {
        mail.merge_folder(FolderUpdate {
            id: folder.parse().unwrap(),
            name: Some(name.into()),
            parent: Change::Omitted,
            unread: Some(0),
        });
    }
    let mut briefing = message(
        "briefing",
        "inbox",
        "نور حمد · Noor Hamad",
        "Please review the room allocations.",
    );
    briefing.unique_body = Change::Set(Body::Html(
        r#"<h2>Facilities briefing</h2>
           <p>Please review the room allocations before Friday.</p>
           <table><tr><th>Team</th><th>Room</th><th>Time</th></tr>
           <tr><td>Operations</td><td>Atlas</td><td>10:00</td></tr>
           <tr><td>التصميم</td><td>Studio B</td><td>14:30</td></tr></table>
           <p>يرجى إبلاغ الفريق بأي تغييرات قبل يوم الجمعة.</p>
           <p><a href="https://nam01.safelinks.protection.outlook.com/?url=https%3A%2F%2Ffacilities.example.invalid%2Frooms">Review room allocations</a></p>
           <p><img src="cid:floor-plan" alt="Floor plan"><img src="https://tracking.example.invalid/pixel"></p>
           <div class="signature"><p>Noor Hamad · Facilities</p><p>Internal planning only.</p></div>
           <blockquote>Earlier thread: the first room allocations were provisional.</blockquote>"#.into(),
    ));
    briefing.normalized_body = Change::Set(Body::Text(
        "Facilities briefing. Please review the room allocations before Friday.".into(),
    ));
    briefing.details.to = Some(vec![Recipient {
        name: Some("Facilities team".into()),
        address: None,
    }]);
    briefing.details.attachments = Some(
        [
            ("room-allocations.pdf", "application/pdf", 93_800),
            (
                "seating-plan.xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                24_000,
            ),
        ]
        .into_iter()
        .map(|(name, kind, size)| Attachment {
            id: None,
            name: name.into(),
            content_type: Some(kind.into()),
            size: Some(size),
            inline: false,
        })
        .chain((0..20).map(|index| Attachment {
            id: None,
            name: format!("diagram-{index}.png"),
            content_type: Some("image/png".into()),
            size: Some(12_000),
            inline: true,
        }))
        .collect(),
    );
    let thread = mail.thread_mut(id);
    thread.merge([
        Ok(briefing),
        Ok(message(
            "room-change",
            "sent",
            "Alex",
            "Studio B is available for the design review.",
        )),
        Ok(message(
            "availability",
            "studio",
            "Sam Rivera",
            "Operations can move to Atlas.",
        )),
        Ok(message(
            "notes",
            "archive",
            "Maya",
            "The previous room plan is filed in Archive.",
        )),
        Ok(message(
            "confirmation",
            "sent",
            "Alex",
            "The revised timetable is on the shared calendar.",
        )),
        Ok(message(
            "original",
            "studio",
            "نور حمد",
            "مسودة جدول الأسبوع المقبل.",
        )),
    ]);
    mail.thread_mut("showcase-invite".parse().unwrap())
        .merge([Ok(message(
            "facilities-invitation",
            "inbox",
            "Noor Hamad",
            "Please join the Facilities review in Atlas to go over the room allocations.",
        ))]);
}

#[cfg(test)]
#[test]
fn showcase_has_a_multifolder_rich_thread_without_changing_the_base_demo() {
    let mut mail = mailbox(false);
    let id = "showcase".parse().unwrap();
    assert!(mail.thread(&id).is_none());
    populate_showcase(&mut mail);
    let items = mail.thread(&id).unwrap().items();
    assert_eq!(items.len(), 6);
    assert!(
        items
            .iter()
            .any(|item| item.folder.as_ref().is_some_and(|id| id.as_str() == "sent"))
    );
    let rich = items
        .iter()
        .find(|item| matches!(item.unique_body(), Some(Body::Html(_))))
        .unwrap();
    let files = rich.details.attachments.as_ref().unwrap();
    assert_eq!(files.iter().filter(|file| file.inline).count(), 20);
    assert_eq!(files.iter().filter(|file| !file.inline).count(), 2);
}

#[cfg(feature = "desktop")]
pub struct ShowcaseCalendar {
    folder: outlook_core::calendar::CalendarFolder,
    events: Vec<outlook_core::calendar::CalendarEvent>,
    next_id: usize,
}

#[cfg(feature = "desktop")]
impl ShowcaseCalendar {
    pub fn new(today: jiff::civil::Date) -> Self {
        use outlook_core::calendar::{CalendarEvent, CalendarFolder, EventResponse};
        let tomorrow = today
            .checked_add(jiff::Span::new().days(1))
            .unwrap_or(today);
        let next_week = today
            .checked_add(jiff::Span::new().days(7))
            .unwrap_or(today);
        let following_day = next_week
            .checked_add(jiff::Span::new().days(1))
            .unwrap_or(next_week);
        let folder = CalendarFolder {
            id: "demo-cal".parse().unwrap(),
            name: "Calendar".into(),
        };
        let meeting = CalendarEvent {
            id: "facilities-review".parse().unwrap(),
            folder_id: folder.id.clone(),
            subject: "Facilities review · مراجعة المرافق".into(),
            start: format!("{tomorrow}T10:00:00Z"),
            end: format!("{tomorrow}T10:45:00Z"),
            all_day: false,
            cancelled: false,
            is_meeting: true,
            is_organizer: false,
            response: EventResponse::NoResponseReceived,
            location: Some("Atlas".into()),
            organizer: Some("Noor Hamad".into()),
            preview: "Review the room allocations.".into(),
        };
        let all_day = CalendarEvent {
            id: "office-move".parse().unwrap(),
            folder_id: folder.id.clone(),
            subject: "Office move".into(),
            start: format!("{next_week}T00:00:00Z"),
            end: format!("{following_day}T00:00:00Z"),
            all_day: true,
            cancelled: false,
            is_meeting: false,
            is_organizer: true,
            response: EventResponse::Organizer,
            location: None,
            organizer: None,
            preview: String::new(),
        };
        Self {
            folder,
            events: vec![meeting, all_day],
            next_id: 0,
        }
    }

    pub fn apply(
        &mut self,
        command: &outlook_web::CalendarCommand,
    ) -> Option<outlook_web::CalendarResult> {
        use outlook_core::calendar::{CalendarEvent, EventResponse, Rsvp};
        use outlook_web::{CalendarCommand, CalendarResult};
        match command {
            CalendarCommand::LoadRange { start, end } => {
                let start: jiff::civil::DateTime = start.parse().ok()?;
                let end: jiff::civil::DateTime = end.parse().ok()?;
                let mut events: Vec<_> = self
                    .events
                    .iter()
                    .filter(|event| {
                        let first = event
                            .start
                            .trim_end_matches('Z')
                            .parse::<jiff::civil::DateTime>();
                        let last = event
                            .end
                            .trim_end_matches('Z')
                            .parse::<jiff::civil::DateTime>();
                        first.is_ok_and(|first| first < end) && last.is_ok_and(|last| last > start)
                    })
                    .cloned()
                    .collect();
                events.sort_by(|a, b| a.start.cmp(&b.start));
                Some(CalendarResult::Loaded {
                    folders: vec![self.folder.clone()],
                    events,
                })
            }
            CalendarCommand::Respond { event, rsvp, .. } => {
                let event = self.events.iter_mut().find(|candidate| {
                    candidate.id == *event
                        && candidate.is_meeting
                        && !candidate.is_organizer
                        && !candidate.cancelled
                })?;
                event.response = match rsvp {
                    Rsvp::Accept => EventResponse::Accept,
                    Rsvp::Tentative => EventResponse::Tentative,
                    Rsvp::Decline => EventResponse::Decline,
                };
                Some(CalendarResult::Responded)
            }
            CalendarCommand::Create(event)
                if event.folder_id == self.folder.id && event.valid() =>
            {
                let start: jiff::civil::DateTime = event.start.parse().ok()?;
                let end: jiff::civil::DateTime = event.end.parse().ok()?;
                if start >= end {
                    return None;
                }
                let id: outlook_core::ItemId =
                    format!("showcase-created-{}", self.next_id).parse().ok()?;
                self.next_id += 1;
                self.events.push(CalendarEvent {
                    id: id.clone(),
                    folder_id: event.folder_id.clone(),
                    subject: event.subject.clone(),
                    start: event.start.clone(),
                    end: event.end.clone(),
                    all_day: false,
                    cancelled: false,
                    is_meeting: false,
                    is_organizer: true,
                    response: EventResponse::Organizer,
                    location: Some(event.location.clone()),
                    organizer: None,
                    preview: event.body.clone(),
                });
                Some(CalendarResult::Created(id))
            }
            CalendarCommand::Create(_) => None,
        }
    }
}

#[cfg(all(test, feature = "desktop"))]
#[test]
fn showcase_calendar_filters_ranges_and_reconciles_responses() {
    use outlook_core::calendar::{EventResponse, Rsvp};
    use outlook_web::{CalendarCommand, CalendarResult};
    let mut calendar = ShowcaseCalendar::new("2026-12-21".parse().unwrap());
    let range = CalendarCommand::LoadRange {
        start: "2026-12-21T00:00:00.000".into(),
        end: "2026-12-24T00:00:00.000".into(),
    };
    let Some(CalendarResult::Loaded { events, .. }) = calendar.apply(&range) else {
        panic!("range should load")
    };
    assert_eq!(events.len(), 1);
    assert!(matches!(
        calendar.apply(&CalendarCommand::Respond {
            event: events[0].id.clone(),
            rsvp: Rsvp::Accept,
            notify: true,
        }),
        Some(CalendarResult::Responded)
    ));
    let Some(CalendarResult::Loaded { events, .. }) = calendar.apply(&range) else {
        panic!("range should reload")
    };
    assert_eq!(events[0].response, EventResponse::Accept);
}

/// Match the browser snapshot. No thread, other folder rows or continuation.
#[cfg(feature = "desktop")]
pub fn startup(full: &Mailbox, limit: usize) -> Mailbox {
    let mut mail = Mailbox::new(full.account().clone(), full.id().clone());
    for f in full.folders() {
        mail.merge_folder(FolderUpdate {
            id: f.id.clone(),
            name: f.name.clone(),
            unread: f.unread,
            parent: f.parent.clone().map(Change::Set).unwrap_or_default(),
        });
    }
    let inbox = "inbox".parse().unwrap();
    mail.select_folder(&inbox);
    page(
        &mut mail,
        full.folder(&inbox)
            .unwrap()
            .rows()
            .iter()
            .take(limit)
            .cloned()
            .collect(),
        None,
    );
    mail.synced_at = full.synced_at;
    mail
}

#[cfg(feature = "desktop")]
pub fn startup_items()
-> std::collections::HashMap<outlook_core::ConversationId, outlook_core::ItemId> {
    // Two other messages in this conversation belong to Studio.
    [(LUNCH.parse().unwrap(), "l1".parse().unwrap())].into()
}

fn load_pages(mail: &mut Mailbox) {
    mail.select_folder(&"inbox".parse().unwrap());
    let design = row(
        DESIGN,
        "Maya Chen",
        "Design review",
        (11, 42),
        (1, 1),
        "I moved the map closer to the entrance.",
    );
    page(
        mail,
        vec![design, lunch()],
        Some(Position::InstanceKey("lunch-key".into())),
    );

    // The next page includes the requested boundary conversation.
    let mut proof = row(
        PROOF,
        "Noura Salim",
        "Field guide proofs",
        (9, 50),
        (1, 1),
        "The printer sent the first set of proofs.",
    );
    proof.has_attachments = true;
    let opening = row(
        "opening",
        "North Gallery",
        "An evening at the gallery",
        (9, 12),
        (0, 0),
        "Join us on Friday for the opening of Tidal Forms.",
    );
    let notes = row(
        "notes",
        "Theo Park",
        "Workshop notes",
        (8, 24),
        (1, 1),
        "Two more people signed up for Saturday.\n\nCould you bring a couple of extra sketchbooks?\n\nThanks,\nTheo",
    );
    let travel = row(
        "train",
        "Lena Fischer",
        "Train times for Saturday’s workshop and where to meet before we leave",
        (7, 30),
        (0, 0),
        "The earlier train gets us there before the doors open.",
    );
    page(mail, vec![lunch(), proof, opening, notes, travel], None);

    mail.select_folder(&"studio".parse().unwrap());
    page(
        mail,
        vec![row(
            LUNCH,
            "Ari Patel",
            "Lunch plans",
            (10, 35),
            (2, 2),
            "I booked a table for four at noon.",
        )],
        None,
    );
    mail.select_folder(&"sent".parse().unwrap());
    page(
        mail,
        vec![row(
            DESIGN,
            "You",
            "Design review",
            (10, 20),
            (0, 1),
            "Can we make the courtyard easier to find?",
        )],
        None,
    );
    mail.select_folder(&"archive".parse().unwrap());
    let archive = archive_page(&Position::Offset(0)).unwrap();
    page(mail, archive.rows, archive.next);
    for n in 1..=100 {
        let id = format!("archive-{n}");
        let text = JOURNAL;
        mail.thread_mut(id.parse().unwrap()).merge([Ok(message(
            &id,
            "archive",
            "Lina Omar",
            text,
        ))]);
    }

    mail.select_folder(&"deleted".parse().unwrap());
    page(mail, vec![], None);
}

const JOURNAL: &str = "ملخص أسبوع التصميم — Studio notes";

/// An indexed continuation followed by an inclusive condition boundary.
pub fn archive_page(position: &Position) -> Option<Page> {
    let (range, next) = match position {
        Position::Offset(0) => (0..40, Some(Position::Offset(40))),
        Position::Offset(40) => (40..80, Some(Position::InstanceKey("Journal-79".into()))),
        Position::InstanceKey(key) if key == "Journal-79" => (79..101, None),
        _ => return None,
    };
    let rows = range
        .map(|n| {
            if n == 0 {
                row(
                    "paper",
                    "Noura Salim",
                    "Paper samples",
                    (8, 0),
                    (0, 0),
                    "The uncoated stock is my favorite.",
                )
            } else {
                row(
                    &format!("archive-{n}"),
                    "Lina Omar",
                    &format!("Studio journal · {n:03}"),
                    ((480 - n) / 60, (480 - n) % 60),
                    (0, 0),
                    JOURNAL,
                )
            }
        })
        .collect();
    Some(Page { rows, next })
}

fn load_threads(mail: &mut Mailbox) {
    let thread = mail.thread_mut(DESIGN.parse().unwrap());
    let reply = "Hi Alex,\r\n\r\nI moved the map closer to the entrance. The blue path now leads straight to the courtyard, with a stop at the information desk.\r\n\r\nCould you check the new route before our review at two?\r\n\r\nThanks,\r\nMaya";
    let question = "Can we make the courtyard easier to find? A few visitors missed the turn during yesterday’s walkthrough.";
    let mut latest = message("d1", "inbox", "Maya Chen", reply);
    latest.received_at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(11 * 3600 + 42 * 60));
    latest.normalized_body = Change::Set(Body::Text(format!(
        "{reply}\r\n\r\nEarlier message from Alex\r\n> {question}"
    )));
    let mut original = message("d2", "sent", "You", question);
    original.received_at = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(10 * 3600 + 20 * 60));
    thread.merge([Ok(latest), Ok(original)]);
    for (id, parent) in [("d1", Some("d2")), ("d2", None)] {
        thread.merge_node(outlook_core::ConversationNode {
            message: format!("<{id}>").parse().unwrap(),
            parent: parent.map(|p| format!("<{p}>").parse().unwrap()),
            root: Some(parent.is_none()),
            items: vec![id.parse().unwrap()],
        });
    }
    // A later response updates the preview without supplying a body.
    thread.merge([Ok(ItemUpdate {
        details: Default::default(),
        id: "d1".parse().unwrap(),
        received_at: None,
        folder: None,
        sender: None,
        preview: Some("I moved the map closer to the entrance.".into()),
        unique_body: Change::Omitted,
        normalized_body: Change::Omitted,
    })]);
    mail.thread_mut(LUNCH.parse().unwrap()).merge([
        Ok(message(
            "l3",
            "studio",
            "Ari Patel",
            "I booked a table for four at noon.",
        )),
        Ok(message(
            "l2",
            "studio",
            "Maya Chen",
            "I’m in. I’ll bring the sketches.",
        )),
        Ok(message(
            "l1",
            "inbox",
            "Sam Rivera",
            "The terrace is open again. Shall we meet there?\n\nI can bring the sketches from the studio.",
        )),
    ]);
    let mut proof = message(
        "p1",
        "inbox",
        "Noura Salim",
        "The printer sent the first set of proofs. The red on the cover looks good in daylight.",
    );
    proof.details.attachments = Some(vec![outlook_core::Attachment {
        id: Some("proof-notes".parse().unwrap()),
        name: "proof-notes.txt".into(),
        content_type: Some("text/plain".into()),
        size: Some(PROOF_FILE.len() as u64),
        inline: false,
    }]);
    mail.thread_mut(PROOF.parse().unwrap())
        .merge([Ok(proof), Err("p2".parse().unwrap())]);
    let invitation = ItemUpdate {
        details: Default::default(),
        id: "g1".parse().unwrap(),
        received_at: None,
        folder: Some("inbox".parse().unwrap()),
        sender: Some("North Gallery".into()),
        preview: Some("Join us on Friday for the opening of Tidal Forms.".into()),
        unique_body: Change::Set(Body::Html(
            r#"<p>Join us on Friday for the opening of Tidal Forms.</p><img src="https://track.invalid/open?id=42"><link rel="stylesheet" href="https://track.invalid/style"><style>@font-face{src:url(https://track.invalid/font)}</style><script src="https://track.invalid/script"></script><iframe src="https://track.invalid/frame"></iframe><a href="https://track.invalid/preview">Link</a>"#.into(),
        )),
        normalized_body: Change::Omitted,
    };
    mail.thread_mut("opening".parse().unwrap())
        .merge([Ok(invitation)]);
    for (id, item) in [
        (
            "notes",
            message(
                "n1",
                "inbox",
                "Theo Park",
                "Two more people signed up for Saturday. Could you bring a couple of extra sketchbooks?",
            ),
        ),
        (
            "train",
            message(
                "t1",
                "inbox",
                "Lena Fischer",
                "The earlier train gets us there before the doors open. Meet me on platform three at nine.",
            ),
        ),
        (
            "paper",
            message(
                "s1",
                "archive",
                "Noura Salim",
                "The uncoated stock is my favorite. It takes pencil well, too.",
            ),
        ),
    ] {
        mail.thread_mut(id.parse().unwrap()).merge([Ok(item)]);
    }
}

#[cfg(any(feature = "desktop", test))]
pub fn retry(thread: &outlook_core::Thread) -> outlook_core::Messages {
    let mut updates = outlook_core::Messages {
        sync_state: thread.sync_state.clone(),
        ..Default::default()
    };
    if thread.failed().iter().any(|id| id.as_str() == "p2") {
        updates.items.push(message(
            "p2",
            "sent",
            "You",
            "Please check the cover color when the proofs arrive.",
        ));
    }
    updates
}

#[cfg(test)]
mod tests {
    use super::*;
    use outlook_core::ReadingText;

    #[test]
    fn opening_a_cross_folder_thread_preserves_both_list_summaries() {
        let mut mail = mailbox(false);
        let inbox = mail.active_folder().unwrap();
        assert_eq!(inbox.rows().len(), 6);
        let id = inbox.rows()[0].id.clone();
        let items = mail.thread(&id).unwrap().items();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].folder.as_ref().unwrap().as_str(), "inbox");
        assert_eq!(items[1].folder.as_ref().unwrap().as_str(), "sent");
        assert!(
            matches!(items[0].reading_text(), ReadingText::Unique(text) if text.contains("courtyard"))
        );

        mail.select_folder(&"sent".parse().unwrap());
        let sent = &mail.active_folder().unwrap().rows()[0];
        assert_eq!(sent.id, id);
        assert!(!sent.unread.is_unread_in_folder());
        mail.select_folder(&"inbox".parse().unwrap());
        let inbox = mail.active_folder().unwrap();
        assert_eq!(inbox.unread, Some(3));
        assert!(inbox.rows()[0].unread.is_unread_in_folder());
        assert!(!inbox.rows()[1].unread.is_unread_in_folder());
        assert_eq!(inbox.rows()[1].unread.global, 2);
    }

    #[test]
    fn retry_recovers_only_the_missing_message() {
        let mut mail = mailbox(false);
        let id = PROOF.parse().unwrap();
        assert_eq!(mail.thread(&id).unwrap().failed().len(), 1);
        let messages = retry(mail.thread(&id).unwrap());
        mail.thread_mut(id.clone()).apply(messages);
        let thread = mail.thread(&id).unwrap();
        assert!(thread.failed().is_empty());
        assert_eq!(thread.items().len(), 2);
    }
}
