//! SEP-3415 push delivery. One bounded window per enabled mailbox. A stream
//! retains a position, never a private queue of mail or a lock across I/O.
use axum::response::{IntoResponse, Response, Sse, sse::Event};
use jiff::Timestamp;
use outlook_core::{
    ConversationId,
    arrivals::{Arrivals, Delivery},
};
use outlook_store::{CacheError, CacheResult, EventJournal};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::watch;
use zeroize::Zeroizing;

pub(super) const EXTENSION: &str = "io.modelcontextprotocol/events";
const NAME: &str = "mail.received";
const LIMIT: usize = 1000;
const RETENTION: Duration = Duration::from_secs(3600);
const GRACE: Duration = Duration::from_secs(60);

pub(super) fn catalogue() -> Value {
    json!({"resultType":"complete","events":[{
        "name": NAME,
        "description":"A new Inbox message, including a reply. Use mail_read with item_id to read it.",
        "delivery":["push"],
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "payloadSchema":{"type":"object","properties":{
            "item_id":{"type":"string"},
            "conversation_id":{"type":"string"},
            "folder":{"type":"string","const":"inbox"},
            "received_at":{"type":"string"},
            "has_attachments":{"type":"boolean"}
        }, "required":["item_id","conversation_id","folder","received_at"],"additionalProperties":false}
    }]})
}

#[derive(Clone, Serialize, Deserialize)]
enum Occurrence {
    Arrival {
        item_id: String,
        conversation_id: String,
        received_at: SystemTime,
        has_attachments: Option<bool>,
    },
    Gap,
    Error,
}

#[derive(Clone, Serialize, Deserialize)]
struct History {
    epoch: String,
    head: u64,
    entries: VecDeque<(SystemTime, Occurrence)>,
    // The next inclusive scan floor advances only on a complete scan. Pages
    // arrive newest first, so received_at alone cannot establish coverage.
    since: Option<SystemTime>,
    checked: Option<SystemTime>,
    received_at: Option<SystemTime>,
    evicted_through: Option<SystemTime>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            epoch: format!("{:x}-", Timestamp::now().as_nanosecond()),
            head: 0,
            entries: VecDeque::new(),
            since: None,
            checked: None,
            received_at: None,
            evicted_through: None,
        }
    }
}

fn age(created: SystemTime) -> Duration {
    created.elapsed().unwrap_or_default()
}

impl History {
    fn append(&mut self, event: Occurrence) {
        if let Occurrence::Arrival { received_at, .. } = &event {
            self.received_at = self.received_at.max(Some(*received_at));
        }
        self.head += 1;
        self.entries.push_back((SystemTime::now(), event));
        if self.entries.len() > LIMIT
            && let Some((_, Occurrence::Arrival { received_at, .. })) = self.entries.pop_front()
        {
            self.evicted_through = self.evicted_through.max(Some(received_at));
        }
    }

    // An old occurrence is no longer replayable, but its ID can still be
    // needed for deduplication during the first scan after a long absence.
    fn can_expire(&self) -> bool {
        self.entries.front().is_some_and(|(t, event)| {
            age(*t) >= RETENTION && !matches!(event,
                Occurrence::Arrival { received_at, .. } if self.since.is_some_and(|s| *received_at >= s))
        })
    }

    fn cursor(&self, position: u64) -> String {
        format!("{}{position}", self.epoch)
    }

    fn resume(&self, cursor: Option<&str>, max_age: Duration) -> (u64, bool) {
        let Some(cursor) = cursor else {
            return (self.head, false);
        };
        let Some(position) = cursor
            .strip_prefix(&self.epoch)
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|p| *p <= self.head)
        else {
            return (self.head, true);
        };
        let available = self
            .entries
            .iter()
            .rev()
            .take_while(|(t, _)| age(*t) < max_age.min(RETENTION))
            .count();
        let floor = self.head - available as u64;
        (position.max(floor), position < floor)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    Disconnect,
    Revoked,
}

#[derive(Default)]
struct Window {
    history: History,
    subscribers: usize,
    last_disconnect: Option<Instant>,
    gaps: usize,
    end: Option<End>,
    storage_failed: bool,
}

pub(crate) struct Recovery {
    pub arrivals: Arrivals,
    pub since: Option<SystemTime>,
    pub checked: Option<SystemTime>,
}

pub(crate) struct Events {
    window: watch::Sender<Window>,
    pub(super) sockets: AtomicUsize,
    // Only the mailbox worker writes. Serialize it with close so a late
    // write cannot recreate a deleted journal after disable or sign-out.
    journal: Mutex<Option<EventJournal>>,
}

impl Events {
    pub(crate) fn new() -> Self {
        Self {
            window: watch::Sender::new(Window::default()),
            sockets: AtomicUsize::new(0),
            journal: Mutex::new(None),
        }
    }

    pub(crate) fn restore(journal: EventJournal) -> CacheResult<Self> {
        let mut events = Self::new();
        if let Some(bytes) = journal.load()? {
            let history: History =
                serde_json::from_slice(&bytes).map_err(|_| CacheError::Corrupt)?;
            if history.entries.len() > LIMIT || history.head < history.entries.len() as u64 {
                return Err(CacheError::Corrupt);
            }
            events.window.send_modify(|w| w.history = history);
        }
        events.journal = Mutex::new(Some(journal));
        Ok(events)
    }

    pub(crate) fn recovery(&self) -> Recovery {
        let w = self.window.borrow();
        let h = &w.history;
        let mut arrivals = Arrivals::after_eviction(h.evicted_through);
        for (created, event) in &h.entries {
            if let Occurrence::Arrival {
                item_id,
                conversation_id,
                received_at,
                has_attachments,
            } = event
                && (age(*created) < RETENTION || h.since.is_some_and(|since| *received_at >= since))
                && let (Ok(item), Ok(thread)) = (item_id.parse(), conversation_id.parse())
            {
                // Recover item references without retaining subjects or content.
                arrivals.record(
                    &thread,
                    "",
                    &Delivery {
                        item,
                        received: *received_at,
                        has_attachments: *has_attachments,
                    },
                    SystemTime::UNIX_EPOCH,
                );
            }
        }
        Recovery {
            arrivals,
            since: h.since,
            checked: h.checked,
        }
    }

    pub(crate) fn subscribers(&self) -> usize {
        self.window.borrow().subscribers
    }
    pub(crate) fn gaps(&self) -> usize {
        self.window.borrow().gaps
    }
    pub(crate) fn storage_failed(&self) -> bool {
        self.window.borrow().storage_failed
    }
    pub(crate) fn connections(&self) -> usize {
        self.sockets.load(Ordering::Relaxed)
    }
    pub(crate) fn watching(&self) -> bool {
        let w = self.window.borrow();
        w.end.is_none()
            && (w.subscribers > 0 || w.last_disconnect.is_some_and(|t| t.elapsed() < GRACE))
    }

    // Stage changes outside the watch lock. Subscribers must never see a
    // cursor before it is durable, even if shutdown interrupts a page.
    fn commit(&self, update: impl FnOnce(&mut History)) -> bool {
        let journal = self.journal.lock().unwrap();
        let mut history = {
            let w = self.window.borrow();
            if w.end.is_some() {
                return false;
            }
            w.history.clone()
        };
        let head = history.head;
        update(&mut history);
        while history.can_expire() {
            history.entries.pop_front();
        }
        if let Some(journal) = journal.as_ref()
            && serde_json::to_vec(&history)
                .map(Zeroizing::new)
                .ok()
                .is_none_or(|bytes| journal.save(&bytes).is_err())
        {
            self.window.send_modify(|w| w.storage_failed = true);
            return false;
        }
        self.window.send_modify(|w| {
            w.storage_failed = false;
            if head != history.head && matches!(history.entries.back(), Some((_, Occurrence::Gap)))
            {
                w.gaps += 1;
            }
            w.history = history;
        });
        true
    }

    pub(crate) fn expire(&self) {
        if self.window.borrow().history.can_expire() {
            self.commit(|_| {});
        }
    }

    pub(crate) fn checkpoint(&self, since: SystemTime, checked: Option<SystemTime>) -> bool {
        self.commit(|h| {
            h.since = Some(since);
            h.checked = checked;
        })
    }

    pub(crate) fn publish(&self, thread: &ConversationId, delivery: &Delivery) -> bool {
        self.commit(|h| {
            h.append(Occurrence::Arrival {
                item_id: delivery.item.as_str().into(),
                conversation_id: thread.as_str().into(),
                received_at: delivery.received,
                has_attachments: delivery.has_attachments,
            })
        })
    }

    pub(crate) fn gap(&self) {
        self.commit(|h| h.append(Occurrence::Gap));
    }
    pub(crate) fn error(&self) {
        self.commit(|h| h.append(Occurrence::Error));
    }

    pub(super) fn close(&self) {
        self.finish(End::Disconnect);
    }

    pub(crate) fn revoke(&self) {
        self.finish(End::Revoked);
    }

    fn finish(&self, reason: End) {
        let mut journal = self.journal.lock().unwrap();
        self.window.send_modify(|w| {
            w.end.get_or_insert(reason);
            w.history.entries.clear();
        });
        *journal = None;
    }
}

struct Subscription {
    events: Arc<Events>,
    position: u64,
    heartbeat: Duration,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.events.window.send_if_modified(|w| {
            w.subscribers -= 1;
            if w.subscribers == 0 {
                w.last_disconnect = Some(Instant::now());
            }
            false
        });
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Parameters {
    name: String,
    #[serde(default)]
    arguments: serde_json::Map<String, Value>,
    cursor: Option<String>,
    max_age_ms: Option<u64>,
    heartbeat_ms: Option<u64>,
}

impl Subscription {
    fn open(events: Arc<Events>, params: Value) -> Result<(Self, bool), (i32, &'static str)> {
        let p: Parameters =
            serde_json::from_value(params).map_err(|_| (-32602, "Invalid subscription"))?;
        if p.name != NAME {
            return Err((-32023, "Unknown event"));
        }
        if !p.arguments.is_empty() || p.heartbeat_ms == Some(0) {
            return Err((-32602, "Invalid subscription"));
        }
        let heartbeat =
            Duration::from_millis(p.heartbeat_ms.unwrap_or(30_000).clamp(1_000, 30_000));
        let max_age = p.max_age_ms.map(Duration::from_millis).unwrap_or(RETENTION);
        let mut start = Err((-32025, "Subscription limit reached"));
        events.window.send_modify(|w| {
            if let Some(end) = w.end {
                start = Err(match end {
                    End::Revoked => (-32024, "Access revoked"),
                    End::Disconnect => (-32603, "Mailbox disconnected"),
                });
                return;
            }
            if w.subscribers >= 16 {
                return;
            }
            w.last_disconnect = None;
            w.subscribers += 1;
            start = Ok(w.history.resume(p.cursor.as_deref(), max_age));
        });
        let (position, truncated) = start?;
        Ok((
            Self {
                events,
                position,
                heartbeat,
            },
            truncated,
        ))
    }

    fn active(&self, truncated: bool) -> Value {
        json!({"cursor":self.events.window.borrow().history.cursor(self.position),"truncated":truncated,
            "heartbeatMs":self.heartbeat.as_millis()})
    }

    fn next(&mut self) -> Option<(&'static str, Value)> {
        let w = self.events.window.borrow();
        if w.end == Some(End::Disconnect) {
            return None;
        }
        if w.end == Some(End::Revoked) {
            return Some((
                "terminated",
                json!({"error":{"code":-32024,"message":"Access revoked"}}),
            ));
        }
        let floor = w.history.head - w.history.entries.len() as u64;
        if self.position < floor {
            self.position = floor;
            drop(w);
            return Some(("active", self.active(true)));
        }
        let (created, event) = w.history.entries.get((self.position - floor) as usize)?;
        self.position += 1;
        let cursor = w.history.cursor(self.position);
        Some(match event {
            Occurrence::Arrival {
                item_id,
                conversation_id,
                received_at,
                has_attachments,
            } if age(*created) < RETENTION => {
                let (Ok(received), Ok(timestamp)) = (
                    Timestamp::try_from(*received_at),
                    Timestamp::try_from(*created),
                ) else {
                    drop(w);
                    return Some(("active", self.active(true)));
                };
                let mut data = json!({
                    "item_id":item_id, "conversation_id":conversation_id, "folder":"inbox",
                    "received_at":received.to_string()
                });
                if let Some(has) = has_attachments {
                    data["has_attachments"] = json!(has);
                }
                (
                    "event",
                    json!({"eventId":cursor,"name":NAME,"timestamp":timestamp.to_string(),"data":data,"cursor":cursor}),
                )
            }
            Occurrence::Error => (
                "error",
                json!({"error":{"code":-32603,"message":"Temporary Inbox failure"}}),
            ),
            Occurrence::Gap | Occurrence::Arrival { .. } => {
                drop(w);
                ("active", self.active(true))
            }
        })
    }
}

pub(super) fn stream(
    events: Arc<Events>,
    id: Value,
    params: Value,
) -> Result<Response, (i32, &'static str)> {
    let (mut sub, truncated) = Subscription::open(events, params)?;
    let mut wake = sub.events.window.subscribe();
    let frames = async_stream::stream! {
        let meta = json!({"io.modelcontextprotocol/subscriptionId": id});
        let mut first = Some(("active", sub.active(truncated)));
        let mut deadline = tokio::time::Instant::now() + sub.heartbeat;
        loop {
            // A transient disconnect has no terminal notification or final
            // JSON-RPC response. The client can reconnect with its cursor.
            if sub.events.window.borrow().end == Some(End::Disconnect) {
                break;
            }
            let (kind, mut params) = match first.take().or_else(|| sub.next()) {
                Some(next) => next,
                None => {
                    if tokio::time::timeout_at(deadline, wake.changed()).await.is_ok() {
                        continue;
                    }
                    ("heartbeat", json!({"cursor": sub.events.window.borrow().history.cursor(sub.position)}))
                }
            };
            params["_meta"] = meta.clone();
            let frame = json!({
                "jsonrpc": "2.0", "method": format!("notifications/events/{kind}"), "params":params
            });
            deadline = tokio::time::Instant::now() + sub.heartbeat;
            yield Ok::<_, Infallible>(Event::default().data(frame.to_string()));
            if kind == "terminated" {
                let result = json!({"jsonrpc":"2.0","id":id,"result":{"resultType":"complete","_meta":meta}});
                yield Ok(Event::default().data(result.to_string()));
                break;
            }
        }
    };
    Ok(Sse::new(frames).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Events {
        pub(crate) fn test_publish(&self, id: &str) {
            assert!(self.publish(
                &"thread".parse().unwrap(),
                &Delivery {
                    item: id.parse().unwrap(),
                    received: SystemTime::now(),
                    has_attachments: Some(false),
                }
            ));
        }

        pub(crate) fn test_subscription(
            self: &Arc<Self>,
        ) -> impl Iterator<Item = (&'static str, Value)> + use<> {
            let (mut watch, gap) = Subscription::open(self.clone(), json!({"name":NAME})).unwrap();
            assert!(!gap);
            std::iter::from_fn(move || watch.next())
        }
    }

    #[test]
    fn fresh_watch_is_silent_and_replay_is_independent_per_consumer() {
        let events = Arc::new(Events::new());
        assert!(!events.watching());
        let publish = |item| events.test_publish(item);
        publish("old");
        let (mut first, gap) = Subscription::open(events.clone(), json!({"name":NAME})).unwrap();
        assert!(!gap);
        assert!(first.next().is_none());
        let cursor = first.active(false)["cursor"].clone();
        publish("A");
        let mut second = events.test_subscription();
        assert!(second.next().is_none());
        publish("B");
        let a = first.next().unwrap().1;
        assert_eq!(a["data"]["item_id"], "A");
        assert_eq!(a["data"].as_object().unwrap().len(), 5);
        let b = first.next().unwrap().1;
        assert_ne!(a["eventId"], b["eventId"]);
        assert_eq!(b, second.next().unwrap().1);
        drop(second);
        assert_eq!(events.subscribers(), 1);
        let (mut resumed, gap) =
            Subscription::open(events.clone(), json!({"name":NAME,"cursor":cursor})).unwrap();
        assert!(!gap);
        assert_eq!(a, resumed.next().unwrap().1);
        drop(resumed);
        let (mut resumed, gap) =
            Subscription::open(events.clone(), json!({"name":NAME,"cursor":a["cursor"]})).unwrap();
        assert!(!gap);
        assert_eq!(b, resumed.next().unwrap().1);
        assert!(resumed.next().is_none());
        drop(resumed);
        drop(first);
        assert!(events.watching());
        events
            .window
            .send_modify(|w| w.last_disconnect = Some(Instant::now() - GRACE));
        assert!(!events.watching());
        let (mut resumed, _) =
            Subscription::open(events.clone(), json!({"name":NAME,"cursor":b["cursor"]})).unwrap();
        assert!(resumed.next().is_none());
        assert_eq!(events.gaps(), 0);
    }

    #[test]
    fn restart_preserves_cursors_event_ids_age_and_recent_delivery_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || {
            Arc::new(
                Events::restore(EventJournal::at(tmp.path().join("events"), [2; 32]).unwrap())
                    .unwrap(),
            )
        };
        let events = open();
        let since = SystemTime::now() - RETENTION * 3;
        assert!(events.checkpoint(since, None));
        let (mut watch, _) = Subscription::open(events.clone(), json!({"name":NAME})).unwrap();
        let start = watch.active(false)["cursor"].clone();
        events.test_publish("first");
        let first = watch.next().unwrap().1;
        events.test_publish("second");
        let second = watch.next().unwrap().1;
        events.close();
        assert!(watch.next().is_none());

        let restored = open();
        let (mut replay, gap) =
            Subscription::open(restored.clone(), json!({"name":NAME,"cursor":start})).unwrap();
        assert!(!gap);
        assert_eq!(replay.next().unwrap().1, first);
        assert_eq!(replay.next().unwrap().1, second);
        assert!(replay.next().is_none());
        let (mut resumed, gap) = Subscription::open(
            restored.clone(),
            json!({"name":NAME,"cursor":first["cursor"]}),
        )
        .unwrap();
        assert!(!gap);
        assert_eq!(resumed.next().unwrap().1, second);
        assert!(resumed.next().is_none());
        let newest = restored.window.borrow().history.received_at.unwrap();
        assert_eq!(
            Timestamp::try_from(newest).unwrap().to_string(),
            second["data"]["received_at"]
        );
        assert!(restored.commit(|h| h.entries[0].0 = SystemTime::now() - RETENTION));
        restored.close();

        let later = open();
        let (mut resumed, gap) =
            Subscription::open(later.clone(), json!({"name":NAME,"cursor":start})).unwrap();
        assert!(gap);
        assert_eq!(resumed.next().unwrap().1, second);
        assert!(
            later
                .recovery()
                .arrivals
                .conversation(&"first".parse().unwrap())
                .is_some()
        );
        assert!(later.checkpoint(SystemTime::now(), Some(SystemTime::now())));
        assert_eq!(later.window.borrow().history.entries.len(), 1);
    }

    #[test]
    fn gaps_are_visible_on_restart_age_limit_and_slow_consumer_overrun() {
        let events = Arc::new(Events::new());
        let (mut watch, restarted) = Subscription::open(
            events.clone(),
            json!({"name":NAME,"cursor":"previous-instance"}),
        )
        .unwrap();
        assert!(restarted);
        let start = watch.active(true)["cursor"].clone();
        for _ in 0..=LIMIT {
            events.error();
        }
        let (method, notification) = watch.next().unwrap();
        assert_eq!(method, "active");
        assert_eq!(notification["truncated"], true);
        assert_eq!(watch.next().unwrap().0, "error");
        let (mut expired, gap) = Subscription::open(
            events.clone(),
            json!({"name":NAME,"cursor":start,"maxAgeMs":0}),
        )
        .unwrap();
        assert!(gap);
        assert!(expired.next().is_none());
        events.gap();
        assert_eq!(expired.next().unwrap().1["truncated"], true);
        events.revoke();
        events.close();
        assert_eq!(watch.next().unwrap().0, "terminated");
        assert!(!events.watching());
    }

    #[test]
    fn invalid_subscriptions_fail_before_any_stream_or_poll_is_started() {
        let events = Arc::new(Events::new());
        for params in [
            json!({"name":"missing"}),
            json!({"name":NAME,"arguments":{"unknown":true}}),
            json!({"name":NAME,"heartbeatMs":0}),
        ] {
            assert!(Subscription::open(events.clone(), params).is_err());
        }
        assert!(!events.watching());
    }

    #[test]
    fn quiet_mailbox_expires_history_and_a_closed_window_cannot_be_refilled() {
        let events = Arc::new(Events::new());
        let (mut subscription, _) =
            Subscription::open(events.clone(), json!({"name":NAME})).unwrap();
        let cursor = subscription.active(false)["cursor"].clone();
        events.error();
        events
            .window
            .send_modify(|w| w.history.entries[0].0 = SystemTime::now() - RETENTION);
        events.expire();
        assert!(events.window.borrow().history.entries.is_empty());
        assert_eq!(subscription.next().unwrap().1["truncated"], true);
        let (mut resumed, gap) =
            Subscription::open(events.clone(), json!({"name":NAME, "cursor":cursor})).unwrap();
        assert!(gap);
        assert!(resumed.next().is_none());
        events.close();
        events.error();
        assert!(events.window.borrow().history.entries.is_empty());
        assert!(Subscription::open(events.clone(), json!({"name":NAME})).is_err());
    }
}
