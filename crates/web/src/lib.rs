//! Browser-backed reads of the signed-in user's primary mailbox.
//! Wire values, service paths and browser control stay private to this crate.

mod browser;
mod navigation;
mod pipe;
mod profile;
mod wire;

use outlook_core::{
    AccountId, Change, ConversationId, FolderId, FolderUpdate, ItemId, Mailbox, MailboxId, Position,
};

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
    Cancelled,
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

pub struct Inbox {
    pub address: String,
    pub mail: Mailbox,
    pub previews_only: bool,
}

struct Startup {
    identity: Identity,
    folders: Vec<FolderUpdate>,
    inbox: FolderId,
    bundled: Option<Page>,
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

    fn read(&mut self, read: Read<'_>) -> Result<Value>;
}

struct Service<T> {
    transport: T,
    identity: Identity,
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
                Error::Expired => Error::InboxUnauthorized,
                _ => e,
            })?;
        inbox.mail.merge_page(&request, page.rows, page.next);
        Ok((service, inbox))
    }

    fn checked_snapshot(&self, startup: Startup) -> Result<Mailbox> {
        if startup.identity != self.identity {
            return Err(Error::Identity);
        }
        if startup.bundled.is_none() {
            return Err(Error::StartupResponse);
        }
        Ok(startup.into_inbox()?.1.mail)
    }

    // A successful HTTP response or a tab on an Outlook origin is insufficient
    // evidence of which mailbox is active. Recheck before publishing any read.
    fn verify(&mut self) -> Result<()> {
        let current = wire::identity(&self.transport.read(Read::Startup)?)?;
        if self.identity != current {
            return Err(Error::Identity);
        }
        Ok(())
    }

    fn page(&mut self, folder: &FolderId, position: &Position) -> Result<Page> {
        let data = self.transport.read(Read::Page(folder, position))?;
        let page = wire::page(&data, folder)?;
        self.verify()?;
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
        let mut startup = wire::startup(&self.transport.read(Read::Startup)?)?;
        if startup.identity != self.identity {
            return Err(Error::Identity);
        }
        if let Change::Set(parent) = &startup.folders[0].parent {
            let data = self
                .transport
                .read(Read::Counts(parent, startup.folders.len().min(500)))?;
            let counts = wire::counts(&data, parent)?;
            for update in counts {
                if let Some(folder) = startup.folders.iter_mut().find(|f| f.id == update.id) {
                    folder.unread = update.unread;
                }
            }
            self.verify()?;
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
        let data = self.transport.read(Read::Thread(id, state))?;
        let mut messages = match wire::thread(&data, id, known) {
            Err(Error::Checkpoint) if state.is_some() => {
                if !current() {
                    return Err(Error::Cancelled);
                }
                let data = self.transport.read(Read::Thread(id, None))?;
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
        for ids in missing.chunks(10).take(10) {
            if !current() {
                return Err(Error::Cancelled);
            }
            let data = self.transport.read(Read::Items(ids))?;
            wire::batch(&data, id, ids, &mut messages)?;
        }
        self.verify()?;
        Ok(messages)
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
        let data = self.transport.read(Read::Items(ids))?;
        let mut messages = Messages::default();
        wire::batch(&data, id, ids, &mut messages)?;
        self.verify()?;
        Ok(messages)
    }
}

#[cfg(test)]
mod tests;

/// Blocking session. Run on a dedicated worker and cancel before joining it.
pub struct Session {
    service: Service<browser::Browser>,
    previews_only: bool,
}

impl Session {
    pub fn connect(
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(Self, Inbox)> {
        let (service, inbox) = Service::connect(browser::Browser::open(cancelled)?)?;
        Ok((
            Self {
                service,
                previews_only: inbox.previews_only,
            },
            inbox,
        ))
    }

    pub fn previews_only(&self) -> bool {
        self.previews_only
    }

    fn full_reader(&mut self) -> Result<&mut Service<browser::Browser>> {
        if self.previews_only {
            return Err(Error::Protocol);
        }
        Ok(&mut self.service)
    }

    pub fn refresh_previews(&mut self) -> Result<Mailbox> {
        if !self.previews_only() {
            return Err(Error::Protocol);
        }
        let data = self.service.transport.recheck()?;
        self.service.checked_snapshot(data)
    }

    pub fn page(&mut self, folder: &FolderId, position: &Position) -> Result<Page> {
        self.full_reader()?.page(folder, position)
    }

    pub fn folders(&mut self) -> Result<Vec<FolderUpdate>> {
        self.full_reader()?.folders()
    }

    pub fn thread(
        &mut self,
        id: &ConversationId,
        previous: &Thread,
        current: impl Fn() -> bool,
    ) -> Result<Messages> {
        self.full_reader()?.thread(id, previous, current)
    }

    pub fn retry_item(
        &mut self,
        id: &ConversationId,
        previous: &Thread,
        item: &ItemId,
    ) -> Result<Messages> {
        self.full_reader()?.retry_item(id, previous, item)
    }

    pub fn verify(&mut self) -> Result<()> {
        if self.previews_only() {
            self.refresh_previews().map(drop)
        } else {
            self.service.verify()
        }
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
