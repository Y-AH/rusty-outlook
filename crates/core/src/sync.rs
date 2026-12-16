//! Provider-independent read results. Callers publish only after committing.
use crate::{Conversation, ItemId, ItemUpdate, Position, Thread};

pub struct Page {
    pub rows: Vec<Conversation>,
    pub next: Option<Position>,
}

#[derive(Default)]
pub struct Messages {
    pub nodes: Vec<crate::ConversationNode>,
    pub failed: Vec<ItemId>,
    pub sync_state: Option<String>,
    pub items: Vec<ItemUpdate>,
    pub unsupported: usize,
    pub truncated: bool,
}

impl Thread {
    pub fn apply(&mut self, messages: Messages) {
        for node in messages.nodes {
            self.merge_node(node);
        }
        self.truncated = messages.truncated;
        self.unsupported = messages.unsupported;
        self.merge(
            messages
                .items
                .into_iter()
                .map(Ok)
                .chain(messages.failed.into_iter().map(Err)),
        );
        // A partial refresh must still be retryable from the previous checkpoint.
        if self.failed().is_empty() && !self.truncated {
            self.sync_state = messages.sync_state;
        }
    }
    pub fn cached_bodies(&self) -> Vec<ItemId> {
        self.items()
            .iter()
            .filter(|i| i.unique_body().is_some() || i.normalized_body().is_some())
            .map(|i| i.id.clone())
            .collect()
    }
}
