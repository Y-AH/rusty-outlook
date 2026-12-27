//! SEP-3415 push delivery. One bounded window per enabled mailbox. A stream
//! retains a position, never a private queue of mail or a lock across I/O.
use axum::response::{IntoResponse, Response, Sse, sse::Event};
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;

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

enum Occurrence {
    Arrival { timestamp: String, data: Value },
    Gap,
    Error,
}

struct Window {
    // Cursors from a different app run, account, or key have no meaning here.
    epoch: String,
    head: u64,
    entries: VecDeque<(Instant, Occurrence)>,
    subscribers: usize,
    last_disconnect: Option<Instant>,
    gaps: usize,
    closed: bool,
}

impl Window {
    fn append(&mut self, event: Occurrence) {
        if self.closed {
            return;
        }
        if matches!(event, Occurrence::Gap) {
            self.gaps += 1;
        }
        self.head += 1;
        self.entries.push_back((Instant::now(), event));
        if self.entries.len() > LIMIT {
            self.entries.pop_front();
        }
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
            .take_while(|(t, _)| t.elapsed() < max_age.min(RETENTION))
            .count();
        let floor = self.head - available as u64;
        (position.max(floor), position < floor)
    }
}

pub(crate) struct Events {
    window: watch::Sender<Window>,
    pub(super) sockets: AtomicUsize,
}

impl Events {
    pub(crate) fn new() -> Self {
        Self {
            window: watch::Sender::new(Window {
                epoch: format!("{:x}-", Timestamp::now().as_nanosecond()),
                head: 0,
                entries: VecDeque::new(),
                subscribers: 0,
                last_disconnect: None,
                gaps: 0,
                closed: false,
            }),
            sockets: AtomicUsize::new(0),
        }
    }

    pub(crate) fn subscribers(&self) -> usize {
        self.window.borrow().subscribers
    }
    pub(crate) fn gaps(&self) -> usize {
        self.window.borrow().gaps
    }
    pub(crate) fn connections(&self) -> usize {
        self.sockets.load(Ordering::Relaxed)
    }
    pub(crate) fn watching(&self) -> bool {
        let w = self.window.borrow();
        !w.closed && (w.subscribers > 0 || w.last_disconnect.is_some_and(|t| t.elapsed() < GRACE))
    }

    // Release IDs on quiet mailboxes too. Wake a slow consumer only if its
    // position may now be stale.
    pub(super) fn expire(&self) {
        self.window.send_if_modified(|w| {
            let previous = w.entries.len();
            while w
                .entries
                .front()
                .is_some_and(|(t, _)| t.elapsed() >= RETENTION)
            {
                w.entries.pop_front();
            }
            previous != w.entries.len()
        });
    }

    pub(crate) fn publish(&self, data: Value) {
        // Keep any future mail fields out of unsolicited notifications.
        let (Some(item), Some(thread), Some(received)) = (
            data["item_id"].as_str(),
            data["conversation_id"].as_str(),
            data["received_at"].as_str(),
        ) else {
            self.gap();
            return;
        };
        let mut safe = json!({"item_id":item,"conversation_id":thread,"received_at":received,"folder":"inbox"});
        if let Some(has) = data["has_attachments"].as_bool() {
            safe["has_attachments"] = json!(has);
        }
        self.window.send_modify(|w| {
            w.append(Occurrence::Arrival {
                timestamp: Timestamp::now().to_string(),
                data: safe,
            })
        });
    }

    pub(crate) fn gap(&self) {
        self.window.send_modify(|w| w.append(Occurrence::Gap));
    }
    pub(crate) fn error(&self) {
        self.window.send_modify(|w| w.append(Occurrence::Error));
    }

    pub(super) fn close(&self) {
        self.window.send_modify(|w| {
            w.closed = true;
            w.entries.clear();
        });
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
            if w.closed {
                start = Err((-32024, "Access revoked"));
                return;
            }
            if w.subscribers >= 16 {
                return;
            }
            if w.last_disconnect
                .take()
                .is_some_and(|t| t.elapsed() >= GRACE)
            {
                w.append(Occurrence::Gap);
            }
            w.subscribers += 1;
            start = Ok(w.resume(p.cursor.as_deref(), max_age));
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
        json!({"cursor":self.events.window.borrow().cursor(self.position),"truncated":truncated,
            "heartbeatMs":self.heartbeat.as_millis()})
    }

    fn next(&mut self) -> Option<(&'static str, Value)> {
        let w = self.events.window.borrow();
        if w.closed {
            return Some((
                "terminated",
                json!({"error":{"code":-32024,"message":"Access revoked"}}),
            ));
        }
        let floor = w.head - w.entries.len() as u64;
        if self.position < floor {
            self.position = floor;
            drop(w);
            return Some(("active", self.active(true)));
        }
        let (created, event) = w.entries.get((self.position - floor) as usize)?;
        self.position += 1;
        let cursor = w.cursor(self.position);
        Some(match event {
            Occurrence::Arrival { timestamp, data } if created.elapsed() < RETENTION => (
                "event",
                json!({"eventId":cursor,"name":NAME,"timestamp":timestamp,"data":data,"cursor":cursor}),
            ),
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
            let (kind, mut params) = match first.take().or_else(|| sub.next()) {
                Some(next) => next,
                None => {
                    if tokio::time::timeout_at(deadline, wake.changed()).await.is_ok() {
                        continue;
                    }
                    ("heartbeat", json!({"cursor": sub.events.window.borrow().cursor(sub.position)}))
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
        let publish = |item| {
            events.publish(json!({
                "item_id":item, "conversation_id":"thread", "received_at":"2026-11-10T00:00:00Z",
                "subject":"private","body":"private","has_attachments":false
            }))
        };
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
        assert!(!a.to_string().contains("private"));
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
        assert_eq!(resumed.next().unwrap().1["truncated"], true);
        assert_eq!(events.gaps(), 1);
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
            .send_modify(|w| w.entries[0].0 = Instant::now() - RETENTION);
        events.expire();
        assert!(events.window.borrow().entries.is_empty());
        assert_eq!(subscription.next().unwrap().1["truncated"], true);
        let (mut resumed, gap) =
            Subscription::open(events.clone(), json!({"name":NAME, "cursor":cursor})).unwrap();
        assert!(gap);
        assert!(resumed.next().is_none());
        events.close();
        events.error();
        assert!(events.window.borrow().entries.is_empty());
        assert!(Subscription::open(events.clone(), json!({"name":NAME})).is_err());
    }
}
