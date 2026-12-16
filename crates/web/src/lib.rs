//! Browser-backed reads of the signed-in user's primary mailbox.
//! Wire values, service paths and browser control stay private to this crate.

mod browser;
mod pipe;
mod profile;
mod wire;

use outlook_core::{
    AccountId, Conversation, ConversationId, FolderId, FolderUpdate, ItemUpdate, Mailbox,
    MailboxId, Position,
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

pub struct Page {
    pub rows: Vec<Conversation>,
    pub next: Option<Position>,
}

pub struct Messages {
    pub items: Vec<ItemUpdate>,
    pub unsupported: usize,
    pub truncated: bool,
}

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
        } = wire::startup(&transport.startup()?)?;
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
        let page = service.page(&inbox, 0)?;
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

    fn page(&mut self, folder: &FolderId, offset: u32) -> Result<Page> {
        let data = self.transport.read(Read::Page(folder, offset))?;
        let page = wire::page(&data, folder)?;
        self.verify()?;
        Ok(page)
    }

    fn thread(&mut self, id: &ConversationId) -> Result<Messages> {
        let data = self.transport.read(Read::Thread(id))?;
        let messages = wire::thread(&data, id)?;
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

    pub fn page(&mut self, folder: &FolderId, offset: u32) -> Result<Page> {
        self.0.page(folder, offset)
    }

    pub fn thread(&mut self, id: &ConversationId) -> Result<Messages> {
        self.0.thread(id)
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
