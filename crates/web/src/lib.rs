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

/// Only fixed diagnostics cross the service boundary. Browser errors can
/// contain URLs, headers, authentication responses or entire messages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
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

pub struct Inbox {
    pub address: String,
    pub mail: Mailbox,
}

struct Startup {
    identity: Identity,
    folders: Vec<FolderUpdate>,
    inbox: FolderId,
}

use outlook_core::{Messages, Page};

use serde_json::Value;
use wire::Read;

trait Transport {
    fn startup(&mut self) -> Result<Value> {
        self.read(Read::Startup)
    }

    fn read(&mut self, read: Read<'_>) -> Result<Value>;
}

struct Service<T> {
    transport: T,
    identity: Identity,
}

impl<T: Transport> Service<T> {
    fn connect(mut transport: T) -> Result<(Self, Inbox)> {
        let Startup {
            identity,
            folders,
            inbox,
        } = transport
            .startup()
            .and_then(|v| wire::startup(&v))
            .map_err(|e| {
                if e == Error::Protocol {
                    Error::StartupResponse
                } else {
                    e
                }
            })?;
        let mut mail = Mailbox::new(identity.account.clone(), identity.mailbox.clone());
        for folder in folders {
            mail.merge_folder(folder);
        }
        if !mail.select_folder(&inbox) {
            return Err(Error::Protocol);
        }
        let address = identity.address.clone();
        let mut service = Self {
            transport,
            identity,
        };
        let request = mail.next_page().ok_or(Error::Protocol)?;
        let page = service
            .page(&inbox, &Position::Offset(0))
            .map_err(|e| match e {
                Error::Protocol => Error::InboxResponse,
                Error::Expired => Error::InboxUnauthorized,
                _ => e,
            })?;
        mail.merge_page(&request, page.rows, page.next);
        Ok((service, Inbox { address, mail }))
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
        state: Option<&str>,
        cached: &[ItemId],
    ) -> Result<Messages> {
        let data = self.transport.read(Read::Thread(id, state))?;
        let mut messages = match wire::thread(&data, id) {
            Err(Error::Checkpoint) if state.is_some() => {
                let data = self.transport.read(Read::Thread(id, None))?;
                wire::thread(&data, id)?
            }
            result => result?,
        };
        let mut missing = Vec::new();
        for item in &messages.items {
            if matches!(item.unique_body, Change::Omitted)
                && matches!(item.normalized_body, Change::Omitted)
                && !cached.contains(&item.id)
                && !missing.contains(&item.id)
            {
                missing.push(item.id.clone());
            }
        }
        if missing.len() > 100 {
            messages.truncated = true;
        }
        for ids in missing.chunks(10).take(10) {
            let data = self.transport.read(Read::Items(ids))?;
            wire::batch(&data, id, ids, &mut messages)?;
        }
        self.verify()?;
        Ok(messages)
    }
}

#[cfg(test)]
mod tests;

/// Blocking session. Run on a dedicated worker and cancel before joining it.
pub struct Session(Service<browser::Browser>);

impl Session {
    pub fn connect(
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(Self, Inbox)> {
        let (service, inbox) = Service::connect(browser::Browser::open(cancelled)?)?;
        Ok((Self(service), inbox))
    }

    pub fn page(&mut self, folder: &FolderId, position: &Position) -> Result<Page> {
        self.0.page(folder, position)
    }

    pub fn folders(&mut self) -> Result<Vec<FolderUpdate>> {
        self.0.folders()
    }

    pub fn thread(
        &mut self,
        id: &ConversationId,
        state: Option<&str>,
        cached: &[ItemId],
    ) -> Result<Messages> {
        self.0.thread(id, state, cached)
    }

    pub fn verify(&mut self) -> Result<()> {
        self.0.verify()
    }

    pub fn check(&mut self) -> Result<()> {
        self.0.transport.alive()
    }
}

/// Forget this application's local session, including Chromium's cookie jar.
/// An open browser or another running instance prevents removal.
pub fn sign_out() -> Result<()> {
    profile::Profile::open()?.remove()
}
