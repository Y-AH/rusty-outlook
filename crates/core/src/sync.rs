//! Provider-independent read results. Callers publish only after committing.
use crate::{Conversation, ItemId, ItemUpdate, Position, ReadingText, Thread};

pub struct Page {
    pub rows: Vec<Conversation>,
    pub next: Option<Position>,
}

#[derive(Default)]
pub struct Messages {
    pub nodes: Vec<crate::ConversationNode>,
    pub failed: Vec<ItemId>,
    pub withheld: Vec<ItemId>,
    pub reset_sync: bool,
    pub sync_state: Option<String>,
    pub items: Vec<ItemUpdate>,
    pub unsupported: usize,
    pub truncated: bool,
}

impl Thread {
    pub fn apply(&mut self, mut messages: Messages) {
        for node in messages.nodes.drain(..) {
            self.merge_node(node);
        }
        if messages.reset_sync {
            self.sync_state = None;
        }
        self.truncated = false;
        self.unsupported = 0;
        let next = messages.sync_state.take();
        self.apply_items(messages);
        // A partial refresh must still be retryable from the previous checkpoint.
        if self.failed().is_empty() && !self.truncated && self.unsupported == 0 {
            self.sync_state = next;
        }
    }

    /// An individual repair has no authority to replace a thread checkpoint
    /// or clear warnings about the rest of the conversation.
    pub fn apply_items(&mut self, messages: Messages) {
        self.truncated |= messages.truncated;
        self.unsupported += messages.unsupported;
        self.merge(
            messages
                .items
                .into_iter()
                .map(Ok)
                .chain(messages.failed.into_iter().map(Err)),
        );
        self.withhold(&messages.withheld);
        self.order_by_delivery();
    }
    pub fn cached_bodies(&self) -> Vec<ItemId> {
        self.items()
            .iter()
            .filter(|i| {
                matches!(
                    i.reading_text(),
                    ReadingText::Unique(_) | ReadingText::Normalized(_)
                )
            })
            .map(|i| i.id.clone())
            .collect()
    }
}
