//! AEAD-encrypted live mailbox cache backed by the OS keyring (ADR 0018).
//! Stores a bounded, account-scoped mailbox snapshot at 0600 with zero
//! plaintext bytes or SQLite WAL/journal residue on disk.

use base64::prelude::*;
use outlook_core::{
    AccountId, Attachment, Body, Change, Checkpoint, Conversation, ConversationId,
    ConversationNode, FlagStatus, FolderId, FolderUpdate, InternetMessageId, Item, ItemId,
    ItemUpdate, Mailbox, MailboxId, MessageDetails, Position, Recipient, UnreadCounts,
};
use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    env,
    fs::{self, DirBuilder},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const FILE_NAME: &str = "mailbox.cache";
const HEADER: &[u8; 5] = b"ROCH\x01";
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
const MAX_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const KEYRING_LABEL: &str = "Rusty Outlook offline cache key";
const KEYRING_ATTRS: [(&str, &str); 2] = [("application", "rusty-outlook"), ("cache", "v1")];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheError {
    Io,
    Keyring,
    Corrupt,
}

pub type CacheResult<T> = std::result::Result<T, CacheError>;

pub trait CacheKeyStore {
    fn get(&self) -> CacheResult<Option<[u8; KEY_LEN]>>;
    fn set(&self, key: &[u8; KEY_LEN]) -> CacheResult<()>;
    fn delete(&self) -> CacheResult<()>;
}

pub struct SystemCacheKeyring;

fn run_async<F: std::future::Future>(future: F) -> CacheResult<F::Output> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| CacheError::Keyring)?;
    Ok(rt.block_on(future))
}

impl CacheKeyStore for SystemCacheKeyring {
    fn get(&self) -> CacheResult<Option<[u8; KEY_LEN]>> {
        run_async(async {
            let keyring = oo7::Keyring::new().await.map_err(|_| CacheError::Keyring)?;
            keyring.unlock().await.map_err(|_| CacheError::Keyring)?;
            let items = keyring
                .search_items(&KEYRING_ATTRS)
                .await
                .map_err(|_| CacheError::Keyring)?;
            let Some(item) = items.into_iter().next() else {
                return Ok(None);
            };
            let secret = item.secret().await.map_err(|_| CacheError::Keyring)?;
            let raw = Zeroizing::new(secret.as_bytes().to_vec());
            let decoded = Zeroizing::new(
                BASE64_STANDARD
                    .decode(raw.as_slice())
                    .map_err(|_| CacheError::Keyring)?,
            );
            if decoded.len() != KEY_LEN {
                return Err(CacheError::Keyring);
            }
            let mut key = [0u8; KEY_LEN];
            key.copy_from_slice(&decoded);
            Ok(Some(key))
        })?
    }

    fn set(&self, key: &[u8; KEY_LEN]) -> CacheResult<()> {
        let encoded = Zeroizing::new(BASE64_STANDARD.encode(key));
        run_async(async {
            let keyring = oo7::Keyring::new().await.map_err(|_| CacheError::Keyring)?;
            keyring.unlock().await.map_err(|_| CacheError::Keyring)?;
            keyring
                .create_item(
                    KEYRING_LABEL,
                    &KEYRING_ATTRS,
                    oo7::Secret::text(encoded.as_str()),
                    true,
                )
                .await
                .map_err(|_| CacheError::Keyring)
        })?
    }

    fn delete(&self) -> CacheResult<()> {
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

pub struct ProtectedCache<K = SystemCacheKeyring> {
    root: PathBuf,
    keys: K,
    key: Option<Zeroizing<[u8; KEY_LEN]>>,
}

impl ProtectedCache<SystemCacheKeyring> {
    pub fn open() -> CacheResult<Self> {
        Ok(Self::at(state_root()?, SystemCacheKeyring))
    }

    pub fn clear_system() {
        if let Ok(mut cache) = Self::open() {
            let _ = cache.clear();
        }
    }
}

impl<K: CacheKeyStore> ProtectedCache<K> {
    pub fn at(root: PathBuf, keys: K) -> Self {
        Self {
            root,
            keys,
            key: None,
        }
    }

    fn file_path(&self) -> PathBuf {
        self.root.join(FILE_NAME)
    }

    pub fn load(&mut self) -> CacheResult<Option<(Mailbox, String)>> {
        let path = self.file_path();
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(CacheError::Io),
        };
        checked_dir(&self.root)?;
        if !meta.is_file()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.permissions().mode() & 0o077 != 0
            || meta.len() > MAX_CACHE_BYTES
        {
            return Err(CacheError::Io);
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
        let bytes = fs::read(&path).map_err(|_| CacheError::Io)?;
        let plaintext = decrypt(&key_bytes, &bytes)?;
        let snapshot: CachedMailbox =
            serde_json::from_slice(plaintext.as_slice()).map_err(|_| CacheError::Corrupt)?;
        self.key = Some(key_bytes);
        let address = snapshot.address.clone();
        let mail = snapshot.into_mailbox().ok_or(CacheError::Corrupt)?;
        Ok(Some((mail, address)))
    }

    pub fn save(&mut self, mail: &Mailbox, address: &str) -> CacheResult<()> {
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
                        .map_err(|_| CacheError::Keyring)?;
                    self.keys.set(&fresh)?;
                    fresh
                }
            };
            self.key = Some(loaded.clone());
            loaded
        };
        let snapshot = CachedMailbox::from_mailbox(mail, address);
        let plaintext = Zeroizing::new(serde_json::to_vec(&snapshot).map_err(|_| CacheError::Io)?);
        let ciphertext = encrypt(&key_bytes, plaintext.as_slice())?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.root).map_err(|_| CacheError::Io)?;
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o600))
            .map_err(|_| CacheError::Io)?;
        tmp.write_all(&ciphertext).map_err(|_| CacheError::Io)?;
        tmp.as_file().sync_all().map_err(|_| CacheError::Io)?;
        tmp.persist(self.file_path()).map_err(|_| CacheError::Io)?;
        Ok(())
    }

    pub fn clear(&mut self) -> CacheResult<()> {
        self.key = None;
        let path = self.file_path();
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => {
                checked_dir(&self.root)?;
                fs::remove_file(&path).map_err(|_| CacheError::Io)?;
            }
            Ok(_) => return Err(CacheError::Io),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(CacheError::Io),
        }
        self.keys.delete()
    }
}

#[derive(Serialize, Deserialize)]
struct CachedMailbox {
    account: String,
    mailbox: String,
    address: String,
    synced_at: Option<u64>,
    active_folder: Option<String>,
    folders: Vec<CachedFolder>,
    threads: Vec<CachedThread>,
}

#[derive(Serialize, Deserialize)]
struct CachedFolder {
    id: String,
    name: Option<String>,
    parent: Option<String>,
    unread: Option<u32>,
    rows: Vec<CachedRow>,
    next_offset: Option<u32>,
    next_key: Option<String>,
    last_offset: Option<u32>,
    visited_keys: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct CachedRow {
    id: String,
    subject: String,
    sender: String,
    received_at: u64,
    preview: String,
    unread_in_folder: u32,
    unread_global: u32,
    has_attachments: bool,
    flag: u8,
    categories: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct CachedThread {
    id: String,
    sync_state: Option<String>,
    truncated: bool,
    unsupported: usize,
    nodes: Vec<CachedNode>,
    items: Vec<CachedItem>,
}

#[derive(Serialize, Deserialize)]
struct CachedNode {
    message: String,
    parent: Option<String>,
    root: Option<bool>,
    items: Vec<String>,
}

type AttachmentTuple = (Option<String>, String, Option<String>, Option<u64>, bool);

#[derive(Serialize, Deserialize)]
struct CachedItem {
    id: String,
    folder: Option<String>,
    sender: Option<String>,
    received_at: Option<u64>,
    preview: Option<String>,
    unique_body: Option<String>,
    normalized_body: Option<String>,
    from: Option<String>,
    reply_to: Option<Vec<(Option<String>, Option<String>)>>,
    to: Option<Vec<(Option<String>, Option<String>)>>,
    cc: Option<Vec<(Option<String>, Option<String>)>>,
    is_read: Option<bool>,
    is_draft: Option<bool>,
    attachments: Option<Vec<AttachmentTuple>>,
}

fn to_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn from_secs(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn body_text(body: Option<&Body>) -> Option<String> {
    match body {
        Some(Body::Text(s)) => Some(s.clone()),
        _ => None,
    }
}

fn map_participants(
    list: Option<&Vec<Recipient>>,
) -> Option<Vec<(Option<String>, Option<String>)>> {
    list.map(|v| {
        v.iter()
            .map(|p| (p.name.clone(), p.address.clone()))
            .collect()
    })
}

fn unmap_participants(
    list: Option<Vec<(Option<String>, Option<String>)>>,
) -> Option<Vec<Recipient>> {
    list.map(|v| {
        v.into_iter()
            .map(|(name, address)| Recipient { name, address })
            .collect()
    })
}

impl CachedMailbox {
    fn from_mailbox(mail: &Mailbox, address: &str) -> Self {
        let folders = mail
            .folders()
            .iter()
            .map(|f| {
                let cp = f.checkpoint();
                let (next_offset, next_key) = match &cp.next {
                    Some(Position::Offset(n)) => (Some(*n), None),
                    Some(Position::InstanceKey(k)) => (None, Some(k.clone())),
                    None => (None, None),
                };
                CachedFolder {
                    id: f.id.as_str().to_owned(),
                    name: f.name.clone(),
                    parent: f.parent.as_ref().map(|p| p.as_str().to_owned()),
                    unread: f.unread,
                    rows: f
                        .rows()
                        .iter()
                        .map(|r| CachedRow {
                            id: r.id.as_str().to_owned(),
                            subject: r.subject.clone(),
                            sender: r.sender.clone(),
                            received_at: to_secs(r.received_at),
                            preview: r.preview.clone(),
                            unread_in_folder: r.unread.in_folder,
                            unread_global: r.unread.global,
                            has_attachments: r.has_attachments,
                            flag: match r.flag {
                                FlagStatus::NotFlagged => 0,
                                FlagStatus::Flagged => 1,
                                FlagStatus::Complete => 2,
                            },
                            categories: r.categories.clone(),
                        })
                        .collect(),
                    next_offset,
                    next_key,
                    last_offset: cp.last_offset,
                    visited_keys: cp.visited_keys.iter().cloned().collect(),
                }
            })
            .collect();

        let threads = mail
            .threads()
            .map(|(id, t)| CachedThread {
                id: id.as_str().to_owned(),
                sync_state: t.sync_state.clone(),
                truncated: t.truncated,
                unsupported: t.unsupported,
                nodes: t
                    .nodes()
                    .iter()
                    .map(|n| CachedNode {
                        message: n.message.as_str().to_owned(),
                        parent: n.parent.as_ref().map(|p| p.as_str().to_owned()),
                        root: n.root,
                        items: n.items.iter().map(|i| i.as_str().to_owned()).collect(),
                    })
                    .collect(),
                items: t
                    .items()
                    .iter()
                    .map(|i: &Item| CachedItem {
                        id: i.id.as_str().to_owned(),
                        folder: i.folder.as_ref().map(|f| f.as_str().to_owned()),
                        sender: i.sender.clone(),
                        received_at: i.received_at.map(to_secs),
                        preview: i.preview.clone(),
                        unique_body: body_text(i.unique_body()),
                        normalized_body: body_text(i.normalized_body()),
                        from: i.details.from.clone(),
                        reply_to: map_participants(i.details.reply_to.as_ref()),
                        to: map_participants(i.details.to.as_ref()),
                        cc: map_participants(i.details.cc.as_ref()),
                        is_read: i.details.is_read,
                        is_draft: i.details.is_draft,
                        attachments: i.details.attachments.as_ref().map(|list| {
                            list.iter()
                                .map(|a| {
                                    (
                                        a.id.as_ref().map(|id| id.as_str().to_owned()),
                                        a.name.clone(),
                                        a.content_type.clone(),
                                        a.size,
                                        a.inline,
                                    )
                                })
                                .collect()
                        }),
                    })
                    .collect(),
            })
            .collect();

        Self {
            account: mail.account().as_str().to_owned(),
            mailbox: mail.id().as_str().to_owned(),
            address: address.to_owned(),
            synced_at: mail.synced_at.map(to_secs),
            active_folder: mail.active_folder().map(|f| f.id.as_str().to_owned()),
            folders,
            threads,
        }
    }

    fn into_mailbox(self) -> Option<Mailbox> {
        let account: AccountId = self.account.parse().ok()?;
        let mailbox_id: MailboxId = self.mailbox.parse().ok()?;
        let mut mail = Mailbox::new(account, mailbox_id);
        mail.synced_at = self.synced_at.map(from_secs);

        for f in self.folders {
            let id: FolderId = f.id.parse().ok()?;
            let parent = match f.parent {
                Some(p) => Change::Set(p.parse().ok()?),
                None => Change::Omitted,
            };
            mail.merge_folder(FolderUpdate {
                id: id.clone(),
                name: f.name,
                parent,
                unread: f.unread,
            });
            let mut rows = Vec::with_capacity(f.rows.len());
            for r in f.rows {
                rows.push(Conversation {
                    id: r.id.parse().ok()?,
                    subject: r.subject,
                    sender: r.sender,
                    received_at: from_secs(r.received_at),
                    preview: r.preview,
                    unread: UnreadCounts {
                        in_folder: r.unread_in_folder,
                        global: r.unread_global,
                    },
                    has_attachments: r.has_attachments,
                    flag: match r.flag {
                        1 => FlagStatus::Flagged,
                        2 => FlagStatus::Complete,
                        _ => FlagStatus::NotFlagged,
                    },
                    categories: r.categories,
                });
            }
            let next = match (f.next_offset, f.next_key) {
                (Some(n), _) => Some(Position::Offset(n)),
                (_, Some(k)) => Some(Position::InstanceKey(k)),
                (None, None) => None,
            };
            let cp = Checkpoint {
                next,
                last_offset: f.last_offset,
                visited_keys: f.visited_keys.into_iter().collect::<HashSet<_>>(),
            };
            mail.restore_view(&id, rows, cp);
        }

        if let Some(active) = self.active_folder.and_then(|s| s.parse::<FolderId>().ok()) {
            mail.select_folder(&active);
        }

        for t in self.threads {
            let cid: ConversationId = t.id.parse().ok()?;
            let thread = mail.thread_mut(cid);
            thread.sync_state = t.sync_state;
            thread.truncated = t.truncated;
            thread.unsupported = t.unsupported;
            for n in t.nodes {
                let message: InternetMessageId = n.message.parse().ok()?;
                let parent = n.parent.map(|p| p.parse()).transpose().ok()?;
                let items = n
                    .items
                    .into_iter()
                    .map(|i| i.parse::<ItemId>())
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .ok()?;
                thread.merge_node(ConversationNode {
                    message,
                    parent,
                    root: n.root,
                    items,
                });
            }
            let mut updates = Vec::with_capacity(t.items.len());
            for i in t.items {
                let attachments = i.attachments.map(|list| {
                    list.into_iter()
                        .map(|(id, name, content_type, size, inline)| Attachment {
                            id: id.and_then(|s| s.parse().ok()),
                            name,
                            content_type,
                            size,
                            inline,
                        })
                        .collect()
                });
                updates.push(Ok(ItemUpdate {
                    id: i.id.parse().ok()?,
                    folder: i.folder.map(|f| f.parse()).transpose().ok()?,
                    sender: i.sender,
                    received_at: i.received_at.map(from_secs),
                    preview: i.preview,
                    unique_body: i
                        .unique_body
                        .map(|s| Change::Set(Body::Text(s)))
                        .unwrap_or(Change::Omitted),
                    normalized_body: i
                        .normalized_body
                        .map(|s| Change::Set(Body::Text(s)))
                        .unwrap_or(Change::Omitted),
                    details: MessageDetails {
                        from: i.from,
                        reply_to: unmap_participants(i.reply_to),
                        to: unmap_participants(i.to),
                        cc: unmap_participants(i.cc),
                        is_read: i.is_read,
                        is_draft: i.is_draft,
                        attachments,
                    },
                }));
            }
            thread.merge(updates);
        }

        Some(mail)
    }
}

fn state_root() -> CacheResult<PathBuf> {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/state"))
        })
        .ok_or(CacheError::Io)?;
    Ok(base.join("rusty-outlook"))
}

fn encrypt(key_bytes: &[u8; KEY_LEN], plaintext: &[u8]) -> CacheResult<Vec<u8>> {
    let unbound =
        UnboundKey::new(&CHACHA20_POLY1305, key_bytes).map_err(|_| CacheError::Keyring)?;
    let key = LessSafeKey::new(unbound);
    let mut nonce_bytes = [0u8; NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce_bytes)
        .map_err(|_| CacheError::Keyring)?;
    let mut in_out = plaintext.to_vec();
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(HEADER.as_slice()),
        &mut in_out,
    )
    .map_err(|_| CacheError::Keyring)?;
    let mut out = Vec::with_capacity(HEADER.len() + NONCE_LEN + in_out.len());
    out.extend_from_slice(HEADER);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&in_out);
    Ok(out)
}

fn decrypt(key_bytes: &[u8; KEY_LEN], bytes: &[u8]) -> CacheResult<Zeroizing<Vec<u8>>> {
    let min_len = HEADER.len() + NONCE_LEN + CHACHA20_POLY1305.tag_len();
    if bytes.len() < min_len || &bytes[..HEADER.len()] != HEADER {
        return Err(CacheError::Corrupt);
    }
    let nonce_bytes: [u8; NONCE_LEN] = bytes[HEADER.len()..HEADER.len() + NONCE_LEN]
        .try_into()
        .map_err(|_| CacheError::Corrupt)?;
    let unbound =
        UnboundKey::new(&CHACHA20_POLY1305, key_bytes).map_err(|_| CacheError::Corrupt)?;
    let key = LessSafeKey::new(unbound);
    let mut buf = Zeroizing::new(bytes[HEADER.len() + NONCE_LEN..].to_vec());
    let plain_len = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(HEADER.as_slice()),
            buf.as_mut_slice(),
        )
        .map_err(|_| CacheError::Corrupt)?
        .len();
    buf.truncate(plain_len);
    Ok(buf)
}

fn private_dir(path: &Path) -> CacheResult<()> {
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .map_err(|_| CacheError::Io)?;
    checked_dir(path).map(drop)
}

fn checked_dir(path: &Path) -> CacheResult<fs::Metadata> {
    let meta = path.symlink_metadata().map_err(|_| CacheError::Io)?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.permissions().mode() & 0o077 != 0
    {
        return Err(CacheError::Io);
    }
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct MemCacheKeys(RefCell<Option<[u8; KEY_LEN]>>);
    impl CacheKeyStore for MemCacheKeys {
        fn get(&self) -> CacheResult<Option<[u8; KEY_LEN]>> {
            Ok(*self.0.borrow())
        }
        fn set(&self, key: &[u8; KEY_LEN]) -> CacheResult<()> {
            *self.0.borrow_mut() = Some(*key);
            Ok(())
        }
        fn delete(&self) -> CacheResult<()> {
            *self.0.borrow_mut() = None;
            Ok(())
        }
    }

    #[test]
    fn encrypted_cache_round_trips_offline_and_rejects_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rusty-outlook");
        let mut cache = ProtectedCache::at(root.clone(), MemCacheKeys::default());
        assert!(cache.load().unwrap().is_none());

        let mut mail = Mailbox::new("acct".parse().unwrap(), "mbox".parse().unwrap());
        mail.merge_folder(FolderUpdate {
            id: "In".parse().unwrap(),
            name: Some("Inbox".into()),
            parent: Change::Omitted,
            unread: Some(1),
        });
        mail.select_folder(&"In".parse().unwrap());
        mail.replace_page(
            vec![Conversation {
                id: "Ab".parse().unwrap(),
                subject: "Confidential Subject".into(),
                sender: "Alex".into(),
                received_at: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
                preview: "Secret preview".into(),
                unread: UnreadCounts {
                    in_folder: 1,
                    global: 1,
                },
                has_attachments: false,
                flag: FlagStatus::Flagged,
                categories: vec!["Urgent".into()],
            }],
            Some(Position::Offset(1)),
        );
        mail.thread_mut("Ab".parse().unwrap())
            .merge([Ok(ItemUpdate {
                id: "M1".parse().unwrap(),
                folder: Some("In".parse().unwrap()),
                sender: Some("Alex".into()),
                received_at: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
                preview: Some("Secret preview".into()),
                unique_body: Change::Set(Body::Text("Secret body text".into())),
                normalized_body: Change::Omitted,
                details: MessageDetails::default(),
            })]);

        cache.save(&mail, "alex@example.invalid").unwrap();
        let path = root.join(FILE_NAME);
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        let raw = fs::read(&path).unwrap();
        assert!(!raw.windows(16).any(|w| w == b"Secret body text"));
        assert!(!raw.windows(20).any(|w| w == b"Confidential Subject"));

        let (restored, addr) = cache.load().unwrap().unwrap();
        assert_eq!(addr, "alex@example.invalid");
        assert_eq!(restored.account().as_str(), "acct");
        let row = &restored.active_folder().unwrap().rows()[0];
        assert_eq!(row.subject, "Confidential Subject");
        assert_eq!(row.flag, FlagStatus::Flagged);
        assert_eq!(row.categories, vec!["Urgent"]);
        assert_eq!(
            restored.thread(&"Ab".parse().unwrap()).unwrap().items()[0].unique_body(),
            Some(&Body::Text("Secret body text".into()))
        );

        // Tamper ciphertext -> fails closed.
        let mut tampered = raw;
        let last = tampered.len() - 1;
        tampered[last] ^= 0x55;
        fs::write(&path, &tampered).unwrap();
        assert_eq!(cache.load().err(), Some(CacheError::Corrupt));

        cache.clear().unwrap();
        assert!(!path.exists());
        assert!(cache.keys.get().unwrap().is_none());
    }
}
