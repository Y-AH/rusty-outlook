//! Inbox observation shares the verified worker. Each tick does at most one
//! page or conversation read with its identity check, then yields to the UI.
use super::*;
use crate::mcp::{Backend, events::Events};
use outlook_core::{
    Conversation,
    arrivals::{Arrivals, Delivery},
};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};

const PERIOD: Duration = Duration::from_secs(30);

struct Scan {
    started: SystemTime,
    since: SystemTime,
    next: Option<Position>,
    pages: HashSet<Position>,
    conversations: HashSet<ConversationId>,
    pending: VecDeque<Conversation>,
    incomplete: bool,
}

impl Scan {
    fn new(started: SystemTime, since: SystemTime) -> Self {
        Self {
            started,
            since,
            next: Some(Position::Offset(0)),
            pages: HashSet::new(),
            conversations: HashSet::new(),
            pending: VecDeque::new(),
            incomplete: false,
        }
    }

    fn page(&mut self, page: Page) {
        let mut recent = false;
        for row in page.rows {
            if row.received_at >= self.since {
                recent = true;
                if self.conversations.insert(row.id.clone()) {
                    self.pending.push_back(row);
                }
            }
        }
        // A page containing only older mail covers our lookback interval.
        self.next = page.next.filter(|_| recent);
        if let Some(next) = &self.next
            && (self.pages.len() >= 8 || self.pages.contains(next))
        {
            self.incomplete = true;
            self.next = None;
        }
    }
}

#[derive(Default)]
pub(super) struct Watcher {
    arrivals: Arrivals,
    refreshed: Option<(Instant, outlook_core::Folder)>,
    started: Option<SystemTime>,
    last: Option<SystemTime>,
    next_check: Option<Instant>,
    scan: Option<Scan>,
    failures: u32,
    unavailable: bool,
}

impl Watcher {
    /// A completed UI refresh gives us the same immutable Inbox prefix as
    /// a fresh list read. Never reuse a paging operation or another folder.
    pub(super) fn refreshed(&mut self, mail: &Mailbox, mode: &Mode) {
        if self.started.is_some()
            && !mode.startup_page
            && let Some(folder) = mail.active_folder()
            && mode.roles.get(&folder.id) == Some(&outlook_web::FolderRole::Inbox)
        {
            self.refreshed = Some((Instant::now(), folder.clone()));
        }
    }

    pub(super) fn resolve(&self, item: &ItemId) -> Option<&ConversationId> {
        self.arrivals.conversation(item)
    }

    pub(super) fn subject(&self, id: &ConversationId) -> Option<&str> {
        self.arrivals.subject(id)
    }

    pub(super) fn status(&self) -> Value {
        let state = if self.started.is_none() {
            "idle"
        } else if self.unavailable {
            "unavailable"
        } else if self.failures > 0 {
            "retrying"
        } else {
            "watching"
        };
        json!({"state":state, "last_checked": self.last.and_then(mcp::time)})
    }

    pub(super) fn tick(
        &mut self,
        backend: &Backend,
        source: &mut Source,
        mail: &Mailbox,
        mode: &Mode,
        cancel: &Cancellation,
    ) -> Result<(), Error> {
        let events = &backend.events;
        self.arrivals.expire(Instant::now());
        if !backend.alive() || !events.watching() {
            if self.started.is_some() {
                // Live cursors remain readable for an hour after polling
                // stops. A new demo watch can replay its single fixture.
                let arrivals = if matches!(source, Source::Browser(_)) {
                    std::mem::take(&mut self.arrivals)
                } else {
                    Arrivals::default()
                };
                *self = Self {
                    arrivals,
                    ..Self::default()
                };
            }
            return Ok(());
        }
        if self.next_check.is_some_and(|due| Instant::now() < due) {
            return Ok(());
        }
        let now = SystemTime::now();
        let started = *self.started.get_or_insert(now);
        let session = match source {
            Source::Browser(session)
                if !mode.startup_page && session.capabilities().threads != Access::Unavailable =>
            {
                session
            }
            Source::Synthetic(provider) if provider.config.scenario == Scenario::Mcp => {
                // Deliberately simulate one existing fixture message as arriving
                // five seconds after the first subscription in this demo only.
                if self.next_check.is_none() {
                    self.next_check = Some(Instant::now() + Duration::from_secs(5));
                } else if self.last.is_none() {
                    let Some(row) = mail.folder(&"inbox".parse().unwrap()).and_then(|folder| {
                        folder.rows().iter().find(|r| r.id.as_str() == "design")
                    }) else {
                        events.gap();
                        self.last = Some(now);
                        return Ok(());
                    };
                    self.publish(
                        events,
                        row,
                        Delivery {
                            item: "d1".parse().unwrap(),
                            received: now,
                            has_attachments: Some(false),
                        },
                        started,
                    );
                    self.last = Some(now);
                }
                return Ok(());
            }
            _ => {
                if !self.unavailable {
                    events.error();
                    self.unavailable = true;
                }
                return Ok(());
            }
        };
        let inbox = mode
            .roles
            .iter()
            .find(|(_, role)| **role == outlook_web::FolderRole::Inbox)
            .map(|(folder, _)| folder)
            .ok_or(Error::Identity)?;
        // Overlap by a poll interval to handle delayed results and equal
        // timestamps. The first observation establishes a silent time floor.
        let since = self
            .last
            .and_then(|t| t.checked_sub(PERIOD))
            .unwrap_or(started)
            .max(started);
        let mut scan = self.scan.take().unwrap_or_else(|| {
            let mut scan = Scan::new(now, since);
            if let Some(floor) = self.arrivals.earliest_scan()
                && floor > since
            {
                scan.since = floor;
                scan.incomplete = true;
            }
            scan
        });
        let checked = if let Some(row) = scan.pending.pop_front() {
            session.deliveries(&row.id, inbox).map(|batch| {
                scan.incomplete |= batch.incomplete;
                if backend.alive() && !cancel.stop.load(Ordering::Acquire) {
                    for item in batch.items {
                        self.publish(events, &row, item, scan.since);
                    }
                }
            })
        } else {
            let position = scan.next.take().expect("unfinished Inbox page");
            let page = if position == Position::Offset(0)
                && let Some((read, folder)) = self.refreshed.take()
                && read.elapsed() <= Duration::from_secs(5)
                && folder.id == *inbox
            {
                Ok(Page {
                    rows: folder.rows().to_vec(),
                    next: folder.checkpoint().next.clone(),
                })
            } else {
                session.page(inbox, &position)
            };
            page.map(|page| {
                scan.pages.insert(position);
                scan.page(page);
            })
        };
        match checked {
            Ok(()) => {
                self.unavailable = false;
                if scan.pending.is_empty() && scan.next.is_none() {
                    if scan.incomplete {
                        events.gap();
                    }
                    self.last = Some(scan.started);
                    self.failures = 0;
                    self.next_check = Some(Instant::now() + PERIOD);
                } else {
                    self.scan = Some(scan);
                }
            }
            Err(Error::ReadUnavailable) => {
                if !self.unavailable {
                    events.error();
                    self.unavailable = true;
                }
                self.next_check = Some(Instant::now() + PERIOD);
            }
            Err(err @ (Error::Offline | Error::Http(_) | Error::Protocol | Error::Checkpoint)) => {
                if err == Error::Protocol {
                    session.verify()?;
                }
                events.error();
                self.next_check = Some(Instant::now() + PERIOD * (1 << self.failures.min(3)));
                self.failures = self.failures.saturating_add(1);
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    fn publish(
        &mut self,
        events: &Events,
        row: &Conversation,
        delivery: Delivery,
        since: SystemTime,
    ) {
        if self
            .arrivals
            .record(&row.id, &row.subject, &delivery, since)
        {
            events.publish(json!({
                "item_id": delivery.item.as_str(),
                "conversation_id": row.id.as_str(),
                "folder":"inbox",
                "received_at": mcp::time(delivery.received),
                "has_attachments": delivery.has_attachments,
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrivals_cover_page_overlap_and_report_stalled_cursors_without_switching_views() {
        let mut mail = demo::mailbox(false);
        let inbox = mail.active_folder().unwrap().id.clone();
        let mode = Mode {
            roles: Arc::new(HashMap::from([(
                inbox.clone(),
                outlook_web::FolderRole::Inbox,
            )])),
            ..Mode::default()
        };
        let mut watcher = Watcher::default();
        watcher.refreshed(&mail, &mode);
        assert!(watcher.refreshed.is_none());
        watcher.started = Some(SystemTime::UNIX_EPOCH);
        watcher.refreshed(&mail, &mode);
        mail.select_folder(&"archive".parse().unwrap());
        watcher.refreshed(&mail, &mode);
        let (_, refreshed) = watcher.refreshed.take().unwrap();
        assert_eq!(refreshed.id, inbox);
        let row = refreshed.rows()[0].clone();
        let mut scan = Scan::new(SystemTime::now(), row.received_at);
        let key = Position::InstanceKey("duplicate".into());
        let page = || Page {
            rows: vec![row.clone()],
            next: Some(key.clone()),
        };
        scan.page(page());
        assert_eq!(scan.next.as_ref(), Some(&key));
        scan.pages.insert(key.clone());
        scan.page(page());
        assert!(scan.incomplete && scan.next.is_none());
        assert_eq!(scan.pending.len(), 1);
        let events = Arc::new(Events::new());
        let mut watch = events.test_subscription();
        let since = row.received_at;
        let mut read = row.clone();
        read.unread.in_folder = 0;
        let new_thread = &refreshed.rows()[1];
        for (thread, id, received) in [
            (&row, "old", SystemTime::UNIX_EPOCH),
            (&row, "a", since),
            (&row, "b", since),
            (&read, "a", since),
            (new_thread, "c", since),
            (new_thread, "c", since),
        ] {
            watcher.publish(
                &events,
                thread,
                Delivery {
                    item: id.parse().unwrap(),
                    received,
                    has_attachments: None,
                },
                since,
            );
        }
        for (item, thread) in [("a", &row), ("b", &row), ("c", new_thread)] {
            let (method, payload) = watch.next().unwrap();
            assert_eq!(method, "event");
            assert_eq!(payload["data"]["item_id"], item);
            assert_eq!(payload["data"]["conversation_id"], thread.id.as_str());
        }
        assert!(watch.next().is_none());
        assert_eq!(watcher.resolve(&"old".parse().unwrap()), None);
        assert_eq!(watcher.resolve(&"a".parse().unwrap()), Some(&row.id));
        assert_eq!(watcher.resolve(&"b".parse().unwrap()), Some(&row.id));
        assert_eq!(watcher.subject(&row.id), Some(row.subject.as_str()));
        assert_eq!(events.gaps(), 0);
        assert_eq!(mail.active_folder().unwrap().id.as_str(), "archive");
    }
}
