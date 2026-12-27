use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use crate::{
    AccountId, Change, ConversationId, FolderId, MailboxId, ReadingText, Thread, UnreadCounts,
};

#[derive(Debug, Clone)]
pub struct FolderUpdate {
    pub id: FolderId,
    pub name: Option<String>,
    pub parent: Change<FolderId>,
    pub unread: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlagStatus {
    #[default]
    NotFlagged,
    Flagged,
    Complete,
}

/// A complete row in one folder's server order. A thread can have different
/// summaries in two folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub id: ConversationId,
    pub subject: String,
    pub sender: String,
    pub received_at: SystemTime,
    pub preview: String,
    pub unread: UnreadCounts,
    pub has_attachments: bool,
    pub flag: FlagStatus,
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Position {
    Offset(u32),
    InstanceKey(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    account: AccountId,
    mailbox: MailboxId,
    folder: FolderId,
    generation: u64,
    position: Position,
}

impl PageRequest {
    pub fn folder(&self) -> &FolderId {
        &self.folder
    }

    pub fn position(&self) -> &Position {
        &self.position
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum PageOutcome {
    Applied,
    Stale,
    Stalled,
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub id: FolderId,
    pub name: Option<String>,
    pub parent: Option<FolderId>,
    pub unread: Option<u32>,
    view: Arc<FolderView>,
}

#[derive(Debug, Clone, Default)]
struct FolderView {
    rows: Vec<Conversation>,
    indices: HashMap<ConversationId, usize>,
    checkpoint: Checkpoint,
}

/// Scoped to one ordered folder view. Keep the traversal history across restart.
#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub next: Option<Position>,
    pub last_offset: Option<u32>,
    pub visited_keys: HashSet<String>,
}

impl Default for Checkpoint {
    fn default() -> Self {
        Self {
            next: Some(Position::Offset(0)),
            last_offset: None,
            visited_keys: HashSet::new(),
        }
    }
}

impl Checkpoint {
    pub fn valid(&self) -> bool {
        !self.visited_keys.iter().any(|key| key.trim().is_empty())
            && match &self.next {
                Some(Position::Offset(offset)) => {
                    self.last_offset.is_none_or(|last| *offset > last)
                }
                Some(Position::InstanceKey(key)) => {
                    !key.trim().is_empty() && !self.visited_keys.contains(key)
                }
                None => true,
            }
    }
}

impl Folder {
    pub fn rows(&self) -> &[Conversation] {
        &self.view.rows
    }

    pub fn checkpoint(&self) -> &Checkpoint {
        &self.view.checkpoint
    }

    pub fn index_of(&self, id: &ConversationId) -> Option<usize> {
        self.view.indices.get(id).copied()
    }
}

impl FolderView {
    fn append(&mut self, rows: impl IntoIterator<Item = Conversation>) {
        for row in rows {
            if let Some(index) = self.indices.get(&row.id) {
                self.rows[*index] = row;
            } else {
                self.indices.insert(row.id.clone(), self.rows.len());
                self.rows.push(row);
            }
        }
    }
}

impl Checkpoint {
    fn advance(&mut self, current: &Position, next: Option<Position>) -> PageOutcome {
        match current {
            Position::Offset(offset) => self.last_offset = Some(*offset),
            Position::InstanceKey(key) => {
                self.visited_keys.insert(key.clone());
            }
        }
        self.next = next;
        if !self.valid() {
            self.next = None;
            PageOutcome::Stalled
        } else {
            PageOutcome::Applied
        }
    }
}

/// In-memory state for one account's mailbox. Each folder has one unfiltered
/// list in provider order. Selection never changes the unread counts.
#[derive(Clone)]
pub struct Mailbox {
    pub synced_at: Option<SystemTime>,
    account: AccountId,
    id: MailboxId,
    folders: Vec<Folder>,
    active: Option<usize>,
    generation: u64,
    threads: HashMap<ConversationId, Arc<Thread>>,
}

impl Mailbox {
    pub fn new(account: AccountId, id: MailboxId) -> Self {
        Self {
            synced_at: None,
            account,
            id,
            folders: Vec::new(),
            active: None,
            generation: 0,
            threads: HashMap::new(),
        }
    }

    pub fn account(&self) -> &AccountId {
        &self.account
    }
    pub fn id(&self) -> &MailboxId {
        &self.id
    }
    pub fn threads(&self) -> impl Iterator<Item = (&ConversationId, &Thread)> {
        self.threads.iter().map(|(id, t)| (id, t.as_ref()))
    }

    /// Restore a committed view without replaying pages. Invalid checkpoints
    /// keep their rows and require a replacement first page.
    pub fn restore_view(
        &mut self,
        id: &FolderId,
        rows: Vec<Conversation>,
        checkpoint: Checkpoint,
    ) -> bool {
        let Some(folder) = self.folders.iter_mut().find(|f| &f.id == id) else {
            return false;
        };
        let mut view = FolderView::default();
        view.append(rows);
        let valid = checkpoint.valid()
            && (view.rows.is_empty() || checkpoint.next != Some(Position::Offset(0)));
        if valid {
            view.checkpoint = checkpoint;
        }
        folder.view = Arc::new(view);
        self.generation += 1;
        valid
    }

    /// Call only when a replacement page is ready. This invalidates outstanding continuations.
    pub fn replace_page(&mut self, rows: Vec<Conversation>, next: Option<Position>) -> PageOutcome {
        let Some(index) = self.active else {
            return PageOutcome::Stale;
        };
        let folder = &mut self.folders[index];
        self.generation += 1;
        let mut view = FolderView::default();
        view.append(rows);
        let outcome = view.checkpoint.advance(&Position::Offset(0), next);
        folder.view = Arc::new(view);
        outcome
    }

    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }

    pub fn folder(&self, id: &FolderId) -> Option<&Folder> {
        self.folders.iter().find(|folder| &folder.id == id)
    }

    pub fn merge_folder(&mut self, update: FolderUpdate) {
        let folder = match self
            .folders
            .iter_mut()
            .find(|folder| folder.id == update.id)
        {
            Some(folder) => folder,
            None => self.folders.push_mut(Folder {
                id: update.id,
                name: None,
                parent: None,
                unread: None,
                view: Arc::default(),
            }),
        };
        if let Some(name) = update.name {
            folder.name = Some(name);
        }
        update.parent.apply(&mut folder.parent);
        if let Some(unread) = update.unread {
            folder.unread = Some(unread);
        }
    }

    pub fn select_folder(&mut self, id: &FolderId) -> bool {
        let Some(index) = self.folders.iter().position(|folder| &folder.id == id) else {
            return false;
        };
        if self.active != Some(index) {
            self.generation += 1;
            self.active = Some(index);
        }
        true
    }

    pub fn active_folder(&self) -> Option<&Folder> {
        self.active.map(|index| &self.folders[index])
    }

    pub fn next_page(&self) -> Option<PageRequest> {
        let folder = self.active_folder()?;
        Some(PageRequest {
            account: self.account.clone(),
            mailbox: self.id.clone(),
            folder: folder.id.clone(),
            generation: self.generation,
            position: folder.checkpoint().next.clone()?,
        })
    }

    /// Bind the reply to the exact request, including switches away and back.
    /// Accept the rows once even when the continuation would loop.
    pub fn merge_page(
        &mut self,
        request: &PageRequest,
        rows: impl IntoIterator<Item = Conversation>,
        next: Option<Position>,
    ) -> PageOutcome {
        let Some(index) = self.active else {
            return PageOutcome::Stale;
        };
        let folder = &mut self.folders[index];
        if request.account != self.account
            || request.mailbox != self.id
            || request.folder != folder.id
            || request.generation != self.generation
            || folder.checkpoint().next.as_ref() != Some(&request.position)
        {
            return PageOutcome::Stale;
        }
        let view = Arc::make_mut(&mut folder.view);
        view.append(rows);
        view.checkpoint.advance(&request.position, next)
    }

    /// A move can change message identifiers. Never reuse old item mappings
    /// or a conversation checkpoint to guess the new destination state.
    pub fn invalidate_thread(&mut self, id: &ConversationId) {
        self.threads.remove(id);
    }

    pub fn thread(&self, id: &ConversationId) -> Option<&Thread> {
        self.threads.get(id).map(Arc::as_ref)
    }

    /// Local conversation search across a folder summary and its retained
    /// messages. Normalize the needles to lowercase once before scanning rows.
    pub fn matches_search(&self, row: &Conversation, query: &str, from: &str) -> bool {
        let items = self.thread(&row.id).map(Thread::items).unwrap_or_default();
        let sender = |needle: &str| {
            row.sender.to_lowercase().contains(needle)
                || items.iter().any(|item| {
                    [&item.sender, &item.details.from]
                        .into_iter()
                        .flatten()
                        .any(|s| s.to_lowercase().contains(needle))
                })
        };
        if !from.is_empty() && !sender(from) {
            return false;
        }
        let contains = |s: &str| s.to_lowercase().contains(query);
        query.is_empty()
            || sender(query)
            || contains(&row.subject)
            || contains(&row.preview)
            || items.iter().any(|item| {
                item.details
                    .attachments
                    .iter()
                    .flatten()
                    .any(|a| contains(&a.name))
                    || match item.reading_text() {
                        ReadingText::Unique(s)
                        | ReadingText::Normalized(s)
                        | ReadingText::Preview(s) => contains(s),
                        ReadingText::Unavailable => false,
                    }
            })
    }

    pub fn thread_mut(&mut self, id: ConversationId) -> &mut Thread {
        Arc::make_mut(self.threads.entry(id).or_default())
    }
}

impl Mailbox {
    /// Folder index and depth in navigation order. Unknown parents are
    /// top-level until a hierarchy arrives. Break cycles without losing nodes.
    pub fn folder_tree(&self) -> Vec<(usize, usize)> {
        let indices: HashMap<_, _> = self
            .folders
            .iter()
            .enumerate()
            .map(|(i, f)| (&f.id, i))
            .collect();
        let mut children = vec![Vec::new(); self.folders.len()];
        let mut roots = Vec::new();
        for (i, f) in self.folders.iter().enumerate() {
            if let Some(&parent) = f.parent.as_ref().and_then(|p| indices.get(p)) {
                children[parent].push(i);
            } else {
                roots.push(i);
            }
        }
        let mut order = Vec::new();
        let mut seen = HashSet::new();
        for i in roots.into_iter().chain(0..self.folders.len()) {
            let mut stack = vec![(i, 0)];
            while let Some((index, depth)) = stack.pop() {
                if !seen.insert(index) {
                    continue;
                }
                order.push((index, depth));
                stack.extend(
                    children[index]
                        .iter()
                        .rev()
                        .map(|&child| (child, depth + 1)),
                );
            }
        }
        order
    }
}
