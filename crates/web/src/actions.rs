//! Typed writes for the currently verified primary mailbox.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderRole {
    Inbox,
    Archive,
    Deleted,
    Sent,
    Custom,
    Other,
}

impl FolderRole {
    pub fn destination(self) -> bool {
        matches!(
            self,
            Self::Inbox | Self::Archive | Self::Deleted | Self::Custom
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveConversation {
    pub conversation: ConversationId,
    pub destination: FolderId,
    pub role: FolderRole,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadScope {
    Message(ItemId),
    ConversationInFolder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetRead {
    pub conversation: ConversationId,
    pub scope: ReadScope,
    pub read: bool,
}

impl SetRead {
    pub fn confirmed(&self, mail: &Mailbox) -> bool {
        let Some(folder) = mail.active_folder() else {
            return false;
        };
        let Some(index) = folder.index_of(&self.conversation) else {
            return false;
        };
        match &self.scope {
            ReadScope::ConversationInFolder => {
                folder.rows()[index].unread.is_unread_in_folder() != self.read
            }
            ReadScope::Message(key) => mail.thread(&self.conversation).is_some_and(|thread| {
                thread.items().iter().any(|item| {
                    &item.id == key
                        && item.folder.as_ref() == Some(&folder.id)
                        && item.details.is_read == Some(self.read)
                })
            }),
        }
    }

    pub fn matches(&self, mail: &Mailbox) -> bool {
        let Some(folder) = mail.active_folder() else {
            return false;
        };
        if folder.index_of(&self.conversation).is_none() {
            return false;
        }
        match &self.scope {
            ReadScope::ConversationInFolder => true,
            ReadScope::Message(key) => mail.thread(&self.conversation).is_some_and(|thread| {
                thread.items().iter().any(|item| {
                    &item.id == key
                        && item.folder.as_ref() == Some(&folder.id)
                        && item.details.is_draft == Some(false)
                        && item.details.is_read == Some(!self.read)
                })
            }),
        }
    }
}

impl<T: Transport> Service<T> {
    pub(super) fn move_conversation(
        &mut self,
        mail: &Mailbox,
        change: &MoveConversation,
    ) -> Result<()> {
        if mail.account() != &self.identity.account || mail.id() != &self.identity.mailbox {
            return Err(Error::Identity);
        }
        let source = mail.active_folder().ok_or(Error::Identity)?;
        if self.capabilities.lists != Access::Verified
            || source.id == change.destination
            || source.index_of(&change.conversation).is_none()
            || !change.role.destination()
            || mail.folder(&change.destination).is_none()
        {
            return Err(Error::Checkpoint);
        }
        let startup = self.checked_startup()?;
        if !startup
            .roles
            .get(&source.id)
            .is_some_and(|r| *r != FolderRole::Other)
            || startup.roles.get(&change.destination) != Some(&change.role)
            || [&source.id, &change.destination].iter().any(|id| {
                let fresh = startup.folders.iter().find(|f| &f.id == *id);
                !fresh.is_some_and(|f| {
                    f.name.is_some()
                        && f.name.as_ref() == mail.folder(id).and_then(|old| old.name.as_ref())
                })
            })
        {
            return Err(Error::Checkpoint);
        }
        write_result(
            self.transport
                .move_conversation(change, &source.id)
                .and_then(|result| change.validate_result(&result)),
        )
    }

    pub(super) fn set_read(&mut self, mail: &Mailbox, change: &SetRead) -> Result<()> {
        if mail.account() != &self.identity.account || mail.id() != &self.identity.mailbox {
            return Err(Error::Identity);
        }
        if self.capabilities.lists != Access::Verified || !change.matches(mail) {
            return Err(Error::Checkpoint);
        }
        let folder = &mail.active_folder().ok_or(Error::Identity)?.id;
        let startup = self.checked_startup()?;
        if !startup.folders.iter().any(|f| &f.id == folder) {
            return Err(Error::Checkpoint);
        }
        if let ReadScope::Message(key) = &change.scope {
            // Immutable IDs can survive a move. Check the parent and thread
            // again before applying a message-only action.
            let data = self.optional(Read::Items(std::slice::from_ref(key)))?;
            wire::check_target(&data, key, folder, &change.conversation, change.read)?;
        }
        // No retry after dispatch, even when the outcome is unknown.
        let result = self
            .transport
            .write_read_state(change, folder)
            .and_then(|reply| change.validate_result(&reply));
        write_result(result)
    }
}
fn write_result(result: Result<()>) -> Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(
            e @ (Error::AccessDenied
            | Error::Expired
            | Error::Identity
            | Error::Browser
            | Error::ExtraPage
            | Error::OutlookDestination),
        ) => Err(e),
        Err(_) => Err(Error::WriteUnconfirmed),
    }
}
