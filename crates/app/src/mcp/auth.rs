//! The keyring record holds both consent and the mailbox binding. It is
//! independent of the Microsoft credential vault and the cache key.
use base64::prelude::*;
use outlook_core::Mailbox;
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
) -> Result<Option<Zeroizing<String>>, &'static str> {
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
                    Some(token) => Some((token, saved.enabled)),
                    None => {
                        keys.delete(&ATTRS).await.map_err(|_| ERROR)?;
                        None
                    }
                }
            }
            _ => return Err(ERROR),
        };
        // A deliberate pause must not force clients to reconfigure. Only
        // rotation or a new binding issues a replacement credential.
        let token = match (action, existing) {
            (Action::Restore, Some((token, true))) => return Ok(Some(token)),
            (Action::Restore, _) | (Action::Disable, None) => return Ok(None),
            (Action::Rotate, _) | (Action::Enable, None) => generate()?,
            (_, Some((token, _))) => token,
        };
        let record = Consent {
            identity,
            enabled: action != Action::Disable,
            token: token.to_string(),
        };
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
        Ok(record.enabled.then_some(token))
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
        let first = apply(Action::Enable, false).unwrap();
        assert_eq!(apply(Action::Restore, false).unwrap(), first);
        assert!(apply(Action::Disable, false).is_none());
        assert!(apply(Action::Restore, false).is_none());
        assert_eq!(apply(Action::Enable, false).unwrap(), first);
        let second = apply(Action::Rotate, false).unwrap();
        assert_ne!(first, second);
        assert_eq!(apply(Action::Restore, false).unwrap(), second);
        assert!(apply(Action::Restore, true).is_none());
        assert!(apply(Action::Restore, false).is_none());
        apply(Action::Enable, false);
        forget().unwrap();
        assert!(apply(Action::Restore, false).is_none());
    }
}
