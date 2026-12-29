//! Synthetic snapshots only. The database has no session, network or browser API.
use outlook_core::{
    Body, Change, Checkpoint, Conversation, FolderUpdate, ItemUpdate, Mailbox, Position,
    UnreadCounts,
};
use rusqlite::{
    Connection, Error, OpenFlags, OptionalExtension, Result, TransactionBehavior, params,
};
mod protected;
pub use protected::{
    CacheError, CacheKeyStore, CacheResult, EventJournal, ProtectedCache, SystemCacheKeyring,
};

use std::{
    collections::HashSet,
    path::Path,
    str::FromStr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const V1: &str = include_str!("schema.sql");
const V2: &str = "
ALTER TABLE threads ADD COLUMN sync_state TEXT;
CREATE TABLE failures (
    scope INTEGER NOT NULL, conversation TEXT NOT NULL, item TEXT NOT NULL,
    UNIQUE(scope,conversation,item),
    FOREIGN KEY(scope,conversation) REFERENCES threads(scope,conversation) ON DELETE CASCADE
);
PRAGMA user_version=2;";

const V3: &str = "
CREATE TABLE nodes (
    scope INTEGER NOT NULL, conversation TEXT NOT NULL, message TEXT NOT NULL,
    parent TEXT, root INTEGER, items TEXT NOT NULL,
    UNIQUE(scope,conversation,message),
    FOREIGN KEY(scope,conversation) REFERENCES threads(scope,conversation) ON DELETE CASCADE
);
PRAGMA user_version=3;";

const V4: &str = "
ALTER TABLE items ADD COLUMN received INTEGER;
PRAGMA user_version=4;";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    All,
    Unread,
}
impl View {
    fn key(self) -> &'static str {
        match self {
            Self::All => "all/delivery-desc",
            Self::Unread => "unread/delivery-desc",
        }
    }
}

pub struct Store(Connection);

fn check_scope(account: &str, mailbox: &str) -> Result<()> {
    if matches!(account, "demo" | "demo-2") && matches!(mailbox, "primary" | "secondary") {
        Ok(())
    } else {
        Err(Error::InvalidQuery)
    }
}

fn parse<T: FromStr>(s: String) -> Result<T> {
    s.parse().map_err(|_| Error::InvalidQuery)
}

fn timestamp(time: SystemTime) -> Result<i64> {
    time.duration_since(UNIX_EPOCH)
        .map_err(|_| Error::InvalidQuery)?
        .as_nanos()
        .try_into()
        .map_err(|_| Error::InvalidQuery)
}

fn time(ns: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_nanos(ns)
}

fn encode(c: &Checkpoint) -> String {
    let (offset, key) = match &c.next {
        Some(Position::Offset(offset)) => (Some(*offset), None),
        Some(Position::InstanceKey(key)) => (None, Some(key)),
        None => (None, None),
    };
    serde_json::json!([offset, key, c.last_offset, c.visited_keys]).to_string()
}

fn decode(value: &str) -> Option<Checkpoint> {
    type Saved = (Option<u32>, Option<String>, Option<u32>, HashSet<String>);
    let (offset, key, last_offset, visited_keys) = serde_json::from_str::<Saved>(value).ok()?;
    let next = match (offset, key) {
        (Some(n), None) => Some(Position::Offset(n)),
        (None, Some(k)) => Some(Position::InstanceKey(k)),
        (None, None) => None,
        _ => return None,
    };
    Some(Checkpoint {
        next,
        last_offset,
        visited_keys,
    })
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.pragma_update(None, "foreign_keys", true)?;
        db.pragma_update(None, "trusted_schema", false)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            if tx.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                r.get::<_, u32>(0)
            })? != 0
            {
                return Err(Error::InvalidQuery);
            }
            tx.execute_batch(V1)?;
        }
        if version < 2 {
            tx.execute_batch(V2)?;
        }
        if version < 3 {
            tx.execute_batch(V3)?;
        }
        if version < 4 {
            tx.execute_batch(V4)?;
        }
        if version > 4 {
            return Err(Error::InvalidQuery);
        }
        tx.commit()?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        Ok(Self(db))
    }

    pub fn forget(&mut self, account: &str, mailbox: &str) -> Result<()> {
        check_scope(account, mailbox)?;
        self.0.execute(
            "DELETE FROM snapshots WHERE account=? AND mailbox=?",
            [account, mailbox],
        )?;
        Ok(())
    }

    /// The caller merges into a candidate in memory first. Replacing just this
    /// small synthetic scope keeps removals, order and cursors atomic.
    pub fn save(&mut self, mail: &Mailbox, view: View) -> Result<()> {
        let account = mail.account().as_str();
        let mailbox = mail.id().as_str();
        check_scope(account, mailbox)?;
        let active = mail.active_folder().ok_or(Error::InvalidQuery)?;
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM snapshots WHERE account=? AND mailbox=? AND view=?",
            [account, mailbox, view.key()],
        )?;
        tx.execute(
            "INSERT INTO snapshots(account,mailbox,view,active,synced) VALUES(?,?,?,?,?)",
            params![
                account,
                mailbox,
                view.key(),
                active.id.as_str(),
                mail.synced_at.map(timestamp).transpose()?
            ],
        )?;
        let scope = tx.last_insert_rowid();
        for f in mail.folders() {
            tx.execute(
                "INSERT INTO folders VALUES(?,?,?,?,?,?)",
                params![
                    scope,
                    f.id.as_str(),
                    f.name,
                    f.parent.as_ref().map(|p| p.as_str()),
                    f.unread,
                    encode(f.checkpoint())
                ],
            )?;
            for r in f.rows() {
                tx.execute(
                    "INSERT INTO summaries VALUES(?,?,?,?,?,?,?,?,?,?)",
                    params![
                        scope,
                        f.id.as_str(),
                        r.id.as_str(),
                        r.subject,
                        r.sender,
                        timestamp(r.received_at)?,
                        r.preview,
                        r.unread.in_folder,
                        r.unread.global,
                        r.has_attachments
                    ],
                )?;
            }
        }
        for (id, t) in mail.threads() {
            let cid = id.as_str();
            tx.execute(
                "INSERT INTO threads VALUES(?,?,?,?,?)",
                params![scope, cid, t.unsupported, t.truncated, t.sync_state],
            )?;
            for node in t.nodes() {
                let items =
                    serde_json::json!(node.items.iter().map(|i| i.as_str()).collect::<Vec<_>>())
                        .to_string();
                tx.execute(
                    "INSERT INTO nodes VALUES(?,?,?,?,?,?)",
                    params![
                        scope,
                        cid,
                        node.message.as_str(),
                        node.parent.as_ref().map(|p| p.as_str()),
                        node.root,
                        items
                    ],
                )?;
            }
            for failed in t.failed() {
                tx.execute(
                    "INSERT INTO failures VALUES(?,?,?)",
                    params![scope, cid, failed.as_str()],
                )?;
            }
            for i in t.items() {
                tx.execute(
                    "INSERT INTO items VALUES(?,?,?,?,?,?,?)",
                    params![
                        scope,
                        cid,
                        i.id.as_str(),
                        i.folder.as_ref().map(|p| p.as_str()),
                        i.sender,
                        i.preview,
                        i.received_at.map(timestamp).transpose()?
                    ],
                )?;
                for (slot, body) in [
                    ("unique", i.unique_body()),
                    ("normalized", i.normalized_body()),
                ] {
                    let (kind, value) = match body {
                        Some(Body::Text(t)) => ("text", t),
                        Some(Body::Html(h)) => ("html", h),
                        None => continue,
                    };
                    tx.execute(
                        "INSERT INTO bodies VALUES(?,?,?,?,?,?)",
                        params![scope, cid, i.id.as_str(), slot, kind, value],
                    )?;
                }
            }
        }
        tx.commit()
    }

    pub fn load(&mut self, account: &str, mailbox: &str, view: View) -> Result<Option<Mailbox>> {
        check_scope(account, mailbox)?;
        let tx = self.0.transaction()?;
        let Some((scope, active, synced)) = tx
            .query_row(
                "SELECT id,active,synced FROM snapshots WHERE account=? AND mailbox=? AND view=?",
                [account, mailbox, view.key()],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<u64>>(2)?,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(None);
        };
        let mut mail = Mailbox::new(parse(account.into())?, parse(mailbox.into())?);
        mail.synced_at = synced.map(time);
        load_folders(&tx, scope, &mut mail)?;
        load_threads(&tx, scope, &mut mail)?;
        if !mail.select_folder(&parse(active)?) {
            return Err(Error::InvalidQuery);
        }
        tx.commit()?;
        Ok(Some(mail))
    }
}

fn load_folders(db: &Connection, scope: i64, mail: &mut Mailbox) -> Result<()> {
    let mut folders = db.prepare(
        "SELECT folder,name,parent,unread,checkpoint FROM folders WHERE scope=? ORDER BY rowid",
    )?;
    let mut summaries=db.prepare("SELECT conversation,subject,sender,received,preview,unread,global_unread,attachments FROM summaries WHERE scope=? AND folder=? ORDER BY rowid")?;
    let mut fs = folders.query([scope])?;
    while let Some(f) = fs.next()? {
        let id: outlook_core::FolderId = parse(f.get(0)?)?;
        mail.merge_folder(FolderUpdate {
            id: id.clone(),
            name: f.get(1)?,
            parent: f
                .get::<_, Option<String>>(2)?
                .map(parse)
                .transpose()?
                .map(Change::Set)
                .unwrap_or_default(),
            unread: f.get(3)?,
        });
        let rows = summaries
            .query_map(params![scope, id.as_str()], |r| {
                Ok(Conversation {
                    id: parse(r.get(0)?)?,
                    subject: r.get(1)?,
                    sender: r.get(2)?,
                    received_at: time(r.get(3)?),
                    preview: r.get(4)?,
                    unread: UnreadCounts {
                        in_folder: r.get(5)?,
                        global: r.get(6)?,
                    },
                    has_attachments: r.get(7)?,
                    flag: outlook_core::FlagStatus::NotFlagged,
                    categories: Vec::new(),
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let saved = decode(&f.get::<_, String>(4)?);
        if saved.is_none() {
            mail.synced_at = None;
        }
        if !mail.restore_view(&id, rows, saved.unwrap_or_default()) {
            mail.synced_at = None;
        }
    }
    Ok(())
}

fn load_threads(db: &Connection, scope: i64, mail: &mut Mailbox) -> Result<()> {
    let mut threads = db.prepare(
        "SELECT conversation,unsupported,truncated,sync_state FROM threads WHERE scope=?",
    )?;
    let mut items=db.prepare("SELECT item,folder,sender,preview,received FROM items WHERE scope=? AND conversation=? ORDER BY rowid")?;
    let mut bodies=db.prepare("SELECT representation,format,content FROM bodies WHERE scope=? AND conversation=? AND item=?")?;
    let mut failures =
        db.prepare("SELECT item FROM failures WHERE scope=? AND conversation=? ORDER BY rowid")?;
    let mut nodes=db.prepare("SELECT message,parent,root,items FROM nodes WHERE scope=? AND conversation=? ORDER BY rowid")?;
    let mut ts = threads.query([scope])?;
    while let Some(r) = ts.next()? {
        let cid: String = r.get(0)?;
        let t = mail.thread_mut(parse(cid.clone())?);
        t.unsupported = r.get(1)?;
        t.truncated = r.get(2)?;
        t.sync_state = r
            .get::<_, Option<String>>(3)?
            .filter(|s| !s.trim().is_empty());
        let mut links = nodes.query(params![scope, cid])?;
        while let Some(n) = links.next()? {
            let ids: Vec<String> =
                serde_json::from_str(&n.get::<_, String>(3)?).map_err(|_| Error::InvalidQuery)?;
            t.merge_node(outlook_core::ConversationNode {
                message: parse(n.get(0)?)?,
                parent: n.get::<_, Option<String>>(1)?.map(parse).transpose()?,
                root: n.get(2)?,
                items: ids.into_iter().map(parse).collect::<Result<_>>()?,
            });
        }
        let mut rows = items.query(params![scope, cid])?;
        while let Some(i) = rows.next()? {
            let item: String = i.get(0)?;
            let mut update = ItemUpdate {
                details: Default::default(),
                id: parse(item.clone())?,
                folder: i.get::<_, Option<String>>(1)?.map(parse).transpose()?,
                sender: i.get(2)?,
                preview: i.get(3)?,
                received_at: i.get::<_, Option<u64>>(4)?.map(time),
                unique_body: Change::Omitted,
                normalized_body: Change::Omitted,
            };
            let mut slots = bodies.query(params![scope, cid, item])?;
            while let Some(slot) = slots.next()? {
                let body = match slot.get::<_, String>(1)?.as_str() {
                    "text" => Body::Text(slot.get(2)?),
                    "html" => Body::Html(slot.get(2)?),
                    _ => return Err(Error::InvalidQuery),
                };
                match slot.get::<_, String>(0)?.as_str() {
                    "unique" => update.unique_body = Change::Set(body),
                    "normalized" => update.normalized_body = Change::Set(body),
                    _ => return Err(Error::InvalidQuery),
                }
            }
            t.merge([Ok(update)]);
        }
        let mut failed = failures.query(params![scope, cid])?;
        while let Some(i) = failed.next()? {
            t.merge([Err(parse(i.get(0)?)?)]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
