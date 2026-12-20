//! Browser-backed access to the signed-in user's primary mailbox.
//! Wire values, service paths and browser control stay private to this crate.

mod browser;
mod html;
mod navigation;
mod pipe;
mod profile;
mod wire;

use outlook_core::{
    AccountId, Change, ConversationId, FolderId, FolderUpdate, Item, ItemId, Mailbox, MailboxId,
    Position,
};
use std::collections::HashMap;

/// The failed check only. Never include browser-provided values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupCheck {
    MethodOrBody,
    Endpoint,
    Action,
    Count,
    FolderSettings,
    MessageSettings,
}

/// Only fixed diagnostics cross the service boundary. Browser errors can
/// contain URLs, headers, authentication responses or entire messages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InteractionRequired,
    LoginTimeout,
    BootstrapTimeout,
    Cancelled,
    ReadUnavailable,
    WriteUnconfirmed,
    RecheckFailed,
    Offline,
    Expired,
    AccessDenied,
    Identity,
    Protocol,
    LoginDestination,
    OutlookDestination,
    ExtraPage,
    StartupRequest(StartupCheck),
    StartupResponse,
    StartupUnauthorized,
    StartupExpired,
    StartupRedirect,
    InboxUnauthorized,
    InboxResponse,
    Checkpoint,
    Http(u16),
    Browser,
    Profile,
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    SignedOut,
    AwaitingInteraction,
    Connected,
    Failed(Error),
}

#[derive(PartialEq, Eq)]
struct Identity {
    account: AccountId,
    mailbox: MailboxId,
    address: String,
}

/// Evidence for one service operation in this session, never a policy grant.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Access {
    #[default]
    Untested,
    Verified,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    pub lists: Access,
    pub counts: Access,
    pub threads: Access,
    pub items: Access,
}

pub struct Inbox {
    pub address: String,
    pub mail: Mailbox,
    pub previews_only: bool,
    /// Unambiguous folder-local references on this startup page only.
    pub single_items: HashMap<ConversationId, ItemId>,
}

struct Startup {
    identity: Identity,
    folders: Vec<FolderUpdate>,
    inbox: FolderId,
    bundled: Option<Page>,
    single_items: HashMap<ConversationId, ItemId>,
}

impl Startup {
    fn into_inbox(self) -> Result<(Identity, Inbox)> {
        let mut mail = Mailbox::new(self.identity.account.clone(), self.identity.mailbox.clone());
        for folder in self.folders {
            mail.merge_folder(folder);
        }
        if !mail.select_folder(&self.inbox) {
            return Err(Error::Identity);
        }
        let previews_only = self.bundled.is_some();
        if let Some(page) = self.bundled {
            // A startup view can be filtered. Never use its cursor for All.
            mail.replace_page(page.rows, None);
        }
        let address = self.identity.address.clone();
        Ok((
            self.identity,
            Inbox {
                address,
                mail,
                previews_only,
                single_items: self.single_items,
            },
        ))
    }
}

use outlook_core::{Messages, Page, Thread};

use serde_json::Value;
use wire::Read;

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

trait Transport {
    fn startup(&mut self) -> Result<Startup> {
        wire::startup(&self.read(Read::Startup)?)
    }

    // Unlike initial startup, a recheck must never allow interactive sign-in.
    fn recheck(&mut self) -> Result<Startup> {
        wire::startup(&self.read(Read::Startup)?)
    }

    fn read(&mut self, read: Read<'_>) -> Result<Value>;

    fn write_read_state(&mut self, _change: &SetRead, _folder: &FolderId) -> Result<Value> {
        Err(Error::ReadUnavailable)
    }
}

struct Service<T> {
    transport: T,
    identity: Identity,
    guarded_inbox: Option<FolderId>,
    capabilities: Capabilities,
}

impl<T: Transport> Service<T> {
    fn connect(mut transport: T) -> Result<(Self, Inbox)> {
        let startup = transport.startup().map_err(|e| {
            if e == Error::Protocol {
                Error::StartupResponse
            } else {
                e
            }
        })?;
        let folder = startup.inbox.clone();
        let (identity, mut inbox) = startup.into_inbox()?;
        let mut service = Self {
            transport,
            identity,
            guarded_inbox: inbox.previews_only.then(|| folder.clone()),
            capabilities: Capabilities::default(),
        };
        if inbox.previews_only {
            // Identity, folder and rows were validated in one response.
            return Ok((service, inbox));
        }
        let request = inbox.mail.next_page().ok_or(Error::Protocol)?;
        let page = service
            .page(&folder, &Position::Offset(0))
            .map_err(|e| match e {
                Error::Protocol => Error::InboxResponse,
                Error::Expired | Error::ReadUnavailable => Error::InboxUnauthorized,
                _ => e,
            })?;
        inbox.mail.merge_page(&request, page.rows, page.next);
        Ok((service, inbox))
    }

    fn checked_startup(&mut self) -> Result<Startup> {
        let startup = if self.guarded_inbox.is_some() {
            self.transport.recheck()
        } else {
            self.transport
                .read(Read::Startup)
                .and_then(|value| wire::startup(&value))
        }
        .map_err(|e| match e {
            Error::Offline | Error::Http(429) => Error::RecheckFailed,
            Error::Protocol => Error::StartupResponse,
            other => other,
        })?;
        if self.identity != startup.identity {
            return Err(Error::Identity);
        }
        if let Some(folder) = &self.guarded_inbox {
            if *folder != startup.inbox {
                return Err(Error::Identity);
            }
            if startup.bundled.is_none() {
                return Err(Error::StartupResponse);
            }
        }
        Ok(startup)
    }

    fn set_read(&mut self, mail: &Mailbox, change: &SetRead) -> Result<()> {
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

    fn verify(&mut self) -> Result<()> {
        self.checked_startup().map(drop)
    }

    // Only a first HTTP 401 can rule out an optional read without invalidating
    // an established capability. Recheck identity before keeping any mail.
    fn optional(&mut self, read: Read<'_>) -> Result<Value> {
        let connecting = self.guarded_inbox.is_none() && matches!(read, Read::Page(..));
        let access = match read {
            Read::Page(..) => &mut self.capabilities.lists,
            Read::Thread(..) => &mut self.capabilities.threads,
            Read::Items(..) => &mut self.capabilities.items,
            Read::Counts(..) => &mut self.capabilities.counts,
            Read::Startup => return Err(Error::Protocol),
        };
        if *access == Access::Unavailable {
            return Err(Error::ReadUnavailable);
        }
        match self.transport.read(read) {
            Err(Error::Http(401)) if connecting && *access == Access::Untested => {
                Err(Error::InboxUnauthorized)
            }
            Err(Error::Http(401)) if *access == Access::Untested => {
                *access = Access::Unavailable;
                self.verify()?;
                Err(Error::ReadUnavailable)
            }
            Err(Error::Http(401)) => Err(Error::Expired),
            result => result,
        }
    }

    fn page(&mut self, folder: &FolderId, position: &Position) -> Result<Page> {
        if self.capabilities.lists != Access::Verified
            && self
                .guarded_inbox
                .as_ref()
                .is_some_and(|inbox| inbox != folder || *position != Position::Offset(0))
        {
            return Err(Error::Protocol);
        }
        let data = self.optional(Read::Page(folder, position))?;
        let page = wire::page(&data, folder)?;
        self.verify()?;
        self.capabilities.lists = Access::Verified;
        // All observed condition pages included their boundary. Never
        // append a shifted or uncorrelated page as if no rows were lost.
        if let Position::InstanceKey(key) = position
            && data["Body"]["Conversations"][0]["InstanceKey"].as_str() != Some(key.as_str())
        {
            return Err(Error::Checkpoint);
        }
        Ok(page)
    }

    fn folders(&mut self) -> Result<Vec<FolderUpdate>> {
        let mut startup = self.checked_startup()?;
        if let Change::Set(parent) = &startup.folders[0].parent
            && self.capabilities.counts != Access::Unavailable
        {
            let data = match self.optional(Read::Counts(parent, startup.folders.len().min(500))) {
                Err(Error::ReadUnavailable) => return Ok(startup.folders),
                result => result?,
            };
            let counts = match wire::counts(&data, parent) {
                Err(Error::Protocol) => {
                    self.verify()?;
                    self.capabilities.counts = Access::Unavailable;
                    return Ok(startup.folders);
                }
                result => result?,
            };
            for update in counts {
                if update.unread.is_some()
                    && let Some(folder) = startup.folders.iter_mut().find(|f| f.id == update.id)
                {
                    folder.unread = update.unread;
                }
            }
            self.verify()?;
            self.capabilities.counts = Access::Verified;
        }
        Ok(startup.folders)
    }

    fn thread(
        &mut self,
        id: &ConversationId,
        previous: &Thread,
        current: impl Fn() -> bool,
    ) -> Result<Messages> {
        let state = previous.sync_state.as_deref();
        let known = if state.is_some() {
            previous.nodes()
        } else {
            &[]
        };
        let data = self.optional(Read::Thread(id, state))?;
        let mut messages = match wire::thread(&data, id, known) {
            Err(Error::Checkpoint) if state.is_some() => {
                if !current() {
                    return Err(Error::Cancelled);
                }
                let data = self.optional(Read::Thread(id, None))?;
                let mut full = wire::thread(&data, id, &[])?;
                full.reset_sync = true;
                full
            }
            result => result?,
        };
        let mut covered = previous
            .cached_bodies()
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        covered.extend(messages.withheld.iter().cloned());
        covered.extend(
            messages
                .items
                .iter()
                .filter(|item| wire::has_text(item))
                .map(|item| item.id.clone()),
        );
        let mut missing = Vec::new();
        for item in &messages.items {
            if covered.insert(item.id.clone()) {
                missing.push(item.id.clone());
            }
        }
        if missing.len() > 100 {
            messages.truncated = true;
        }
        let mut received_body = false;
        for (batch, ids) in missing.chunks(10).take(10).enumerate() {
            if !current() {
                return Err(Error::Cancelled);
            }
            if self.capabilities.items == Access::Unavailable {
                messages.failed.extend_from_slice(ids);
                continue;
            }
            match self.optional(Read::Items(ids)) {
                Err(Error::ReadUnavailable) if received_body => return Err(Error::Expired),
                Err(Error::ReadUnavailable) => {
                    // The refusal already triggered a fresh identity check.
                    messages.failed.extend_from_slice(&missing[batch * 10..]);
                    self.capabilities.threads = Access::Verified;
                    return Ok(messages);
                }
                result => {
                    wire::batch(&result?, id, ids, &mut messages)?;
                    received_body |= ids.iter().any(|key| {
                        !messages.failed.contains(key) && !messages.withheld.contains(key)
                    });
                }
            }
        }
        self.verify()?;
        if received_body {
            self.capabilities.items = Access::Verified;
        }
        self.capabilities.threads = Access::Verified;
        Ok(messages)
    }

    /// A separate, explicit read of one Inbox message. Revalidate the
    /// association before dispatch and before publishing any text.
    fn inbox_message(
        &mut self,
        id: &ConversationId,
        item: &ItemId,
        current: impl Fn() -> bool,
    ) -> Result<Option<Item>> {
        if self.guarded_inbox.is_none() {
            return Err(Error::Protocol);
        }
        if self.capabilities.items == Access::Unavailable {
            return Err(Error::ReadUnavailable);
        }
        let check = |startup: Startup| {
            if startup.single_items.get(id) != Some(item) {
                return Err(Error::Checkpoint);
            }
            Ok(startup.inbox)
        };
        let folder = check(self.checked_startup()?)?;
        if !current() {
            return Err(Error::Cancelled);
        }
        let data = self.optional(Read::Items(std::slice::from_ref(item)))?;
        let message = wire::inbox_message(&data, id, item, &folder)?;
        check(self.checked_startup()?)?;
        if message.is_some() {
            self.capabilities.items = Access::Verified;
        }
        Ok(message)
    }

    fn retry_item(
        &mut self,
        id: &ConversationId,
        previous: &Thread,
        item: &ItemId,
    ) -> Result<Messages> {
        if !previous.failed().contains(item) {
            return Err(Error::Protocol);
        }
        let ids = std::slice::from_ref(item);
        let data = self.optional(Read::Items(ids))?;
        let mut messages = Messages::default();
        wire::batch(&data, id, ids, &mut messages)?;
        self.verify()?;
        if messages.failed.is_empty() && messages.withheld.is_empty() {
            self.capabilities.items = Access::Verified;
        }
        Ok(messages)
    }
}

#[cfg(test)]
mod tests;

/// Blocking session. Run on a dedicated worker and cancel before joining it.
pub struct Session {
    service: Service<browser::Browser>,
}

impl Session {
    pub fn connect(
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
        interactive: bool,
    ) -> Result<(Self, Inbox)> {
        let browser = browser::Browser::open(cancelled, !interactive)?;
        let (mut service, inbox) = Service::connect(browser)?;
        if interactive {
            // Keep this exact session. Closing the browser here can discard
            // session cookies before the first mailbox view is published.
            service.transport.minimize();
        }
        Ok((Self { service }, inbox))
    }

    pub fn set_read(&mut self, mail: &Mailbox, change: &SetRead) -> Result<()> {
        self.service.set_read(mail, change)
    }

    pub fn capabilities(&self) -> Capabilities {
        self.service.capabilities
    }

    pub fn refresh_previews(&mut self) -> Result<Inbox> {
        if self.service.guarded_inbox.is_none() {
            return Err(Error::Protocol);
        }
        Ok(self.service.checked_startup()?.into_inbox()?.1)
    }

    pub fn inbox_message(
        &mut self,
        id: &ConversationId,
        item: &ItemId,
        current: impl Fn() -> bool,
    ) -> Result<Option<Item>> {
        self.service.inbox_message(id, item, current)
    }

    pub fn page(&mut self, folder: &FolderId, position: &Position) -> Result<Page> {
        self.service.page(folder, position)
    }

    pub fn folders(&mut self) -> Result<Vec<FolderUpdate>> {
        self.service.folders()
    }

    pub fn thread(
        &mut self,
        id: &ConversationId,
        previous: &Thread,
        current: impl Fn() -> bool,
    ) -> Result<Messages> {
        self.service.thread(id, previous, current)
    }

    pub fn retry_item(
        &mut self,
        id: &ConversationId,
        previous: &Thread,
        item: &ItemId,
    ) -> Result<Messages> {
        self.service.retry_item(id, previous, item)
    }

    pub fn verify(&mut self) -> Result<()> {
        self.service.verify()
    }

    pub fn check(&mut self) -> Result<()> {
        self.service.transport.alive()
    }
}

/// Forget this application's local session, including Chromium's cookie jar.
/// An open browser or another running instance prevents removal.
pub fn sign_out() -> Result<()> {
    profile::Profile::open()?.remove()
}
