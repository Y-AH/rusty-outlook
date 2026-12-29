//! Browser-backed access to the signed-in user's primary mailbox.
//! Wire values, service paths and browser control stay private to this crate.

mod actions;
mod attachments;
mod auth;
mod calendar;
pub use attachments::{MAX_ATTACHMENT_BYTES, Transfer, TransferResult, safe_name};
pub use calendar::{CalendarCommand, CalendarResult};
mod compose;
pub use actions::{FolderRole, MoveConversation, ReadScope, SetFlag, SetRead};
pub use compose::{DraftCommand, DraftResult, SavedDraft, Version};
mod browser;
mod html;
pub use html::{RichBlock, RichDocument, rich_document};
mod http;
mod labels;
pub use labels::{LabelPolicy, SensitivityLabel};
mod navigation;
mod pipe;
mod profile;
mod vault;
mod wire;

use outlook_core::{
    AccountId, Change, ConversationId, FolderId, FolderUpdate, Item, ItemId, Mailbox, MailboxId,
    Position,
};
use std::collections::HashMap;

/// Only fixed diagnostics cross the service boundary. Network or browser
/// errors can contain URLs, headers, authentication responses or messages.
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
    pub roles: HashMap<FolderId, FolderRole>,
    /// Unambiguous folder-local references on this startup page only.
    pub single_items: HashMap<ConversationId, ItemId>,
    /// Sensitivity-label policy loaded from `/compliancepolicy/api/v1.0/user/label`.
    /// When absent, native message submission remains blocked.
    pub label_policy: Option<LabelPolicy>,
}

struct Startup {
    identity: Identity,
    folders: Vec<FolderUpdate>,
    roles: HashMap<FolderId, FolderRole>,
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
                roles: self.roles,
                single_items: self.single_items,
                label_policy: None,
            },
        ))
    }
}

use outlook_core::{Messages, Page, Thread};

use serde_json::Value;
use wire::Read;

trait Transport {
    fn startup(&mut self) -> Result<Startup> {
        wire::startup(&self.read(Read::Startup)?)
    }

    // Unlike initial startup, a recheck must never allow interactive sign-in.
    fn recheck(&mut self) -> Result<Startup> {
        wire::startup(&self.read(Read::Startup)?)
    }

    fn read(&mut self, read: Read<'_>) -> Result<Value>;

    fn compose(&mut self, _request: wire::compose::Operation<'_>) -> Result<Value> {
        Err(Error::ReadUnavailable)
    }

    fn move_conversation(
        &mut self,
        _change: &MoveConversation,
        _folder: &FolderId,
    ) -> Result<Value> {
        Err(Error::ReadUnavailable)
    }

    fn write_read_state(&mut self, _change: &SetRead, _folder: &FolderId) -> Result<Value> {
        Err(Error::ReadUnavailable)
    }

    fn write_flag(&mut self, _change: &SetFlag, _folder: &FolderId) -> Result<Value> {
        Err(Error::ReadUnavailable)
    }

    fn label_policy(&mut self) -> Result<Option<Value>> {
        Ok(None)
    }

    fn calendar(&mut self, _request: Value, _is_write: bool) -> Result<Value> {
        Err(Error::ReadUnavailable)
    }
}

struct Service<T> {
    transport: T,
    identity: Identity,
    guarded_inbox: Option<FolderId>,
    capabilities: Capabilities,
    label_policy: Option<LabelPolicy>,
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
        Self::from_startup(transport, startup)
    }

    fn from_startup(transport: T, startup: Startup) -> Result<(Self, Inbox)> {
        let folder = startup.inbox.clone();
        let (identity, mut inbox) = startup.into_inbox()?;
        let mut service = Self {
            transport,
            identity,
            guarded_inbox: inbox.previews_only.then(|| folder.clone()),
            capabilities: Capabilities::default(),
            label_policy: None,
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
        if let Some(tenant) = service.identity.account.as_str().split('/').next()
            && let Ok(Some(raw)) = service.transport.label_policy()
            && let Ok(policy) = LabelPolicy::parse(&raw, tenant)
        {
            inbox.label_policy = Some(policy.clone());
            service.label_policy = Some(policy);
        }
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

    fn verify(&mut self) -> Result<()> {
        self.checked_startup().map(drop)
    }

    fn deliveries(
        &mut self,
        id: &ConversationId,
        inbox: &FolderId,
    ) -> Result<outlook_core::arrivals::Deliveries> {
        if self.capabilities.lists != Access::Verified {
            return Err(Error::ReadUnavailable);
        }
        let data = self.optional(Read::Thread(id, None))?;
        let deliveries = wire::deliveries(&data, id, inbox)?;
        if self.checked_startup()?.inbox != *inbox {
            return Err(Error::Identity);
        }
        self.capabilities.threads = Access::Verified;
        Ok(deliveries)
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

/// Blocking session backed by native Rust Tokio HTTP transport.
/// Run on a dedicated worker and cancel before joining it.
pub struct Session {
    service: Service<http::HttpTransport<vault::SystemKeyring>>,
}

impl Session {
    pub fn connect(
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
        interactive: bool,
    ) -> Result<(Self, Inbox)> {
        let transport = http::HttpTransport::connect(cancelled, interactive)?;
        let (mut service, inbox) = Service::connect(transport)?;
        service.transport.remember_primary_mailbox(&inbox)?;
        Ok((Self { service }, inbox))
    }

    /// Offline display requires the cache identity to match the last verified
    /// primary mailbox recorded in the current local sign-in vault.
    pub fn matches_offline_mailbox(mail: &Mailbox, address: &str) -> bool {
        vault::Vault::open()
            .and_then(|mut vault| vault.load())
            .ok()
            .flatten()
            .is_some_and(|state| state.matches_primary_mailbox(mail, address))
    }

    pub fn move_conversation(&mut self, mail: &Mailbox, change: &MoveConversation) -> Result<()> {
        self.service.move_conversation(mail, change)
    }

    pub fn set_read(&mut self, mail: &Mailbox, change: &SetRead) -> Result<()> {
        self.service.set_read(mail, change)
    }

    pub fn set_flag(&mut self, mail: &Mailbox, change: &SetFlag) -> Result<()> {
        self.service.set_flag(mail, change)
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

    /// No body repair or thread checkpoint. A watch needs all recent item
    /// identities, including replies delivered between consecutive scans.
    pub fn deliveries(
        &mut self,
        id: &ConversationId,
        inbox: &FolderId,
    ) -> Result<outlook_core::arrivals::Deliveries> {
        self.service.deliveries(id, inbox)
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

/// Forget this application's local session, including the encrypted vault and
/// any managed Chromium profile. An open browser or another running instance
/// prevents profile removal.
pub fn sign_out() -> Result<()> {
    vault::clear_system()?;
    profile::Profile::open()?.remove()
}
