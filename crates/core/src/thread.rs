use crate::{Change, FolderId, InternetMessageId, ItemId};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Text(String),
    Html(String),
}

/// Only inert text crosses the reading-pane boundary. No URL or markup
/// here is a request to load an image, follow a link or fetch a preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadingText<'a> {
    Unique(&'a str),
    Normalized(&'a str),
    Preview(&'a str),
    Unavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageDetails {
    pub is_read: Option<bool>,
    pub is_draft: Option<bool>,
    pub from: Option<String>,
    pub reply_to: Option<Vec<Recipient>>,
    pub to: Option<Vec<Recipient>>,
    pub cc: Option<Vec<Recipient>>,
    pub attachments: Option<Vec<Attachment>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipient {
    pub name: Option<String>,
    pub address: Option<String>,
}

impl std::fmt::Display for Recipient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.name, &self.address) {
            (Some(n), Some(a)) if n != a => write!(f, "{n} <{a}>"),
            (name, addr) => f.write_str(addr.as_deref().or(name.as_deref()).unwrap_or_default()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub id: Option<crate::AttachmentId>,
    pub content_type: Option<String>,
    pub name: String,
    pub size: Option<u64>,
    pub inline: bool,
}

impl MessageDetails {
    fn merge(&mut self, update: Self) {
        self.is_read = update.is_read.or(self.is_read);
        self.is_draft = update.is_draft.or(self.is_draft);
        for (old, new) in [
            (&mut self.reply_to, update.reply_to),
            (&mut self.to, update.to),
            (&mut self.cc, update.cc),
        ] {
            if new.is_some() {
                *old = new;
            }
        }
        if update.from.is_some() {
            self.from = update.from;
        }
        if update.attachments.is_some() {
            self.attachments = update.attachments;
        }
    }
}

#[derive(Debug, Clone)]
pub struct ItemUpdate {
    pub id: ItemId,
    pub folder: Option<FolderId>,
    pub details: MessageDetails,
    pub sender: Option<String>,
    pub received_at: Option<SystemTime>,
    pub preview: Option<String>,
    pub unique_body: Change<Body>,
    pub normalized_body: Change<Body>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: ItemId,
    pub folder: Option<FolderId>,
    pub details: MessageDetails,
    pub sender: Option<String>,
    pub received_at: Option<SystemTime>,
    pub preview: Option<String>,
    unique_body: Option<Body>,
    normalized_body: Option<Body>,
}

impl Item {
    pub fn unique_body(&self) -> Option<&Body> {
        self.unique_body.as_ref()
    }
    pub fn normalized_body(&self) -> Option<&Body> {
        self.normalized_body.as_ref()
    }
    /// The provider may include quoted history in the normalized version.
    /// Offer it only when it adds a distinct, inert representation.
    pub fn alternate_text(&self) -> Option<&str> {
        match (self.reading_text(), &self.normalized_body) {
            (ReadingText::Unique(unique), Some(Body::Text(text)))
                if !text.trim().is_empty() && text.trim() != unique.trim() =>
            {
                Some(text)
            }
            _ => None,
        }
    }

    pub fn reading_text(&self) -> ReadingText<'_> {
        match (&self.unique_body, &self.normalized_body, &self.preview) {
            (Some(Body::Text(text)), _, _) if !text.trim().is_empty() => ReadingText::Unique(text),
            (_, Some(Body::Text(text)), _) if !text.trim().is_empty() => {
                ReadingText::Normalized(text)
            }
            (_, _, Some(text)) if !text.trim().is_empty() => ReadingText::Preview(text),
            _ => ReadingText::Unavailable,
        }
    }
}

/// A node can describe multiple mailbox copies of the same Internet message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationNode {
    pub message: InternetMessageId,
    pub parent: Option<InternetMessageId>,
    pub root: Option<bool>,
    pub items: Vec<ItemId>,
}

#[derive(Debug, Clone, Default)]
pub struct Thread {
    nodes: Vec<ConversationNode>,
    pub sync_state: Option<String>,
    pub unsupported: usize,
    pub truncated: bool,
    items: Vec<Item>,
    failed: Vec<ItemId>,
}

impl Thread {
    pub fn nodes(&self) -> &[ConversationNode] {
        &self.nodes
    }

    pub fn merge_node(&mut self, node: ConversationNode) {
        if let Some(old) = self.nodes.iter_mut().find(|n| n.message == node.message) {
            if node.parent.is_some() {
                old.parent = node.parent;
            }
            if node.root.is_some() {
                old.root = node.root;
            }
            for id in node.items {
                if !old.items.contains(&id) {
                    old.items.push(id);
                }
            }
        } else {
            self.nodes.push(node);
        }
    }

    pub fn parent_item(&self, id: &ItemId) -> Option<&Item> {
        let node = self.nodes.iter().find(|n| n.items.contains(id))?;
        let parent = node.parent.as_ref()?;
        if parent == &node.message || node.root == Some(true) {
            return None;
        }
        let copies = &self.nodes.iter().find(|n| &n.message == parent)?.items;
        self.items.iter().find(|i| copies.contains(&i.id))
    }

    pub(crate) fn order_by_delivery(&mut self) {
        if self.items.iter().all(|i| i.received_at.is_some()) {
            self.items.sort_by_key(|i| std::cmp::Reverse(i.received_at));
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn failed(&self) -> &[ItemId] {
        &self.failed
    }

    pub(crate) fn withhold(&mut self, ids: &[ItemId]) {
        self.items.retain(|item| !ids.contains(&item.id));
        self.failed.retain(|id| !ids.contains(id));
    }

    /// Keep earlier content on an item error. A successful retry clears only
    /// that item's failure, even if the response also contains other failures.
    pub fn merge(&mut self, batch: impl IntoIterator<Item = Result<ItemUpdate, ItemId>>) {
        for result in batch {
            match result {
                Err(id) => {
                    if !self.failed.contains(&id) {
                        self.failed.push(id);
                    }
                }
                Ok(update) => {
                    self.failed.retain(|id| id != &update.id);
                    let item = match self.items.iter_mut().find(|item| item.id == update.id) {
                        Some(item) => item,
                        None => self.items.push_mut(Item {
                            id: update.id,
                            folder: None,
                            details: MessageDetails::default(),
                            sender: None,
                            received_at: None,
                            preview: None,
                            unique_body: None,
                            normalized_body: None,
                        }),
                    };
                    item.details.merge(update.details);
                    if let Some(folder) = update.folder {
                        item.folder = Some(folder);
                    }
                    if let Some(time) = update.received_at {
                        item.received_at = Some(time);
                    }
                    if let Some(sender) = update.sender {
                        item.sender = Some(sender);
                    }
                    if let Some(preview) = update.preview {
                        item.preview = Some(preview);
                    }
                    update.unique_body.apply(&mut item.unique_body);
                    update.normalized_body.apply(&mut item.normalized_body);
                }
            }
        }
    }
}
