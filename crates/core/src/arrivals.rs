//! Inbox delivery is per item. Unread flags and thread-list position can
//! both change independently of an arrival.
use crate::{ConversationId, ItemId};
use std::{
    collections::VecDeque,
    time::{Duration, Instant, SystemTime},
};

pub struct Delivery {
    pub item: ItemId,
    pub received: SystemTime,
    pub has_attachments: Option<bool>,
}

#[derive(Default)]
pub struct Deliveries {
    pub items: Vec<Delivery>,
    pub incomplete: bool,
}

/// Keep enough references for clients to open items from the replay window
/// even if the desktop has not opened the Inbox. Never retain message bodies.
#[derive(Default)]
pub struct Arrivals {
    recent: VecDeque<Receipt>,
    evicted_through: Option<SystemTime>,
}

struct Receipt {
    item: ItemId,
    conversation: ConversationId,
    subject: String,
    observed: Instant,
    received: SystemTime,
}

impl Arrivals {
    pub fn after_eviction(evicted_through: Option<SystemTime>) -> Self {
        Self {
            evicted_through,
            ..Self::default()
        }
    }

    /// Keep identifiers in the unscanned interval across a long disconnect.
    /// Never move the coverage floor just because wall time elapsed.
    pub fn expire(&mut self, now: Instant, since: Option<SystemTime>) {
        while let Some(receipt) = self.recent.front() {
            if now.duration_since(receipt.observed) < Duration::from_secs(3600)
                || since.is_some_and(|floor| receipt.received >= floor)
            {
                break;
            }
            self.recent.pop_front();
        }
    }

    fn evict(&mut self) {
        if let Some(old) = self.recent.pop_front() {
            self.evicted_through = self.evicted_through.max(Some(old.received));
        }
    }

    /// Once a burst exceeds the window, repeating the full overlapping
    /// interval would re-emit evicted IDs and evict the remaining IDs too.
    /// A shorter interval requires a gap signal to consumers.
    pub fn earliest_scan(&self) -> Option<SystemTime> {
        self.evicted_through
            .and_then(|t| t.checked_add(Duration::from_nanos(1)))
    }

    pub fn conversation(&self, item: &ItemId) -> Option<&ConversationId> {
        self.recent
            .iter()
            .rev()
            .find(|r| &r.item == item)
            .map(|r| &r.conversation)
    }

    pub fn subject(&self, conversation: &ConversationId) -> Option<&str> {
        self.recent
            .iter()
            .rev()
            .find(|r| &r.conversation == conversation)
            .map(|r| r.subject.as_str())
    }

    /// An old item moved into the Inbox may have a fresh ID. Require its
    /// actual receipt time to be within the observation interval as well.
    pub fn record(
        &mut self,
        conversation: &ConversationId,
        subject: &str,
        delivery: &Delivery,
        since: SystemTime,
    ) -> bool {
        if delivery.received < since || self.conversation(&delivery.item).is_some() {
            return false;
        }
        if self.recent.len() == 1000 {
            self.evict();
        }
        self.recent.push_back(Receipt {
            item: delivery.item.clone(),
            conversation: conversation.clone(),
            subject: subject.chars().take(1024).collect(),
            observed: Instant::now(),
            received: delivery.received,
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrivals_beyond_window_capacity_do_not_repeat_on_the_next_scan() {
        let mut log = Arrivals::default();
        let received = SystemTime::UNIX_EPOCH;
        let thread = "many".parse().unwrap();
        let delivery = |n: usize| Delivery {
            item: n.to_string().parse().unwrap(),
            received,
            has_attachments: None,
        };
        for n in 0..1001 {
            assert!(log.record(&thread, "", &delivery(n), received));
        }
        let since = log.earliest_scan().unwrap();
        assert!(since > received);
        for n in 0..1001 {
            assert!(!log.record(&thread, "", &delivery(n), since));
        }
    }

    #[test]
    fn each_new_item_arrives_once_even_for_simultaneous_replies_and_overlapping_pages() {
        let mut log = Arrivals::default();
        let message = |id: &str, second| Delivery {
            item: id.parse().unwrap(),
            received: SystemTime::UNIX_EPOCH + Duration::from_secs(second),
            has_attachments: None,
        };
        let since = message("start", 5).received;
        let thread = "A".parse().unwrap();
        assert!(!log.record(&thread, "", &message("M1", 1), since));
        for id in ["M2", "m2"] {
            let reply = message(id, 8);
            assert!(log.record(&thread, "Reply", &reply, since));
            assert!(!log.record(&thread, "Read", &reply, since));
            assert_eq!(log.conversation(&reply.item), Some(&thread));
        }
        assert_eq!(log.subject(&thread), Some("Reply"));
        assert!(log.record(&"B".parse().unwrap(), "", &message("M3", 10), since));
        assert!(!log.record(&thread, "", &message("moved", 1), since));
        let after = Instant::now();
        log.expire(after + Duration::from_secs(61), None);
        assert_eq!(log.subject(&thread), Some("Reply"));
        log.expire(after + Duration::from_secs(3600), Some(since));
        assert!(!log.record(&thread, "", &message("M2", 8), since));
        assert_eq!(log.earliest_scan(), None);
        log.expire(after + Duration::from_secs(3600), None);
        assert_eq!(log.subject(&thread), None);
    }
}
