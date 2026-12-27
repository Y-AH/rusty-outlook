//! Mailbox rules shared by the desktop client and offline tests.

pub mod arrivals;
pub mod calendar;
pub mod compose;
mod id;
mod mailbox;
mod sync;
mod thread;
pub use sync::{Messages, Page};

pub use id::{
    AccountId, AttachmentId, ConversationId, FolderId, InternetMessageId, ItemId, MailboxId,
};
pub use mailbox::{
    Checkpoint, Conversation, FlagStatus, Folder, FolderUpdate, Mailbox, PageOutcome, PageRequest,
    Position,
};
pub use thread::{
    Attachment, Body, ConversationNode, Item, ItemUpdate, MessageDetails, ReadingText, Recipient,
    Thread,
};

/// An omitted field in a partial response leaves earlier data intact.
#[derive(Debug, Clone, Default)]
pub enum Change<T> {
    #[default]
    Omitted,
    Set(T),
    Remove,
}

impl<T> Change<T> {
    fn apply(self, field: &mut Option<T>) {
        match self {
            Self::Omitted => {}
            Self::Set(value) => *field = Some(value),
            Self::Remove => *field = None,
        }
    }
}

/// Unread messages in one conversation, as seen from a single folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnreadCounts {
    pub in_folder: u32,
    pub global: u32,
}

impl UnreadCounts {
    pub fn is_unread_in_folder(self) -> bool {
        self.in_folder > 0
    }
}

#[cfg(test)]
mod tests {
    use super::UnreadCounts;

    #[test]
    fn unread_elsewhere_does_not_highlight_a_read_inbox_row() {
        let counts = UnreadCounts {
            in_folder: 0,
            global: 2,
        };

        assert!(!counts.is_unread_in_folder());
    }

    #[test]
    fn unread_in_the_folder_highlights_the_row() {
        let counts = UnreadCounts {
            in_folder: 1,
            global: 3,
        };

        assert!(counts.is_unread_in_folder());
    }
}
