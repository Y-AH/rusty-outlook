//! The keyring record holds both consent and the mailbox binding. It is
//! independent of the Microsoft credential vault and the cache key.
use super::events::Events;
use base64::prelude::*;
use outlook_core::Mailbox;
use outlook_store::EventJournal;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const ATTRS: [(&str, &str); 2] = [("application", "rusty-outlook"), ("mcp", "v1")];
const ERROR: &str = "Check Secret Service. Could not read or save MCP access.";
// Serialize a pending enable with sign-out, even across reader generations.
static CHANGES: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, PartialEq, Zeroize, ZeroizeOnDrop)]
pub struct Identity {
    account: String,
    mailbox: String,
    address: String,
}

impl Identity {
    pub fn verified(mail: &Mailbox, address: &str) -> Self {
        Self {
            account: mail.account().as_str().into(),
            mailbox: mail.id().as_str().into(),
            address: address.into(),
        }
    }
}

#[derive(Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
struct Consent {
    enabled: bool,
    identity: Identity,
    token: String,
    #[serde(default)]
    event_key: Option<[u8; 32]>,
}

pub struct Access {
    pub token: Zeroizing<String>,
    pub events: Events,
}

pub const STORAGE: &str = "Could not access local MCP event history. Check storage or disable and re-enable MCP to reset it.";

impl Access {
    fn open(token: Zeroizing<String>, key: [u8; 32]) -> Result<Self, &'static str> {
        let journal = EventJournal::open(key).map_err(|_| STORAGE)?;
        Ok(Self {
            token,
            events: Events::restore(journal).map_err(|_| STORAGE)?,
        })
    }
}

impl Consent {
    fn open(&self, identity: &Identity) -> Option<Zeroizing<String>> {
        (self.identity == *identity
            && self.token.len() == 43
            && self
                .token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
        .then(|| Zeroizing::new(self.token.clone()))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Restore,
    Enable,
    Disable,
    Rotate,
}

pub fn generate() -> Result<Zeroizing<String>, &'static str> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    SystemRandom::new()
        .fill(&mut *bytes)
        .map_err(|_| "Token generation failed")?;
    Ok(Zeroizing::new(
        BASE64_URL_SAFE_NO_PAD.encode(bytes.as_slice()),
    ))
}

pub fn change(
    identity: Option<Identity>,
    action: Action,
    cancelled: &AtomicBool,
) -> Result<Option<Access>, &'static str> {
    let _lock = CHANGES.lock().map_err(|_| ERROR)?;
    if cancelled.load(Ordering::Acquire) {
        return Ok(None);
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| ERROR)?;
    rt.block_on(async {
        let keys = oo7::Keyring::new().await.map_err(|_| ERROR)?;
        keys.unlock().await.map_err(|_| ERROR)?;
        let Some(identity) = identity else {
            keys.delete(&ATTRS).await.map_err(|_| ERROR)?;
            EventJournal::clear_system().map_err(|_| STORAGE)?;
            return Ok(None);
        };
        let items = keys.search_items(&ATTRS).await.map_err(|_| ERROR)?;
        let existing = match items.as_slice() {
            [] => None,
            [one] => {
                let secret = one.secret().await.map_err(|_| ERROR)?;
                let saved: Consent =
                    serde_json::from_slice(secret.as_bytes()).map_err(|_| ERROR)?;
                match saved.open(&identity) {
                    Some(token) => Some((token, saved.enabled, saved.event_key)),
                    None => {
                        keys.delete(&ATTRS).await.map_err(|_| ERROR)?;
                        EventJournal::clear_system().map_err(|_| STORAGE)?;
                        None
                    }
                }
            }
            _ => return Err(ERROR),
        };
        // A deliberate pause must not force clients to reconfigure. Only
        // rotation or a new binding issues a replacement credential.
        let token = match (action, existing) {
            (Action::Restore | Action::Enable, Some((token, true, Some(key)))) => {
                return Access::open(token, key).map(Some);
            }
            // Upgrade existing access without changing the configured bearer.
            (Action::Restore, Some((token, true, None))) => token,
            (Action::Restore, _) => return Ok(None),
            (Action::Disable, None) => {
                EventJournal::clear_system().map_err(|_| STORAGE)?;
                return Ok(None);
            }
            (Action::Rotate, _) | (Action::Enable, None) => generate()?,
            (_, Some((token, _, _))) => token,
        };
        let mut record = Consent {
            identity,
            enabled: action != Action::Disable,
            token: token.to_string(),
            event_key: None,
        };
        if record.enabled {
            SystemRandom::new()
                .fill(record.event_key.insert([0; 32]))
                .map_err(|_| ERROR)?;
        }
        let secret = Zeroizing::new(serde_json::to_vec(&record).map_err(|_| ERROR)?);
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        keys.create_item(
            "Rusty Outlook local MCP access",
            &ATTRS,
            oo7::Secret::blob(secret.as_slice()),
            true,
        )
        .await
        .map_err(|_| ERROR)?;
        EventJournal::clear_system().map_err(|_| STORAGE)?;
        record
            .event_key
            .map(|key| Access::open(token, key))
            .transpose()
    })
}

pub fn forget() -> Result<(), &'static str> {
    change(None, Action::Disable, &AtomicBool::new(false)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;
    #[test]
    fn secret_bound_to_one_mailbox_and_address() {
        let mail = demo::mailbox(false);
        let token = generate().unwrap();
        assert_ne!(token, generate().unwrap());
        let record = Consent {
            enabled: true,
            event_key: None,
            identity: Identity::verified(&mail, "one"),
            token: token.to_string(),
        };
        assert_eq!(
            record.open(&Identity::verified(&mail, "one")).unwrap(),
            token
        );
        assert!(record.open(&Identity::verified(&mail, "two")).is_none());
        assert!(
            record
                .open(&Identity::verified(&demo::mailbox(true), "one"))
                .is_none()
        );
    }

    #[test]
    #[ignore = "requires an isolated, disposable Secret Service"]
    fn isolated_keyring_lifecycle() {
        assert_eq!(
            std::env::var("RUSTY_OUTLOOK_DISPOSABLE_MCP_TEST").as_deref(),
            Ok("yes")
        );
        let cancelled = AtomicBool::new(false);
        let apply = |action, second| {
            change(
                Some(Identity::verified(&demo::mailbox(second), "test")),
                action,
                &cancelled,
            )
            .unwrap()
        };
        assert!(apply(Action::Restore, false).is_none());
        // Existing installations have a bearer token and no journal key.
        let previous = generate().unwrap();
        let legacy = serde_json::json!({
            "identity": Identity::verified(&demo::mailbox(false), "test"),
            "enabled": true,
            "token": previous.as_str(),
        });
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let keys = oo7::Keyring::new().await.unwrap();
                keys.unlock().await.unwrap();
                keys.create_item(
                    "Legacy fixture",
                    &ATTRS,
                    oo7::Secret::blob(legacy.to_string().as_bytes()),
                    true,
                )
                .await
                .unwrap();
            });
        let first = apply(Action::Restore, false).unwrap();
        assert_eq!(first.token, previous);
        first.events.test_publish("one");
        let first = first.token;
        let restored = apply(Action::Restore, false).unwrap();
        assert!(
            restored
                .events
                .recovery()
                .arrivals
                .conversation(&"one".parse().unwrap())
                .is_some()
        );
        assert_eq!(restored.token, first);
        assert!(apply(Action::Disable, false).is_none());
        assert!(apply(Action::Restore, false).is_none());
        let fresh = apply(Action::Enable, false).unwrap();
        assert_eq!(fresh.token, first);
        assert!(
            fresh
                .events
                .recovery()
                .arrivals
                .conversation(&"one".parse().unwrap())
                .is_none()
        );
        fresh.events.test_publish("two");
        let second = apply(Action::Rotate, false).unwrap();
        assert!(
            second
                .events
                .recovery()
                .arrivals
                .conversation(&"two".parse().unwrap())
                .is_none()
        );
        second.events.test_publish("three");
        assert_ne!(first, second.token);
        assert_eq!(apply(Action::Restore, false).unwrap().token, second.token);
        assert!(apply(Action::Restore, true).is_none());
        assert!(apply(Action::Restore, false).is_none());
        let new_access = apply(Action::Enable, false).unwrap();
        assert!(
            new_access
                .events
                .recovery()
                .arrivals
                .conversation(&"three".parse().unwrap())
                .is_none()
        );
        new_access.events.test_publish("four");
        let other_key = EventJournal::open([0; 32]).unwrap();
        assert_eq!(
            other_key.load().unwrap_err(),
            outlook_store::CacheError::Corrupt
        );
        forget().unwrap();
        assert!(other_key.load().unwrap().is_none());
        assert!(apply(Action::Restore, false).is_none());
    }
}
