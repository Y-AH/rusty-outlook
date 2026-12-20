use crate::{Change, FolderId, InternetMessageId, ItemId};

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

#[derive(Debug, Clone)]
pub struct ItemUpdate {
    pub id: ItemId,
    pub folder: Option<FolderId>,
    pub sender: Option<String>,
    pub preview: Option<String>,
    pub unique_body: Change<Body>,
    pub normalized_body: Change<Body>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: ItemId,
    pub folder: Option<FolderId>,
    pub sender: Option<String>,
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
                            sender: None,
                            preview: None,
                            unique_body: None,
                            normalized_body: None,
                        }),
                    };
                    if let Some(folder) = update.folder {
                        item.folder = Some(folder);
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
