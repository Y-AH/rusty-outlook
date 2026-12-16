use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use crate::{AccountId, Change, ConversationId, FolderId, MailboxId, Thread, UnreadCounts};

#[derive(Debug)]
pub struct FolderUpdate {
    pub id: FolderId,
    pub name: Option<String>,
    pub parent: Change<FolderId>,
    pub unread: Option<u32>,
}

/// A complete row in one folder's server order. A thread can have different
/// summaries in two folders.
#[derive(Debug, PartialEq, Eq)]
pub struct Conversation {
    pub id: ConversationId,
    pub subject: String,
    pub sender: String,
    pub received_at: SystemTime,
    pub preview: String,
    pub unread: UnreadCounts,
    pub has_attachments: bool,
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

#[derive(Debug)]
pub struct Folder {
    pub id: FolderId,
    pub name: Option<String>,
    pub parent: Option<FolderId>,
    pub unread: Option<u32>,
    rows: Vec<Conversation>,
    indices: HashMap<ConversationId, usize>,
    next: Option<Position>,
    last_offset: Option<u32>,
    visited_keys: HashSet<String>,
}

impl Folder {
    pub fn rows(&self) -> &[Conversation] {
        &self.rows
    }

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

    fn advance(&mut self, current: &Position, next: Option<Position>) -> PageOutcome {
        match current {
            Position::Offset(offset) => self.last_offset = Some(*offset),
            Position::InstanceKey(key) => {
                self.visited_keys.insert(key.clone());
            }
        }
        let stalled = match &next {
            Some(Position::Offset(offset)) => self.last_offset.is_some_and(|last| *offset <= last),
            Some(Position::InstanceKey(key)) => self.visited_keys.contains(key),
            None => false,
        };
        if stalled {
            self.next = None;
            PageOutcome::Stalled
        } else {
            self.next = next;
            PageOutcome::Applied
        }
    }
}

/// In-memory state for one account's mailbox. Each folder has one unfiltered
/// list in provider order. Selection never changes the unread counts.
pub struct Mailbox {
    account: AccountId,
    id: MailboxId,
    folders: Vec<Folder>,
    active: Option<usize>,
    generation: u64,
    threads: HashMap<ConversationId, Thread>,
}

impl Mailbox {
    pub fn new(account: AccountId, id: MailboxId) -> Self {
        Self {
            account,
            id,
            folders: Vec::new(),
            active: None,
            generation: 0,
            threads: HashMap::new(),
        }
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
                rows: Vec::new(),
                indices: HashMap::new(),
                next: Some(Position::Offset(0)),
                last_offset: None,
                visited_keys: HashSet::new(),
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
            position: folder.next.clone()?,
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
            || folder.next.as_ref() != Some(&request.position)
        {
            return PageOutcome::Stale;
        }
        folder.append(rows);
        folder.advance(&request.position, next)
    }

    pub fn thread(&self, id: &ConversationId) -> Option<&Thread> {
        self.threads.get(id)
    }

    pub fn thread_mut(&mut self, id: ConversationId) -> &mut Thread {
        self.threads.entry(id).or_default()
    }
}
