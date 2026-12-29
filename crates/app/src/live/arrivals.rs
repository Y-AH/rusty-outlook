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
    active: bool,
    catch_up: bool,
    since: Option<SystemTime>,
    last: Option<SystemTime>,
    next_check: Option<Instant>,
    scan: Option<Scan>,
    failures: u32,
    unavailable: bool,
}

impl Watcher {
    pub(super) fn restore(events: &Events) -> Self {
        let recovery = events.recovery();
        Self {
            arrivals: recovery.arrivals,
            catch_up: recovery.since.is_some(),
            since: recovery.since,
            last: recovery.checked,
            ..Self::default()
        }
    }

    fn begin(&mut self, events: &Events, now: SystemTime) -> Option<Scan> {
        // Save the first silent baseline before any Inbox read. On a failed
        // write, retry the same floor before observing any more deliveries.
        let since = self.since.unwrap_or(now);
        if (self.since.is_none() || events.storage_failed()) && !events.checkpoint(since, self.last)
        {
            self.since = Some(since);
            return None;
        }
        self.since = Some(since);
        let mut scan = Scan::new(now, since);
        if let Some(floor) = self.arrivals.earliest_scan()
            && floor > since
        {
            // Report a lost overlap once. A successful scan from the new
            // floor can still establish coverage for the next interval.
            events.gap();
            scan.since = floor;
        }
        Some(scan)
    }

    fn retry(&mut self) {
        self.next_check = Some(Instant::now() + PERIOD * (1 << self.failures.min(3)));
        self.failures = self.failures.saturating_add(1);
    }

    fn finish(&mut self, events: &Events, scan: Scan) {
        self.next_check = Some(Instant::now() + PERIOD);
        self.catch_up = false;
        if scan.incomplete {
            // A capped page or partial conversation can persist for many
            // polls. Keep the last safe floor and bound retry traffic.
            self.retry();
            events.gap();
            return;
        }
        // Revisit one interval for delayed results and equal receipt times.
        let since = scan
            .started
            .checked_sub(PERIOD)
            .unwrap_or(scan.since)
            .max(scan.since);
        if events.checkpoint(since, Some(scan.started)) {
            self.since = Some(since);
            self.last = Some(scan.started);
            self.failures = 0;
        }
    }

    /// A completed UI refresh gives us the same immutable Inbox prefix as
    /// a fresh list read. Never reuse a paging operation or another folder.
    pub(super) fn refreshed(&mut self, mail: &Mailbox, mode: &Mode) {
        if self.active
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
        let state = if !self.active {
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
        self.arrivals.expire(Instant::now(), self.since);
        if !events.storage_failed() {
            events.expire();
        }
        // Reconcile a prior watch once on verified startup. Further polling
        // still requires an active subscription or its reconnect grace.
        let resume = self.catch_up
            && matches!(source, Source::Browser(session) if session.capabilities().threads != Access::Unavailable)
            && !mode.startup_page;
        if !backend.alive() || !(resume || events.watching()) {
            if self.active {
                if matches!(source, Source::Synthetic(_)) {
                    *self = Self::default();
                } else {
                    self.active = false;
                    self.scan = None;
                    self.next_check = None;
                    self.refreshed = None;
                }
            }
            return Ok(());
        }
        self.active = true;
        if self.next_check.is_some_and(|due| Instant::now() < due) {
            return Ok(());
        }
        let now = SystemTime::now();
        let session = match source {
            Source::Browser(session)
                if !mode.startup_page && session.capabilities().threads != Access::Unavailable =>
            {
                session
            }
            Source::Synthetic(provider) if provider.config.scenario == Scenario::Mcp => {
                let started = *self.since.get_or_insert(now);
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
        let Some(mut scan) = self.scan.take().or_else(|| self.begin(events, now)) else {
            self.next_check = Some(Instant::now() + PERIOD);
            return Ok(());
        };
        let checked = if let Some(row) = scan.pending.pop_front() {
            session.deliveries(&row.id, inbox).map(|batch| {
                scan.incomplete |= batch.incomplete;
                if backend.alive() && !cancel.stop.load(Ordering::Acquire) {
                    for item in batch.items {
                        if !self.publish(events, &row, item, scan.since) {
                            break;
                        }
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
        if !backend.alive() || cancel.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        match checked {
            Ok(()) => {
                self.unavailable = false;
                if events.storage_failed() {
                    // Drop tentative IDs. The next attempt starts at the last
                    // durable scan, even if a write failed partway down a page.
                    *self = Self::restore(events);
                    self.next_check = Some(Instant::now() + PERIOD);
                } else if scan.pending.is_empty() && scan.next.is_none() {
                    self.finish(events, scan);
                } else {
                    self.scan = Some(scan);
                }
            }
            Err(Error::ReadUnavailable) => {
                self.catch_up = false;
                if !self.unavailable {
                    events.error();
                    self.unavailable = true;
                }
                self.next_check = Some(Instant::now() + PERIOD);
            }
            Err(err @ (Error::Offline | Error::Http(_) | Error::Protocol | Error::Checkpoint)) => {
                self.catch_up = false;
                if err == Error::Protocol {
                    session.verify()?;
                }
                events.error();
                self.retry();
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
    ) -> bool {
        !self
            .arrivals
            .record(&row.id, &row.subject, &delivery, since)
            || events.publish(&row.id, &delivery)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_reconciles_an_interrupted_scan_and_simultaneous_offline_replies() {
        let dir = tempfile::tempdir().unwrap();
        let open = || {
            Arc::new(
                Events::restore(
                    outlook_store::EventJournal::at(dir.path().join("checkpoint"), [1; 32])
                        .unwrap(),
                )
                .unwrap(),
            )
        };
        let mail = demo::mailbox(false);
        let mut row = mail.active_folder().unwrap().rows()[0].clone();
        let now = SystemTime::now();
        let start = now - Duration::from_secs(7200);
        let middle = now - Duration::from_secs(3600);
        let delivery = |id: &str, received| Delivery {
            item: id.parse().unwrap(),
            received,
            has_attachments: Some(true),
        };
        let first = open();
        let mut watch = first.test_subscription();
        let mut worker = Watcher::restore(&first);
        assert!(!worker.catch_up);
        let scan = worker.begin(&first, start).unwrap();
        assert!(worker.publish(&first, &row, delivery("old", start - PERIOD), scan.since));
        assert!(watch.next().is_none());
        worker.finish(&first, scan);
        let scan = worker.begin(&first, middle).unwrap();
        assert!(worker.publish(&first, &row, delivery("seen", middle), scan.since));
        assert_eq!(watch.next().unwrap().1["data"]["item_id"], "seen");
        // Close after the newest page, before reading an older reply.
        drop(worker);
        drop(watch);
        drop(first);

        let second = open();
        let mut worker = Watcher::restore(&second);
        assert!(worker.catch_up);
        assert_eq!(worker.last, Some(start));
        assert_eq!(worker.resolve(&"seen".parse().unwrap()), Some(&row.id));
        assert_eq!(worker.subject(&row.id), Some(""));
        let mut watch = second.test_subscription();
        let mut scan = worker.begin(&second, now).unwrap();
        assert_eq!(scan.since, start);
        row.received_at = now;
        scan.page(Page {
            rows: vec![row.clone(), row.clone()],
            next: None,
        });
        assert_eq!(scan.pending.len(), 1);
        let thread = scan.pending.pop_front().unwrap();
        for (id, received) in [
            ("older-reply", middle - PERIOD),
            ("seen", middle),
            ("Seen", middle),
            ("reply", now),
            ("reply", now),
        ] {
            assert!(worker.publish(&second, &thread, delivery(id, received), scan.since));
        }
        worker.finish(&second, scan);
        for expected in ["older-reply", "Seen", "reply"] {
            assert_eq!(watch.next().unwrap().1["data"]["item_id"], expected);
        }
        assert!(watch.next().is_none());
        drop(worker);
        drop(watch);
        drop(second);

        let third = open();
        let mut worker = Watcher::restore(&third);
        assert_eq!(worker.last, Some(now));
        let mut scan = worker.begin(&third, now + PERIOD).unwrap();
        assert_eq!(scan.since, now - PERIOD);
        let mut watch = third.test_subscription();
        assert!(worker.publish(&third, &row, delivery("reply", now), scan.since));
        assert!(watch.next().is_none());
        scan.incomplete = true;
        worker.finish(&third, scan);
        assert_eq!(third.gaps(), 1);
        assert_eq!(third.recovery().checked, Some(now));
    }

    #[test]
    fn failed_journal_write_never_exposes_a_cursor_or_loses_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("checkpoint");
        let events = Arc::new(
            Events::restore(outlook_store::EventJournal::at(path.clone(), [1; 32]).unwrap())
                .unwrap(),
        );
        let mut worker = Watcher::restore(&events);
        let mut watch = events.test_subscription();
        let now = SystemTime::now();
        let scan = worker.begin(&events, now).unwrap();
        let mail = demo::mailbox(false);
        let row = &mail.active_folder().unwrap().rows()[0];
        let make_item = || Delivery {
            item: "retry".parse().unwrap(),
            received: now,
            has_attachments: None,
        };
        let moved = dir.path().join("unavailable");
        std::fs::rename(&path, &moved).unwrap();
        assert!(!worker.publish(&events, row, make_item(), scan.since));
        assert!(events.storage_failed());
        assert!(watch.next().is_none());
        let mut retry = Watcher::restore(&events);
        assert!(retry.begin(&events, now + PERIOD).is_none());
        std::fs::rename(moved, path).unwrap();
        let scan = retry.begin(&events, now + PERIOD).unwrap();
        assert_eq!(scan.since, now);
        assert!(!events.storage_failed());
        assert!(retry.publish(&events, row, make_item(), scan.since));
        assert_eq!(watch.next().unwrap().1["data"]["item_id"], "retry");
        assert!(watch.next().is_none());
    }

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
        watcher.active = true;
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
