//! AEAD-encrypted credential and cookie vault backed by the OS keyring.
//! Stores OAuth tokens and scoped session cookies for native Rust HTTP access
//! under ADR 0016. Never logs credentials or writes real mail here.

use base64::prelude::*;
use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::{self, DirBuilder},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};
use url::Url;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{Error, Result};

const FILE_NAME: &str = "session.vault";
const HEADER: &[u8; 5] = b"ROVT\x01";
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
const MAX_VAULT_BYTES: u64 = 1024 * 1024;
const KEYRING_LABEL: &str = "Rusty Outlook session vault key";
const KEYRING_ATTRS: [(&str, &str); 2] = [("application", "rusty-outlook"), ("vault", "v1")];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub(crate) struct StoredCookie {
    pub domain: String,
    pub path: String,
    pub name: String,
    pub value: String,
    pub expires_at: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub host_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub(crate) struct VaultState {
    pub origin: String,
    pub tenant_id: Option<String>,
    pub address: Option<String>,
    #[serde(default)]
    pub primary_mailbox: Option<(String, String, String)>,
    pub access_token: String,
    pub access_expires_at: i64,
    pub refresh_token: String,
    pub refresh_expires_at: i64,
    /// Suppress repeated optional refreshes in the same fixed SPA window.
    /// Older vaults have no pending cooldown.
    #[serde(default)]
    pub early_refresh_after: i64,
    pub anchor_mailbox: Option<String>,
    pub owa_session_id: Option<String>,
    pub client_version: Option<String>,
    pub user_agent: Option<String>,
    #[serde(default)]
    pub cookies: Vec<StoredCookie>,
}

impl VaultState {
    pub(crate) fn matches_primary_mailbox(
        &self,
        mail: &outlook_core::Mailbox,
        address: &str,
    ) -> bool {
        self.primary_mailbox
            .as_ref()
            .is_some_and(|(account, mailbox, verified_address)| {
                account == mail.account().as_str()
                    && mailbox == mail.id().as_str()
                    && verified_address == address
            })
    }
    /// Insert or replace a cookie. Returns `true` when the change is material
    /// enough to persist (added, value changed, deleted, or expiry moved by >1h).
    pub(crate) fn upsert_cookie(&mut self, mut cookie: StoredCookie, now: i64) -> bool {
        cookie.domain = cookie.domain.trim_start_matches('.').to_ascii_lowercase();
        if cookie.path.is_empty() || !cookie.path.starts_with('/') {
            cookie.path = "/".into();
        }
        let expired = cookie.expires_at.is_some_and(|exp| exp <= now);
        let mut previous = None;
        self.cookies.retain(|existing| {
            let matches = existing.name == cookie.name
                && existing.domain == cookie.domain
                && existing.path == cookie.path;
            if matches {
                previous = Some(existing.clone());
            }
            !matches
        });
        if expired || cookie.name.is_empty() {
            return previous.is_some();
        }
        let changed = match previous {
            None => true,
            Some(old) => {
                old.value != cookie.value
                    || old.secure != cookie.secure
                    || old.http_only != cookie.http_only
                    || old.host_only != cookie.host_only
                    || match (old.expires_at, cookie.expires_at) {
                        (Some(a), Some(b)) => (b - a).abs() >= 3600,
                        (None, None) => false,
                        _ => true,
                    }
            }
        };
        self.cookies.push(cookie);
        changed
    }

    /// Parse one `Set-Cookie` header value from `request_host` and update the jar.
    /// Returns `true` if the vault should be re-persisted.
    pub(crate) fn apply_set_cookie(&mut self, request_host: &str, header: &str, now: i64) -> bool {
        let mut parts = header.split(';');
        let Some(pair) = parts.next() else {
            return false;
        };
        let Some((raw_name, raw_value)) = pair.split_once('=') else {
            return false;
        };
        let name = raw_name.trim();
        if name.is_empty() || name.bytes().any(|b| b <= 0x20 || b >= 0x7f) {
            return false;
        }
        let value = raw_value.trim();
        let req_host = request_host.to_ascii_lowercase();
        let mut domain = req_host.clone();
        let mut host_only = true;
        let mut path = "/".to_owned();
        let mut expires_at = None;
        let mut max_age = None;
        let mut secure = false;
        let mut http_only = false;

        for attr in parts {
            let attr = attr.trim();
            if attr.is_empty() {
                continue;
            }
            if let Some((k, v)) = attr.split_once('=') {
                let k = k.trim();
                let v = v.trim();
                if k.eq_ignore_ascii_case("domain") {
                    let candidate = v.trim_start_matches('.').to_ascii_lowercase();
                    if !candidate.is_empty() && domain_matches(&req_host, &candidate) {
                        domain = candidate;
                        host_only = false;
                    } else {
                        // Reject cookies scoped to an unrelated domain.
                        return false;
                    }
                } else if k.eq_ignore_ascii_case("path") && v.starts_with('/') {
                    path = v.to_owned();
                } else if k.eq_ignore_ascii_case("max-age") {
                    if let Ok(seconds) = v.parse::<i64>() {
                        max_age = Some(if seconds <= 0 {
                            0
                        } else {
                            now.saturating_add(seconds)
                        });
                    }
                } else if k.eq_ignore_ascii_case("expires")
                    && let Some(ts) = parse_cookie_date(v)
                {
                    expires_at = Some(ts);
                }
            } else if attr.eq_ignore_ascii_case("secure") {
                secure = true;
            } else if attr.eq_ignore_ascii_case("httponly") {
                http_only = true;
            }
        }

        // RFC 6265 §5.3: Max-Age takes precedence over Expires.
        let effective_expiry = max_age.or(expires_at);
        self.upsert_cookie(
            StoredCookie {
                domain,
                path,
                name: name.to_owned(),
                value: value.to_owned(),
                expires_at: effective_expiry,
                secure,
                http_only,
                host_only,
            },
            now,
        )
    }

    pub(crate) fn cookie_header_for(&self, url: &Url, now: i64) -> Option<String> {
        let host = url.host_str()?.to_ascii_lowercase();
        let req_path = url.path();
        let is_https = url.scheme() == "https";
        let mut pairs = Vec::new();
        for cookie in &self.cookies {
            if cookie.expires_at.is_some_and(|exp| exp <= now) {
                continue;
            }
            if cookie.secure && !is_https {
                continue;
            }
            let host_ok = if cookie.host_only {
                host == cookie.domain
            } else {
                domain_matches(&host, &cookie.domain)
            };
            if !host_ok || !path_matches(req_path, &cookie.path) {
                continue;
            }
            pairs.push(format!("{}={}", cookie.name, cookie.value));
        }
        (!pairs.is_empty()).then(|| pairs.join("; "))
    }

    pub(crate) fn prune_expired(&mut self, now: i64) {
        self.cookies
            .retain(|cookie| cookie.expires_at.is_none_or(|exp| exp > now));
    }
}

fn domain_matches(host: &str, domain: &str) -> bool {
    if host == domain {
        return true;
    }
    host.len() > domain.len()
        && host.ends_with(domain)
        && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
}

fn path_matches(request_path: &str, cookie_path: &str) -> bool {
    if request_path == cookie_path || cookie_path == "/" {
        return true;
    }
    request_path.starts_with(cookie_path)
        && (cookie_path.ends_with('/')
            || request_path.as_bytes().get(cookie_path.len()) == Some(&b'/'))
}

/// Parse RFC 1123 (`Wed, 20 Jan 2027 04:29:34 GMT`) and RFC 850/Entra
/// (`Sun, 21-Mar-2027 04:29:08 GMT`) cookie expiry timestamps into Unix seconds.
fn parse_cookie_date(input: &str) -> Option<i64> {
    let rest = input
        .split_once(',')
        .map_or(input, |(_, after)| after)
        .trim();
    let tokens: Vec<&str> = rest
        .split(|c: char| c.is_ascii_whitespace() || c == '-')
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.len() < 4 {
        return None;
    }
    let day: i8 = tokens[0].parse().ok()?;
    let month: i8 = match tokens[1].to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let mut year: i16 = tokens[2].parse().ok()?;
    if (0..=69).contains(&year) {
        year += 2000;
    } else if (70..=99).contains(&year) {
        year += 1900;
    }
    let mut hms = tokens[3].split(':');
    let hour: i8 = hms.next()?.parse().ok()?;
    let minute: i8 = hms.next()?.parse().ok()?;
    let second: i8 = hms.next()?.parse().ok()?;
    let date = jiff::civil::date(year, month, day);
    let time = jiff::civil::time(hour, minute, second, 0);
    let ts = date
        .to_datetime(time)
        .to_zoned(jiff::tz::TimeZone::UTC)
        .ok()?;
    Some(ts.timestamp().as_second())
}

pub(crate) trait KeyStore {
    fn get(&self) -> Result<Option<[u8; KEY_LEN]>>;
    fn set(&self, key: &[u8; KEY_LEN]) -> Result<()>;
    fn delete(&self) -> Result<()>;
}

pub(crate) struct SystemKeyring;

fn run_async<F: std::future::Future>(future: F) -> Result<F::Output> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Error::Profile)?;
    Ok(rt.block_on(future))
}

impl KeyStore for SystemKeyring {
    fn get(&self) -> Result<Option<[u8; KEY_LEN]>> {
        run_async(async {
            let keyring = oo7::Keyring::new().await.map_err(|_| Error::Profile)?;
            keyring.unlock().await.map_err(|_| Error::Profile)?;
            let items = keyring
                .search_items(&KEYRING_ATTRS)
                .await
                .map_err(|_| Error::Profile)?;
            let Some(item) = items.into_iter().next() else {
                return Ok(None);
            };
            let secret = item.secret().await.map_err(|_| Error::Profile)?;
            let raw = Zeroizing::new(secret.as_bytes().to_vec());
            let decoded = Zeroizing::new(
                BASE64_STANDARD
                    .decode(raw.as_slice())
                    .map_err(|_| Error::Profile)?,
            );
            if decoded.len() != KEY_LEN {
                return Err(Error::Profile);
            }
            let mut key = [0u8; KEY_LEN];
            key.copy_from_slice(&decoded);
            Ok(Some(key))
        })?
    }

    fn set(&self, key: &[u8; KEY_LEN]) -> Result<()> {
        let encoded = Zeroizing::new(BASE64_STANDARD.encode(key));
        run_async(async {
            let keyring = oo7::Keyring::new().await.map_err(|_| Error::Profile)?;
            keyring.unlock().await.map_err(|_| Error::Profile)?;
            keyring
                .create_item(
                    KEYRING_LABEL,
                    &KEYRING_ATTRS,
                    oo7::Secret::text(encoded.as_str()),
                    true,
                )
                .await
                .map_err(|_| Error::Profile)
        })?
    }

    fn delete(&self) -> Result<()> {
        run_async(async {
            let Ok(keyring) = oo7::Keyring::new().await else {
                return Ok(());
            };
            let _ = keyring.unlock().await;
            let _ = keyring.delete(&KEYRING_ATTRS).await;
            Ok(())
        })?
    }
}

pub(crate) struct Vault<K> {
    root: PathBuf,
    keys: K,
    // Cache the keyring master key for the lifetime of this Vault so periodic
    // saves never hammer Secret Service over D-Bus on every HTTP response.
    key: Option<Zeroizing<[u8; KEY_LEN]>>,
}

impl Vault<SystemKeyring> {
    pub(crate) fn open() -> Result<Self> {
        Ok(Self::at(data_root()?, SystemKeyring))
    }
}

impl<K: KeyStore> Vault<K> {
    pub(crate) fn at(root: PathBuf, keys: K) -> Self {
        Self {
            root,
            keys,
            key: None,
        }
    }

    fn file_path(&self) -> PathBuf {
        self.root.join(FILE_NAME)
    }

    pub(crate) fn load(&mut self) -> Result<Option<VaultState>> {
        let path = self.file_path();
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Error::Profile),
        };
        checked_dir(&self.root)?;
        if !meta.is_file()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.permissions().mode() & 0o077 != 0
            || meta.len() > MAX_VAULT_BYTES
        {
            return Err(Error::Profile);
        }
        let key_bytes = match self.key.as_deref() {
            Some(cached) => Zeroizing::new(*cached),
            None => {
                let Some(found) = self.keys.get()? else {
                    return Ok(None);
                };
                Zeroizing::new(found)
            }
        };
        let bytes = fs::read(&path).map_err(|_| Error::Profile)?;
        let plaintext = decrypt(&key_bytes, &bytes)?;
        let state: VaultState =
            serde_json::from_slice(plaintext.as_slice()).map_err(|_| Error::Protocol)?;
        self.key = Some(key_bytes);
        Ok(Some(state))
    }

    pub(crate) fn save(&mut self, state: &VaultState) -> Result<()> {
        private_dir(&self.root)?;
        let key_bytes = if let Some(cached) = self.key.as_deref() {
            Zeroizing::new(*cached)
        } else {
            let loaded = match self.keys.get()? {
                Some(existing) => Zeroizing::new(existing),
                None => {
                    let mut fresh = Zeroizing::new([0u8; KEY_LEN]);
                    SystemRandom::new()
                        .fill(fresh.as_mut())
                        .map_err(|_| Error::Profile)?;
                    self.keys.set(&fresh)?;
                    fresh
                }
            };
            self.key = Some(loaded.clone());
            loaded
        };
        let plaintext = Zeroizing::new(serde_json::to_vec(state).map_err(|_| Error::Protocol)?);
        let ciphertext = encrypt(&key_bytes, plaintext.as_slice())?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.root).map_err(|_| Error::Profile)?;
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o600))
            .map_err(|_| Error::Profile)?;
        tmp.write_all(&ciphertext).map_err(|_| Error::Profile)?;
        tmp.as_file().sync_all().map_err(|_| Error::Profile)?;
        tmp.persist(self.file_path()).map_err(|_| Error::Profile)?;
        Ok(())
    }

    pub(crate) fn clear(&mut self) -> Result<()> {
        self.key = None;
        let path = self.file_path();
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => {
                checked_dir(&self.root)?;
                fs::remove_file(&path).map_err(|_| Error::Profile)?;
            }
            Ok(_) => return Err(Error::Profile),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(Error::Profile),
        }
        self.keys.delete()
    }
}

pub(crate) fn clear_system() -> Result<()> {
    Vault::open()?.clear()
}

fn data_root() -> Result<PathBuf> {
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/share"))
        })
        .ok_or(Error::Profile)?;
    Ok(base.join("rusty-outlook"))
}

fn encrypt(key_bytes: &[u8; KEY_LEN], plaintext: &[u8]) -> Result<Vec<u8>> {
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, key_bytes).map_err(|_| Error::Profile)?;
    let key = LessSafeKey::new(unbound);
    let mut nonce_bytes = [0u8; NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce_bytes)
        .map_err(|_| Error::Profile)?;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let mut in_out = plaintext.to_vec();
    key.seal_in_place_append_tag(nonce, Aad::from(HEADER.as_slice()), &mut in_out)
        .map_err(|_| Error::Profile)?;
    let mut out = Vec::with_capacity(HEADER.len() + NONCE_LEN + in_out.len());
    out.extend_from_slice(HEADER);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&in_out);
    Ok(out)
}

fn decrypt(key_bytes: &[u8; KEY_LEN], bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let min_len = HEADER.len() + NONCE_LEN + CHACHA20_POLY1305.tag_len();
    if bytes.len() < min_len || &bytes[..HEADER.len()] != HEADER {
        return Err(Error::Expired);
    }
    let nonce_bytes: [u8; NONCE_LEN] = bytes[HEADER.len()..HEADER.len() + NONCE_LEN]
        .try_into()
        .map_err(|_| Error::Expired)?;
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, key_bytes).map_err(|_| Error::Expired)?;
    let key = LessSafeKey::new(unbound);
    let mut buf = Zeroizing::new(bytes[HEADER.len() + NONCE_LEN..].to_vec());
    let plain_len = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(HEADER.as_slice()),
            buf.as_mut_slice(),
        )
        .map_err(|_| Error::Expired)?
        .len();
    buf.truncate(plain_len);
    Ok(buf)
}

fn private_dir(path: &Path) -> Result<()> {
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .map_err(|_| Error::Profile)?;
    checked_dir(path).map(drop)
}

fn checked_dir(path: &Path) -> Result<fs::Metadata> {
    let meta = path.symlink_metadata().map_err(|_| Error::Profile)?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.permissions().mode() & 0o077 != 0
    {
        return Err(Error::Profile);
    }
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::fs::File;
    use std::os::unix::fs::symlink;

    #[derive(Default)]
    struct MemoryKeyStore {
        key: RefCell<Option<[u8; KEY_LEN]>>,
        gets: RefCell<usize>,
        sets: RefCell<usize>,
    }

    impl KeyStore for MemoryKeyStore {
        fn get(&self) -> Result<Option<[u8; KEY_LEN]>> {
            *self.gets.borrow_mut() += 1;
            Ok(*self.key.borrow())
        }
        fn set(&self, key: &[u8; KEY_LEN]) -> Result<()> {
            *self.sets.borrow_mut() += 1;
            *self.key.borrow_mut() = Some(*key);
            Ok(())
        }
        fn delete(&self) -> Result<()> {
            *self.key.borrow_mut() = None;
            Ok(())
        }
    }

    #[test]
    fn offline_cache_needs_the_verified_account_mailbox_and_address() {
        let mut state = sample_state();
        let mail =
            outlook_core::Mailbox::new("Account".parse().unwrap(), "Mailbox".parse().unwrap());
        assert!(!state.matches_primary_mailbox(&mail, "alex@example.invalid"));
        state.primary_mailbox = Some((
            "Account".into(),
            "Mailbox".into(),
            "alex@example.invalid".into(),
        ));
        assert!(state.matches_primary_mailbox(&mail, "alex@example.invalid"));
        assert!(!state.matches_primary_mailbox(&mail, "other@example.invalid"));
        let other =
            outlook_core::Mailbox::new("Account".parse().unwrap(), "mailbox".parse().unwrap());
        assert!(!state.matches_primary_mailbox(&other, "alex@example.invalid"));
    }

    fn sample_state() -> VaultState {
        VaultState {
            origin: "https://outlook.cloud.microsoft".into(),
            tenant_id: Some("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa".into()),
            address: Some("alex@example.invalid".into()),
            primary_mailbox: None,
            access_token: "synthetic-access-token".into(),
            access_expires_at: 1_800_000_000,
            refresh_token: "synthetic-refresh-token".into(),
            refresh_expires_at: 1_800_086_400,
            early_refresh_after: 0,
            anchor_mailbox: Some("smtp:alex@example.invalid".into()),
            owa_session_id: Some("11111111-1111-1111-1111-111111111111".into()),
            client_version: Some("20261211008.07".into()),
            user_agent: Some("Mozilla/5.0".into()),
            cookies: vec![StoredCookie {
                domain: "login.microsoftonline.com".into(),
                path: "/".into(),
                name: "ESTSAUTHPERSISTENT".into(),
                value: "synthetic-cookie".into(),
                expires_at: Some(1_807_776_000),
                secure: true,
                http_only: true,
                host_only: false,
            }],
        }
    }

    #[test]
    fn vault_encrypts_atomically_and_rejects_tampering_or_wrong_key() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rusty-outlook");
        let mut vault = Vault::at(root.clone(), MemoryKeyStore::default());
        assert!(vault.load().unwrap().is_none());

        let state = sample_state();
        vault.save(&state).unwrap();
        let gets_after_first_save = *vault.keys.gets.borrow();
        let sets_after_first_save = *vault.keys.sets.borrow();
        // Subsequent saves reuse the cached key without querying the keyring again.
        vault.save(&state).unwrap();
        assert_eq!(*vault.keys.gets.borrow(), gets_after_first_save);
        assert_eq!(*vault.keys.sets.borrow(), sets_after_first_save);
        let path = root.join(FILE_NAME);
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        assert_eq!(fs::metadata(&root).unwrap().permissions().mode() & 0o077, 0);
        let raw = fs::read(&path).unwrap();
        assert!(
            !raw.windows(state.access_token.len())
                .any(|w| w == state.access_token.as_bytes())
        );
        assert!(
            !raw.windows(state.refresh_token.len())
                .any(|w| w == state.refresh_token.as_bytes())
        );
        assert_eq!(vault.load().unwrap().as_ref(), Some(&state));

        // Flip a ciphertext byte -> fails closed.
        let mut tampered = raw.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xff;
        fs::write(&path, &tampered).unwrap();
        assert_eq!(vault.load().err(), Some(Error::Expired));

        // Flip version header (AAD) -> fails closed.
        let mut bad_header = raw.clone();
        bad_header[4] = 2;
        fs::write(&path, &bad_header).unwrap();
        assert_eq!(vault.load().err(), Some(Error::Expired));

        // Restore valid ciphertext, swap key on a fresh Vault -> fails closed.
        fs::write(&path, &raw).unwrap();
        vault.keys.set(&[7u8; KEY_LEN]).unwrap();
        vault.key = None;
        assert_eq!(vault.load().err(), Some(Error::Expired));

        // Clear removes both file and key.
        vault.clear().unwrap();
        assert!(!path.exists());
        assert!(vault.keys.get().unwrap().is_none());
    }

    #[test]
    fn vault_refuses_symlinks_and_world_readable_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rusty-outlook");
        let mut vault = Vault::at(root.clone(), MemoryKeyStore::default());
        vault.save(&sample_state()).unwrap();
        let path = root.join(FILE_NAME);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(vault.load().err(), Some(Error::Profile));

        fs::remove_file(&path).unwrap();
        let target = dir.path().join("other");
        File::create(&target).unwrap();
        symlink(&target, &path).unwrap();
        assert_eq!(vault.load().err(), Some(Error::Profile));
        assert_eq!(vault.clear().err(), Some(Error::Profile));
    }

    #[test]
    fn set_cookie_parses_entra_and_owa_dates_scopes_and_deletions() {
        let mut state = sample_state();
        state.cookies.clear();
        let now = 1_797_827_348; // 2026-12-21T04:29:08Z

        // Entra hyphenated RFC 850 style date + leading dot domain
        state.apply_set_cookie(
            "login.microsoftonline.com",
            "ESTSAUTHPERSISTENT=tok1; domain=.login.microsoftonline.com; expires=Sun, 21-Mar-2027 04:29:08 GMT; path=/; secure; HttpOnly; SameSite=None",
            now,
        );
        // OWA space-separated RFC 1123 style date + host-only
        assert!(state.apply_set_cookie(
            "outlook.cloud.microsoft",
            "OWAAppIdType=1; expires=Wed, 20 Jan 2027 04:29:34 GMT; path=/; secure; httponly",
            now,
        ));
        // A minor expiry bump on the same value should not trigger a vault rewrite.
        assert!(!state.apply_set_cookie(
            "outlook.cloud.microsoft",
            "OWAAppIdType=1; expires=Wed, 20 Jan 2027 04:29:39 GMT; path=/; secure; httponly",
            now + 5,
        ));
        // Cross-domain cookie must be rejected
        state.apply_set_cookie(
            "outlook.cloud.microsoft",
            "evil=1; domain=login.microsoftonline.com; path=/; secure",
            now,
        );

        let login_url =
            Url::parse("https://login.microsoftonline.com/common/oauth2/v2.0/authorize").unwrap();
        assert_eq!(
            state.cookie_header_for(&login_url, now).as_deref(),
            Some("ESTSAUTHPERSISTENT=tok1")
        );
        let sub_login = Url::parse("https://sub.login.microsoftonline.com/").unwrap();
        assert_eq!(
            state.cookie_header_for(&sub_login, now).as_deref(),
            Some("ESTSAUTHPERSISTENT=tok1")
        );
        let owa_url = Url::parse("https://outlook.cloud.microsoft/owa/service.svc").unwrap();
        assert_eq!(
            state.cookie_header_for(&owa_url, now).as_deref(),
            Some("OWAAppIdType=1")
        );
        // Host-only cookie must not leak to subdomain or plain HTTP
        let sub_owa = Url::parse("https://sub.outlook.cloud.microsoft/owa/").unwrap();
        assert!(state.cookie_header_for(&sub_owa, now).is_none());
        let plain_http = Url::parse("http://outlook.cloud.microsoft/owa/").unwrap();
        assert!(state.cookie_header_for(&plain_http, now).is_none());

        // Max-Age=0 deletes cookie
        state.apply_set_cookie(
            "outlook.cloud.microsoft",
            "OWAAppIdType=; Max-Age=0; path=/",
            now,
        );
        assert!(state.cookie_header_for(&owa_url, now).is_none());

        // Expired after 90 days
        let after_90d = parse_cookie_date("Sun, 21-Mar-2027 04:29:09 GMT").unwrap();
        assert!(state.cookie_header_for(&login_url, after_90d).is_none());
        state.prune_expired(after_90d);
        assert!(state.cookies.is_empty());
    }
}
