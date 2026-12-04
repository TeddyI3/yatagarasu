//! Local mail cache (SQLite), as Apple Mail and Thunderbird do: folders,
//! lists and messages already seen show up immediately, then the server is
//! synchronized in the background downloading only the differences.
//!
//! The file lives in `<cache_dir>/yatagarasu/mail.db` (folder 0700, file 0600).
//! It holds mail in plain text like the local folders of any client: it is
//! protected by the user's permissions and by disk encryption, if enabled.
//! If the database does not open the app works anyway, without a cache.
//!
//! Two connections: one writes (sync, prefetch), the other reads read-only.
//! With WAL the UI's reads never wait for background writes.
//!
//! Besides the cache: an FTS5 index for instant search, the references between
//! messages for offline conversations, and the AI triage (user data: it
//! survives cache schema changes).

use crate::mail::{Folder, MessagePage, MessageSummary};
use serde::{Deserialize, Serialize};
use rusqlite::{params, params_from_iter, Connection, OpenFlags, OptionalExtension};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicI64, Ordering},
        Mutex,
    },
};

/// Cap on cached message bodies (bytes on disk, compressed).
const MAX_BODY_BYTES: i64 = 1 << 30;
/// Schema version: if the file is older it is recreated (it is a cache, it is
/// rebuilt from the server).
const SCHEMA_VERSION: i64 = 3;
/// Since version 3 the file also holds the AI triage: on later schema changes
/// only the cache tables are recreated.
const FIRST_WITH_USER_DATA: i64 = 3;
/// Triage entries kept (the oldest are dropped).
const MAX_TRIAGE: i64 = 20_000;
/// `accessed` is updated on read only if older than this: true LRU without a
/// write for every opened message.
const ACCESS_RESOLUTION: i64 = 3600;
/// Maximum parameters per chunked query (`uid IN (…)`).
const CHUNK: usize = 500;

pub struct Cache {
    writer: Mutex<Option<Connection>>,
    /// read-only; `None` = reads go to the write connection (in-memory tests)
    reader: Mutex<Option<Connection>>,
    /// bytes of the bodies on disk, kept in memory: checking the cap needs no query
    body_bytes: AtomicI64,
}

const PRAGMAS: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 5000;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -16000;
PRAGMA secure_delete = FAST;
";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS folder_list (
    account TEXT PRIMARY KEY,
    json    TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS mailbox (
    account     TEXT NOT NULL,
    path        TEXT NOT NULL,
    uidvalidity INTEGER NOT NULL,
    total       INTEGER NOT NULL DEFAULT 0,
    uid_next    INTEGER,
    modseq      INTEGER,
    -- the cache holds exactly the first `top` messages (by UID) of the
    -- server, those with UID >= `low`, as they were at `uid_next`/`modseq`
    top         INTEGER NOT NULL DEFAULT 0,
    low         INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account, path)
);
CREATE TABLE IF NOT EXISTS summary (
    account  TEXT NOT NULL,
    path     TEXT NOT NULL,
    uid      INTEGER NOT NULL,
    date     INTEGER,
    seen     INTEGER NOT NULL DEFAULT 0,
    flagged  INTEGER NOT NULL DEFAULT 0,
    answered INTEGER NOT NULL DEFAULT 0,
    draft    INTEGER NOT NULL DEFAULT 0,
    json     TEXT NOT NULL,
    PRIMARY KEY (account, path, uid)
);
CREATE INDEX IF NOT EXISTS summary_by_date ON summary (account, path, date DESC, uid DESC);
CREATE TABLE IF NOT EXISTS body (
    account  TEXT NOT NULL,
    path     TEXT NOT NULL,
    uid      INTEGER NOT NULL,
    size     INTEGER NOT NULL,
    accessed INTEGER NOT NULL,
    raw      BLOB NOT NULL,
    PRIMARY KEY (account, path, uid)
);
CREATE INDEX IF NOT EXISTS body_by_accessed ON body (accessed, size);
-- own and quoted Message-IDs (In-Reply-To, References): local conversations
CREATE TABLE IF NOT EXISTS link (
    account TEXT NOT NULL,
    id      TEXT NOT NULL,
    path    TEXT NOT NULL,
    uid     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS link_by_id ON link (account, id);
CREATE INDEX IF NOT EXISTS link_by_msg ON link (account, path, uid);
-- instant search: subject, people, preview (without accents)
CREATE VIRTUAL TABLE IF NOT EXISTS summary_fts USING fts5(
    subject, people, preview,
    content = '', contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS summary_ai AFTER INSERT ON summary BEGIN
    INSERT INTO summary_fts (rowid, subject, people, preview) VALUES (new.rowid, FTS_FIELDS(new));
END;
CREATE TRIGGER IF NOT EXISTS summary_au AFTER UPDATE OF json ON summary BEGIN
    DELETE FROM summary_fts WHERE rowid = old.rowid;
    INSERT INTO summary_fts (rowid, subject, people, preview) VALUES (new.rowid, FTS_FIELDS(new));
END;
CREATE TRIGGER IF NOT EXISTS summary_ad AFTER DELETE ON summary BEGIN
    DELETE FROM summary_fts WHERE rowid = old.rowid;
    DELETE FROM link WHERE account = old.account AND path = old.path AND uid = old.uid;
END;
";

/// Index columns extracted from the summary JSON (inside the triggers).
const FTS_FIELDS: &str = "json_extract(new.json, '$.subject'),
    concat_ws(' ', json_extract(new.json, '$.from.name'), json_extract(new.json, '$.from.address'),
        (SELECT group_concat(concat_ws(' ', json_extract(value, '$.name'), json_extract(value, '$.address')), ' ')
           FROM json_each(new.json, '$.to'))),
    json_extract(new.json, '$.preview')";

/// User data, not cache: untouched on schema changes.
const USER_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS triage (
    account    TEXT NOT NULL,
    message_id TEXT NOT NULL,
    cat        TEXT NOT NULL,
    why        TEXT NOT NULL,
    updated    INTEGER NOT NULL,
    PRIMARY KEY (account, message_id)
);
CREATE INDEX IF NOT EXISTS triage_by_updated ON triage (updated);
";

/// Tables that can be rebuilt from the server (the triggers go away with `summary`).
const CACHE_TABLES: [&str; 6] = ["summary_fts", "link", "body", "summary", "mailbox", "folder_list"];

/// State of a folder at the last sync (see `mail::sync_page`).
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct MailboxState {
    pub total: u32,
    pub uid_next: Option<u32>,
    pub modseq: Option<u64>,
    pub top: u32,
    pub low: u32,
}

/// AI triage of a message (key: account + Message-ID).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TriageEntry {
    pub account: String,
    pub message_id: String,
    pub cat: String,
    pub why: String,
}

/// User text → FTS5 query: every word in quotes (no injected operators), as a
/// prefix, all required.
pub fn fts_query(q: &str) -> Option<String> {
    let terms: Vec<String> = q
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .take(12)
        .map(|w| format!("\"{}\"*", w.chars().filter(|c| !c.is_control()).collect::<String>().replace('"', "\"\"")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

pub fn default_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("yatagarasu").join("mail.db"))
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------- body compression ----------

const RAW: u8 = 0;
const DEFLATE: u8 = 1;

/// First byte: 0 = plain, 1 = deflate. Compressed only if it saves at least
/// 10% (emails with already compressed attachments stay as they are).
fn pack(raw: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::DeflateEncoder::new(Vec::with_capacity(raw.len() / 3 + 16), flate2::Compression::new(3));
    if enc.write_all(raw).is_ok()
        && let Ok(z) = enc.finish()
        && (z.len() as u64) * 10 < (raw.len() as u64) * 9
    {
        let mut out = Vec::with_capacity(z.len() + 1);
        out.push(DEFLATE);
        out.extend_from_slice(&z);
        return out;
    }
    let mut out = Vec::with_capacity(raw.len() + 1);
    out.push(RAW);
    out.extend_from_slice(raw);
    out
}

fn unpack(stored: Vec<u8>) -> Option<Vec<u8>> {
    match stored.first() {
        Some(&RAW) => Some(stored[1..].to_vec()),
        Some(&DEFLATE) => {
            let mut out = Vec::with_capacity(stored.len() * 3);
            flate2::read::DeflateDecoder::new(&stored[1..]).read_to_end(&mut out).ok()?;
            Some(out)
        }
        _ => None,
    }
}

/// `?, ?, ?` for an `IN (…)` query with `n` parameters, after the first `skip`.
fn placeholders(skip: usize, n: usize) -> String {
    (skip + 1..=skip + n).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",")
}

impl Cache {
    /// Empty, disabled cache (database not available).
    pub fn disabled() -> Self {
        Self { writer: Mutex::new(None), reader: Mutex::new(None), body_bytes: AtomicI64::new(0) }
    }

    pub fn open_default() -> Self {
        match default_path().map(|p| Self::open(&p)) {
            Some(Ok(c)) => c,
            _ => Self::disabled(),
        }
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            let mut b = std::fs::DirBuilder::new();
            b.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                b.mode(0o700);
            }
            b.create(dir).map_err(|e| e.to_string())?;
            // even if it already existed with looser permissions
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
            }
        }
        // old schema: without user data start again from a new file (so
        // auto_vacuum applies too), otherwise only the cache is rebuilt
        let mut old = SCHEMA_VERSION;
        if path.exists() {
            old = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .and_then(|c| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)))
                .unwrap_or(0);
            if old < FIRST_WITH_USER_DATA {
                for suffix in ["", "-wal", "-shm"] {
                    let mut p = path.as_os_str().to_owned();
                    p.push(suffix);
                    let _ = std::fs::remove_file(PathBuf::from(p));
                }
            }
        }
        // create the file already private before SQLite opens it
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let _ = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path);
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        let writer = Connection::open(path).map_err(|e| e.to_string())?;
        if old != SCHEMA_VERSION && old >= FIRST_WITH_USER_DATA {
            let drop: String = CACHE_TABLES.iter().map(|t| format!("DROP TABLE IF EXISTS {t};")).collect();
            writer.execute_batch(&drop).map_err(|e| e.to_string())?;
        }
        let cache = Self::init(writer)?;
        let reader = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .and_then(|c| {
                c.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA cache_size = -8000; PRAGMA query_only = ON;")?;
                Ok(c)
            })
            .ok();
        *cache.reader.lock().unwrap() = reader;
        Ok(cache)
    }

    #[cfg(test)]
    pub fn memory() -> Self {
        Self::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn init(conn: Connection) -> Result<Self, String> {
        // on a new file auto_vacuum must be set before creating the tables
        conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;").map_err(|e| e.to_string())?;
        conn.execute_batch(PRAGMAS).map_err(|e| e.to_string())?;
        conn.execute_batch(&SCHEMA.replace("FTS_FIELDS(new)", FTS_FIELDS)).map_err(|e| e.to_string())?;
        conn.execute_batch(USER_SCHEMA).map_err(|e| e.to_string())?;
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};")).map_err(|e| e.to_string())?;
        let total: i64 = conn.query_row("SELECT COALESCE(SUM(size), 0) FROM body", [], |r| r.get(0)).unwrap_or(0);
        Ok(Self { writer: Mutex::new(Some(conn)), reader: Mutex::new(None), body_bytes: AtomicI64::new(total) })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
        let guard = self.writer.lock().unwrap_or_else(|p| p.into_inner());
        f(guard.as_ref()?).ok()
    }

    /// Read from the read-only connection (or from the write one if missing).
    fn read<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
        {
            let guard = self.reader.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(c) = guard.as_ref() {
                return f(c).ok();
            }
        }
        self.with(f)
    }

    /// Write in a transaction: all or nothing, a single WAL commit.
    fn tx<T>(&self, f: impl FnOnce(&rusqlite::Transaction) -> rusqlite::Result<T>) -> Option<T> {
        let mut guard = self.writer.lock().unwrap_or_else(|p| p.into_inner());
        let conn = guard.as_mut()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).ok()?;
        let v = f(&tx).ok()?;
        tx.commit().ok()?;
        Some(v)
    }

    // ---------- folders ----------

    pub fn folders(&self, account: &str) -> Option<Vec<Folder>> {
        let json: String = self
            .read(|c| c.query_row("SELECT json FROM folder_list WHERE account = ?1", [account], |r| r.get(0)).optional())??;
        serde_json::from_str(&json).ok()
    }

    pub fn set_folders(&self, account: &str, folders: &[Folder]) {
        let Ok(json) = serde_json::to_string(folders) else { return };
        self.with(|c| c.execute("INSERT OR REPLACE INTO folder_list (account, json) VALUES (?1, ?2)", params![account, json]));
    }

    /// Updates the unread count of a folder in the saved list.
    pub fn set_folder_unread(&self, account: &str, path: &str, unread: u32) {
        let Some(mut folders) = self.folders(account) else { return };
        let Some(f) = folders.iter_mut().find(|f| f.path == path) else { return };
        if f.unread != unread {
            f.unread = unread;
            self.set_folders(account, &folders);
        }
    }

    // ---------- lists ----------

    /// Records the folder's UIDVALIDITY and returns the state of the last
    /// sync. If UIDVALIDITY changed the saved UIDs are no longer valid: the
    /// folder's cache is emptied.
    pub fn sync_mailbox(&self, account: &str, path: &str, uidvalidity: u32) -> MailboxState {
        let res = self.tx(|c| {
            let old = c
                .query_row(
                    "SELECT uidvalidity, total, uid_next, modseq, top, low FROM mailbox WHERE account = ?1 AND path = ?2",
                    [account, path],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            MailboxState {
                                total: r.get(1)?,
                                uid_next: r.get(2)?,
                                modseq: r.get::<_, Option<i64>>(3)?.map(|m| m as u64),
                                top: r.get(4)?,
                                low: r.get(5)?,
                            },
                        ))
                    },
                )
                .optional()?;
            match old {
                Some((v, st)) if v == uidvalidity as i64 => Ok((st, false)),
                old => {
                    let stale = old.is_some();
                    if stale {
                        c.execute("DELETE FROM summary WHERE account = ?1 AND path = ?2", [account, path])?;
                        c.execute("DELETE FROM body WHERE account = ?1 AND path = ?2", [account, path])?;
                    }
                    c.execute(
                        "INSERT OR REPLACE INTO mailbox (account, path, uidvalidity) VALUES (?1, ?2, ?3)",
                        params![account, path, uidvalidity],
                    )?;
                    Ok((MailboxState::default(), stale))
                }
            }
        });
        let (st, dropped) = res.unwrap_or_default();
        if dropped {
            self.recount();
        }
        st
    }

    /// State at the end of a sync (written only if everything went well).
    pub fn set_mailbox_state(&self, account: &str, path: &str, st: &MailboxState) {
        self.with(|c| {
            c.execute(
                "UPDATE mailbox SET total = ?3, uid_next = ?4, modseq = ?5, top = ?6, low = ?7 WHERE account = ?1 AND path = ?2",
                params![account, path, st.total, st.uid_next, st.modseq.map(|m| m as i64), st.top, st.low],
            )
        });
    }

    /// Cached messages with UID >= `low`, from the highest: the window
    /// `offset..offset+limit` by sequence number, without asking the server.
    pub fn window(&self, account: &str, path: &str, low: u32, offset: u32, limit: u32) -> Vec<MessageSummary> {
        self.read(|c| {
            let mut st = c.prepare_cached(
                "SELECT json, seen, flagged, answered, draft FROM summary WHERE account = ?1 AND path = ?2 AND uid >= ?3
                 ORDER BY uid DESC LIMIT ?4 OFFSET ?5",
            )?;
            let rows = st.query_map(params![account, path, low, limit, offset], |r| Self::summary_from_row(r, 0))?;
            Ok(rows.filter_map(|m| m.ok().flatten()).collect())
        })
        .unwrap_or_default()
    }

    fn summary_from_row(r: &rusqlite::Row, json_col: usize) -> rusqlite::Result<Option<MessageSummary>> {
        let json: String = r.get(json_col)?;
        let Ok(mut m) = serde_json::from_str::<MessageSummary>(&json) else { return Ok(None) };
        // the real flags are in the columns (updated without rewriting the JSON)
        m.seen = r.get::<_, i64>(json_col + 1)? != 0;
        m.flagged = r.get::<_, i64>(json_col + 2)? != 0;
        m.answered = r.get::<_, i64>(json_col + 3)? != 0;
        m.draft = r.get::<_, i64>(json_col + 4)? != 0;
        Ok(Some(m))
    }

    /// A page from the cache, newest first; `None` if the folder was never synced.
    pub fn page(&self, account: &str, path: &str, offset: u32, limit: u32) -> Option<MessagePage> {
        self.read(|c| {
            let Some(total) = c
                .query_row("SELECT total FROM mailbox WHERE account = ?1 AND path = ?2", [account, path], |r| r.get::<_, u32>(0))
                .optional()?
            else {
                return Ok(None);
            };
            let mut st = c.prepare_cached(
                "SELECT json, seen, flagged, answered, draft FROM summary WHERE account = ?1 AND path = ?2
                 ORDER BY date DESC, uid DESC LIMIT ?3 OFFSET ?4",
            )?;
            let messages = st
                .query_map(params![account, path, limit, offset], |r| Self::summary_from_row(r, 0))?
                .filter_map(|m| m.ok().flatten())
                .collect();
            Ok(Some(MessagePage { total, messages }))
        })?
    }

    pub fn summaries(&self, account: &str, path: &str, uids: &[u32]) -> HashMap<u32, MessageSummary> {
        let mut out = HashMap::new();
        for chunk in uids.chunks(CHUNK) {
            let sql = format!(
                "SELECT json, seen, flagged, answered, draft FROM summary WHERE account = ?1 AND path = ?2 AND uid IN ({})",
                placeholders(2, chunk.len())
            );
            let found: Vec<MessageSummary> = self
                .read(|c| {
                    let mut st = c.prepare_cached(&sql)?;
                    let args = [account.to_string(), path.to_string()].into_iter().chain(chunk.iter().map(u32::to_string));
                    let rows = st.query_map(params_from_iter(args), |r| Self::summary_from_row(r, 0))?;
                    Ok(rows.filter_map(|m| m.ok().flatten()).collect())
                })
                .unwrap_or_default();
            out.extend(found.into_iter().map(|m| (m.uid, m)));
        }
        out
    }

    pub fn summary(&self, account: &str, path: &str, uid: u32) -> Option<MessageSummary> {
        self.summaries(account, path, &[uid]).remove(&uid)
    }

    pub fn put_summaries(&self, account: &str, path: &str, list: &[MessageSummary]) {
        if list.is_empty() {
            return;
        }
        self.tx(|tx| {
            // UPSERT (not REPLACE): the row stays the same and the search
            // index triggers see an update, not a disappearance
            let mut st = tx.prepare_cached(
                "INSERT INTO summary (account, path, uid, date, seen, flagged, answered, draft, json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (account, path, uid) DO UPDATE SET date = excluded.date, seen = excluded.seen,
                   flagged = excluded.flagged, answered = excluded.answered, draft = excluded.draft, json = excluded.json",
            )?;
            let mut unlink = tx.prepare_cached("DELETE FROM link WHERE account = ?1 AND path = ?2 AND uid = ?3")?;
            let mut link = tx.prepare_cached("INSERT INTO link (account, id, path, uid) VALUES (?1, ?2, ?3, ?4)")?;
            for m in list {
                let Ok(json) = serde_json::to_string(m) else { continue };
                st.execute(params![account, path, m.uid, m.date, m.seen, m.flagged, m.answered, m.draft, json])?;
                unlink.execute(params![account, path, m.uid])?;
                let own = m.message_id.as_deref().map(|i| i.trim().trim_matches(['<', '>'])).filter(|i| !i.is_empty());
                for id in own.into_iter().chain(m.refs.iter().map(String::as_str)) {
                    link.execute(params![account, id, path, m.uid])?;
                }
            }
            Ok(())
        });
    }

    /// Updates only the flags (columns): no JSON to rewrite, date index intact.
    pub fn put_flags(&self, account: &str, path: &str, flags: &[(u32, bool, bool, bool)]) {
        if flags.is_empty() {
            return;
        }
        self.tx(|tx| {
            let mut st = tx.prepare_cached(
                "UPDATE summary SET seen = ?4, flagged = ?5, answered = ?6 WHERE account = ?1 AND path = ?2 AND uid = ?3",
            )?;
            for &(uid, seen, flagged, answered) in flags {
                st.execute(params![account, path, uid, seen, flagged, answered])?;
            }
            Ok(())
        });
    }

    /// Removes the messages of the window `lo..=hi` that the server no longer has.
    pub fn remove_missing(&self, account: &str, path: &str, lo: u32, hi: u32, present: &HashSet<u32>) {
        let removed = self.tx(|c| {
            let gone: Vec<u32> = {
                let mut st = c.prepare_cached("SELECT uid FROM summary WHERE account = ?1 AND path = ?2 AND uid BETWEEN ?3 AND ?4")?;
                st.query_map(params![account, path, lo, hi], |r| r.get::<_, u32>(0))?
                    .filter_map(Result::ok)
                    .filter(|u| !present.contains(u))
                    .collect()
            };
            for chunk in gone.chunks(CHUNK) {
                let args = || [account.to_string(), path.to_string()].into_iter().chain(chunk.iter().map(u32::to_string));
                let marks = placeholders(2, chunk.len());
                c.execute(&format!("DELETE FROM summary WHERE account = ?1 AND path = ?2 AND uid IN ({marks})"), params_from_iter(args()))?;
                c.execute(&format!("DELETE FROM body WHERE account = ?1 AND path = ?2 AND uid IN ({marks})"), params_from_iter(args()))?;
            }
            Ok(!gone.is_empty())
        });
        if removed == Some(true) {
            self.recount();
        }
    }

    pub fn remove(&self, account: &str, path: &str, uid: u32) {
        self.tx(|c| {
            c.execute("DELETE FROM summary WHERE account = ?1 AND path = ?2 AND uid = ?3", params![account, path, uid])?;
            c.execute("DELETE FROM body WHERE account = ?1 AND path = ?2 AND uid = ?3", params![account, path, uid])?;
            // the already synced window loses a message, if it was part of it
            c.execute(
                "UPDATE mailbox SET total = MAX(total - 1, 0), top = CASE WHEN ?3 >= low AND top > 0 THEN top - 1 ELSE top END
                 WHERE account = ?1 AND path = ?2",
                params![account, path, uid],
            )
        });
        self.recount();
    }

    /// Every cached message of the folder becomes read, and its unread count zero.
    pub fn mark_all_read(&self, account: &str, path: &str) {
        self.with(|c| c.execute("UPDATE summary SET seen = 1 WHERE account = ?1 AND path = ?2 AND seen = 0", params![account, path]));
        self.set_folder_unread(account, path, 0);
    }

    pub fn set_flag(&self, account: &str, path: &str, uid: u32, flag: &str, on: bool) {
        let col = match flag {
            "seen" => "seen",
            "flagged" => "flagged",
            "answered" => "answered",
            _ => return,
        };
        self.with(|c| {
            c.execute(
                &format!("UPDATE summary SET {col} = ?4 WHERE account = ?1 AND path = ?2 AND uid = ?3"),
                params![account, path, uid, on],
            )
        });
    }

    // ---------- local search and conversations ----------

    /// Instant search in the cache (subject, sender, recipients, preview).
    pub fn search(&self, account: &str, path: &str, query: &str, limit: u32) -> Vec<MessageSummary> {
        let Some(q) = fts_query(query) else { return vec![] };
        self.read(|c| {
            let mut st = c.prepare_cached(
                "SELECT s.json, s.seen, s.flagged, s.answered, s.draft FROM summary_fts f JOIN summary s ON s.rowid = f.rowid
                 WHERE summary_fts MATCH ?1 AND s.account = ?2 AND s.path = ?3
                 ORDER BY s.date DESC, s.uid DESC LIMIT ?4",
            )?;
            let rows = st.query_map(params![q, account, path, limit], |r| Self::summary_from_row(r, 0))?;
            Ok(rows.filter_map(|m| m.ok().flatten()).collect())
        })
        .unwrap_or_default()
    }

    /// Cached messages (from any folder) that are, or quote, one of the
    /// identifiers: the conversation without asking the server. A message
    /// present in several folders (Gmail) appears only once.
    pub fn thread(&self, account: &str, ids: &[String]) -> Vec<MessageSummary> {
        let ids: Vec<&str> = ids.iter().map(|i| i.trim().trim_matches(['<', '>'])).filter(|i| !i.is_empty()).take(CHUNK - 1).collect();
        if ids.is_empty() {
            return vec![];
        }
        let sql = format!(
            "SELECT DISTINCT s.json, s.seen, s.flagged, s.answered, s.draft, s.date, s.uid FROM link l
               JOIN summary s ON s.account = l.account AND s.path = l.path AND s.uid = l.uid
             WHERE l.account = ?1 AND l.id IN ({})
             ORDER BY s.date DESC, s.uid DESC LIMIT 200",
            placeholders(1, ids.len())
        );
        let found: Vec<MessageSummary> = self
            .read(|c| {
                let mut st = c.prepare_cached(&sql)?;
                let args = std::iter::once(account).chain(ids.iter().copied());
                let rows = st.query_map(params_from_iter(args), |r| Self::summary_from_row(r, 0))?;
                Ok(rows.filter_map(|m| m.ok().flatten()).collect())
            })
            .unwrap_or_default();
        let mut seen = HashSet::new();
        found
            .into_iter()
            .filter(|m| m.message_id.as_ref().is_none_or(|id| seen.insert(id.clone())))
            .take(50)
            .collect()
    }

    // ---------- AI triage ----------

    pub fn triage(&self, keys: &[(String, String)]) -> Vec<TriageEntry> {
        let mut out = Vec::new();
        for chunk in keys.chunks(CHUNK / 2) {
            let pairs: Vec<String> = (0..chunk.len()).map(|i| format!("(?{}, ?{})", 2 * i + 1, 2 * i + 2)).collect();
            let sql = format!(
                "SELECT account, message_id, cat, why FROM triage WHERE (account, message_id) IN (VALUES {})",
                pairs.join(",")
            );
            let found: Vec<TriageEntry> = self
                .read(|c| {
                    let mut st = c.prepare(&sql)?;
                    let args = chunk.iter().flat_map(|(a, m)| [a.as_str(), m.as_str()]);
                    let rows = st.query_map(params_from_iter(args), |r| {
                        Ok(TriageEntry { account: r.get(0)?, message_id: r.get(1)?, cat: r.get(2)?, why: r.get(3)? })
                    })?;
                    Ok(rows.filter_map(Result::ok).collect())
                })
                .unwrap_or_default();
            out.extend(found);
        }
        out
    }

    pub fn put_triage(&self, entries: &[TriageEntry]) {
        if entries.is_empty() {
            return;
        }
        let t = now();
        self.tx(|tx| {
            let mut st = tx.prepare_cached(
                "INSERT OR REPLACE INTO triage (account, message_id, cat, why, updated) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for e in entries {
                st.execute(params![e.account, e.message_id, e.cat, e.why, t])?;
            }
            tx.execute(
                "DELETE FROM triage WHERE rowid IN (SELECT rowid FROM triage ORDER BY updated DESC LIMIT -1 OFFSET ?1)",
                [MAX_TRIAGE],
            )?;
            Ok(())
        });
    }

    // ---------- bodies ----------

    pub fn body(&self, account: &str, path: &str, uid: u32) -> Option<Vec<u8>> {
        let (stored, accessed): (Vec<u8>, i64) = self.read(|c| {
            c.query_row(
                "SELECT raw, accessed FROM body WHERE account = ?1 AND path = ?2 AND uid = ?3",
                params![account, path, uid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })??;
        let t = now();
        if t - accessed > ACCESS_RESOLUTION {
            self.with(|c| c.execute("UPDATE body SET accessed = ?4 WHERE account = ?1 AND path = ?2 AND uid = ?3", params![account, path, uid, t]));
        }
        unpack(stored)
    }

    /// Body and flags in a single read (opening a message from the cache).
    pub fn body_with_flags(&self, account: &str, path: &str, uid: u32) -> Option<(Vec<u8>, bool, bool, bool)> {
        let flags: (bool, bool, bool) = self.read(|c| {
            c.query_row(
                "SELECT s.seen, s.flagged, s.draft FROM summary s JOIN body b
                   ON b.account = s.account AND b.path = s.path AND b.uid = s.uid
                 WHERE s.account = ?1 AND s.path = ?2 AND s.uid = ?3",
                params![account, path, uid],
                |r| Ok((r.get::<_, i64>(0)? != 0, r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0)),
            )
            .optional()
        })??;
        let raw = self.body(account, path, uid)?;
        Some((raw, flags.0, flags.1, flags.2))
    }

    pub fn put_body(&self, account: &str, path: &str, uid: u32, raw: &[u8]) {
        self.put_bodies(account, path, &[(uid, raw)]);
    }

    /// Saves several bodies in a transaction (compressed), then checks the
    /// space cap without queries: the total is kept in memory.
    pub fn put_bodies(&self, account: &str, path: &str, bodies: &[(u32, &[u8])]) {
        if bodies.is_empty() {
            return;
        }
        // compression outside the database lock
        let packed: Vec<(u32, Vec<u8>)> = bodies.iter().map(|(u, raw)| (*u, pack(raw))).collect();
        let t = now();
        let delta = self.tx(|tx| {
            let mut delta = 0i64;
            let mut old = tx.prepare_cached("SELECT size FROM body WHERE account = ?1 AND path = ?2 AND uid = ?3")?;
            let mut put = tx.prepare_cached(
                "INSERT OR REPLACE INTO body (account, path, uid, size, accessed, raw) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (uid, data) in &packed {
                let prev: i64 = old.query_row(params![account, path, uid], |r| r.get(0)).optional()?.unwrap_or(0);
                put.execute(params![account, path, uid, data.len() as i64, t, data])?;
                delta += data.len() as i64 - prev;
            }
            Ok(delta)
        });
        if let Some(d) = delta {
            let total = self.body_bytes.fetch_add(d, Ordering::Relaxed) + d;
            if total > MAX_BODY_BYTES {
                // a bit below the cap, so as not to clean up on every write
                self.trim(MAX_BODY_BYTES / 10 * 9);
            }
        }
    }

    /// Among `uids`, those whose body is not cached yet.
    pub fn missing_bodies(&self, account: &str, path: &str, uids: &[u32]) -> Vec<u32> {
        let mut have = HashSet::new();
        for chunk in uids.chunks(CHUNK) {
            let sql = format!("SELECT uid FROM body WHERE account = ?1 AND path = ?2 AND uid IN ({})", placeholders(2, chunk.len()));
            let found: Vec<u32> = self
                .read(|c| {
                    let mut st = c.prepare_cached(&sql)?;
                    let args = [account.to_string(), path.to_string()].into_iter().chain(chunk.iter().map(u32::to_string));
                    let rows = st.query_map(params_from_iter(args), |r| r.get::<_, u32>(0))?;
                    Ok(rows.filter_map(Result::ok).collect())
                })
                .unwrap_or_default();
            have.extend(found);
        }
        uids.iter().copied().filter(|u| !have.contains(u)).collect()
    }

    /// Drops the least recently used bodies until the total goes below `max`
    /// bytes: one transaction, chunked deletes, space given back to the
    /// filesystem with `incremental_vacuum`.
    pub fn trim(&self, max: i64) {
        let total = self.body_bytes.load(Ordering::Relaxed);
        if total <= max {
            return;
        }
        self.tx(|c| {
            let mut excess = total - max;
            let victims: Vec<i64> = {
                // index (accessed, size): no reading of the bodies
                let mut st = c.prepare("SELECT rowid, size FROM body ORDER BY accessed ASC")?;
                let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
                let mut v = Vec::new();
                for row in rows {
                    if excess <= 0 {
                        break;
                    }
                    let (id, size) = row?;
                    excess -= size;
                    v.push(id);
                }
                v
            };
            for chunk in victims.chunks(CHUNK) {
                c.execute(&format!("DELETE FROM body WHERE rowid IN ({})", placeholders(0, chunk.len())), params_from_iter(chunk))?;
            }
            Ok(())
        });
        self.recount();
        self.with(|c| c.execute_batch("PRAGMA incremental_vacuum(2000);"));
    }

    /// Recomputes the total of the bodies (after bulk deletes).
    fn recount(&self) {
        if let Some(t) = self.with(|c| c.query_row("SELECT COALESCE(SUM(size), 0) FROM body", [], |r| r.get::<_, i64>(0))) {
            self.body_bytes.store(t, Ordering::Relaxed);
        }
    }

    /// Forgets everything about an account (removed or server changed).
    pub fn purge_account(&self, account: &str) {
        self.tx(|c| {
            for t in ["folder_list", "mailbox", "summary", "body", "link", "triage"] {
                c.execute(&format!("DELETE FROM {t} WHERE account = ?1"), [account])?;
            }
            Ok(())
        });
        self.recount();
        // secure_delete already zeroed the pages; here the space is given back
        self.with(|c| c.execute_batch("PRAGMA incremental_vacuum;"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(uid: u32, date: i64) -> MessageSummary {
        MessageSummary {
            account: String::new(),
            folder: "INBOX".into(),
            uid,
            message_id: Some(format!("m{uid}@x")),
            subject: format!("subject {uid}"),
            from: None,
            to: vec![],
            date: Some(date),
            preview: String::new(),
            seen: false,
            flagged: false,
            answered: false,
            has_attachments: false,
            size: 100,
            draft: false,
            refs: vec![],
        }
    }

    fn synced(c: &Cache, account: &str, path: &str, validity: u32, total: u32) {
        c.sync_mailbox(account, path, validity);
        c.set_mailbox_state(account, path, &MailboxState { total, ..Default::default() });
    }

    #[test]
    fn pages_flags_and_removals() {
        let c = Cache::memory();
        assert!(c.page("a", "INBOX", 0, 10).is_none(), "folder never synced");
        synced(&c, "a", "INBOX", 7, 3);
        c.put_summaries("a", "INBOX", &[msg(1, 100), msg(2, 300), msg(3, 200)]);
        let p = c.page("a", "INBOX", 0, 2).unwrap();
        assert_eq!(p.total, 3);
        assert_eq!(p.messages.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![2, 3]);

        c.set_flag("a", "INBOX", 2, "seen", true);
        assert!(c.summary("a", "INBOX", 2).unwrap().seen);
        c.put_flags("a", "INBOX", &[(3, false, true, true)]);
        let m3 = c.summary("a", "INBOX", 3).unwrap();
        assert!(m3.flagged && m3.answered && !m3.seen);

        c.put_body("a", "INBOX", 1, b"raw");
        assert_eq!(c.missing_bodies("a", "INBOX", &[1, 2]), vec![2]);
        c.remove_missing("a", "INBOX", 1, 3, &HashSet::from([2, 3]));
        assert!(c.summary("a", "INBOX", 1).is_none());
        assert!(c.body("a", "INBOX", 1).is_none());

        // same UIDVALIDITY: nothing lost; different: folder emptied
        synced(&c, "a", "INBOX", 7, 2);
        assert_eq!(c.page("a", "INBOX", 0, 10).unwrap().messages.len(), 2);
        synced(&c, "a", "INBOX", 8, 0);
        assert!(c.page("a", "INBOX", 0, 10).unwrap().messages.is_empty());
    }

    #[test]
    fn many_uids_in_batches() {
        let c = Cache::memory();
        let list: Vec<MessageSummary> = (1..=1200).map(|u| msg(u, u as i64)).collect();
        c.put_summaries("a", "INBOX", &list);
        let uids: Vec<u32> = (1..=1300).collect();
        assert_eq!(c.summaries("a", "INBOX", &uids).len(), 1200);
        assert_eq!(c.missing_bodies("a", "INBOX", &uids).len(), 1300);
        c.remove_missing("a", "INBOX", 1, u32::MAX, &(1..=600).collect());
        assert_eq!(c.summaries("a", "INBOX", &uids).len(), 600);
    }

    /// Pseudo-random bytes (xorshift): incompressible like an already compressed attachment.
    fn noise(seed: u64, n: usize) -> Vec<u8> {
        let mut x = seed | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn bodies_are_compressed_and_round_trip() {
        let c = Cache::memory();
        let text = "Hi Mario, this is a very repetitive newsletter. ".repeat(2000);
        c.put_body("a", "INBOX", 1, text.as_bytes());
        let stored: i64 = c.with(|db| db.query_row("SELECT size FROM body WHERE uid = 1", [], |r| r.get(0))).unwrap();
        assert!(stored * 5 < text.len() as i64, "compressed: {stored} of {}", text.len());
        assert_eq!(c.body("a", "INBOX", 1).unwrap(), text.as_bytes());
        // already compressed (random) data: stored as it is
        let random = noise(7, 5000);
        c.put_body("a", "INBOX", 2, &random);
        assert_eq!(c.body("a", "INBOX", 2).unwrap(), random);
        assert_eq!(c.body_bytes.load(Ordering::Relaxed), stored + 5001);
    }

    #[test]
    fn body_and_flags_in_one_read() {
        let c = Cache::memory();
        let mut m = msg(4, 1);
        m.flagged = true;
        c.put_summaries("a", "INBOX", &[m]);
        assert!(c.body_with_flags("a", "INBOX", 4).is_none(), "no body");
        c.put_body("a", "INBOX", 4, b"From: x\r\n\r\nciao");
        let (raw, seen, flagged, draft) = c.body_with_flags("a", "INBOX", 4).unwrap();
        assert_eq!(raw, b"From: x\r\n\r\nciao");
        assert!(!seen && flagged && !draft);
    }

    #[test]
    fn trim_drops_least_recently_used() {
        let c = Cache::memory();
        c.put_body("a", "INBOX", 1, &noise(1, 100));
        c.put_body("a", "INBOX", 2, &noise(2, 100));
        c.with(|db| db.execute("UPDATE body SET accessed = 1 WHERE uid = 1", []));
        c.trim(150);
        assert!(c.body("a", "INBOX", 1).is_none());
        assert!(c.body("a", "INBOX", 2).is_some());
        assert_eq!(c.body_bytes.load(Ordering::Relaxed), 101);
    }

    #[test]
    fn purge_forgets_account() {
        let c = Cache::memory();
        c.set_folders("a", &[]);
        synced(&c, "a", "INBOX", 1, 1);
        c.put_summaries("a", "INBOX", &[msg(1, 1)]);
        c.put_body("a", "INBOX", 1, b"x");
        c.put_triage(&[TriageEntry { account: "a".into(), message_id: "m1@x".into(), cat: "work".into(), why: String::new() }]);
        c.purge_account("a");
        assert!(c.triage(&[("a".into(), "m1@x".into())]).is_empty());
        assert!(c.search("a", "INBOX", "subject", 10).is_empty());
        assert!(c.folders("a").is_none());
        assert!(c.page("a", "INBOX", 0, 10).is_none());
        assert_eq!(c.body_bytes.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn mailbox_state_and_window() {
        let c = Cache::memory();
        assert_eq!(c.sync_mailbox("a", "INBOX", 5), MailboxState::default());
        let st = MailboxState { total: 4, uid_next: Some(11), modseq: Some(900), top: 3, low: 8 };
        c.set_mailbox_state("a", "INBOX", &st);
        assert_eq!(c.sync_mailbox("a", "INBOX", 5), st);
        c.put_summaries("a", "INBOX", &[msg(7, 4), msg(8, 1), msg(9, 3), msg(10, 2)]);
        let w: Vec<u32> = c.window("a", "INBOX", 8, 1, 5).iter().map(|m| m.uid).collect();
        assert_eq!(w, vec![9, 8], "by UID from the highest, only from `low` up");
        // a message removed inside the window shortens it, outside it does not
        c.remove("a", "INBOX", 9);
        assert_eq!(c.sync_mailbox("a", "INBOX", 5).top, 2);
        c.remove("a", "INBOX", 7);
        assert_eq!(c.sync_mailbox("a", "INBOX", 5).top, 2);
        // different UIDVALIDITY: state reset
        assert_eq!(c.sync_mailbox("a", "INBOX", 6), MailboxState::default());
    }

    #[test]
    fn local_search_follows_the_cache() {
        let c = Cache::memory();
        let mut a = msg(1, 10);
        a.subject = "November invoice".into();
        a.from = Some(crate::mail::Contact { name: Some("Luisa Bianchi".into()), address: "luisa@example.it".into() });
        a.preview = "The café is open".into();
        let mut b = msg(2, 20);
        b.subject = "Meeting".into();
        b.to = vec![crate::mail::Contact { name: None, address: "paolo.verdi@company.com".into() }];
        c.put_summaries("a", "INBOX", &[a.clone(), b]);
        let uids = |q: &str| c.search("a", "INBOX", q, 10).iter().map(|m| m.uid).collect::<Vec<_>>();
        assert_eq!(uids("invo"), vec![1], "prefix");
        assert_eq!(uids("luisa"), vec![1], "sender");
        assert_eq!(uids("cafe"), vec![1], "without accents");
        assert_eq!(uids("paolo.verdi"), vec![2], "recipients' address");
        assert_eq!(uids("invoice meeting"), Vec::<u32>::new(), "all the words");
        assert!(c.search("b", "INBOX", "invoice", 10).is_empty(), "only the given account");
        assert!(uids("\" OR * NEAR(").is_empty(), "no FTS syntax from the user");
        // updated and removed together with the summary
        a.subject = "Quote".into();
        c.put_summaries("a", "INBOX", &[a]);
        assert!(uids("invoice").is_empty());
        assert_eq!(uids("quote"), vec![1]);
        c.remove_missing("a", "INBOX", 1, 10, &HashSet::from([2]));
        assert!(uids("quote").is_empty());
    }

    #[test]
    fn conversation_from_the_cache() {
        let c = Cache::memory();
        let root = msg(1, 10);
        let mut reply = msg(7, 20);
        reply.folder = "Sent".into();
        reply.refs = vec!["m1@x".into()];
        let mut reply2 = msg(3, 30);
        reply2.refs = vec!["m1@x".into(), "m7@x".into()];
        c.put_summaries("a", "INBOX", &[root, reply2]);
        c.put_summaries("a", "Sent", &[reply]);
        // the same email in another folder (Gmail "All Mail")
        c.put_summaries("a", "All", &[msg(1, 10)]);
        let t: Vec<(String, u32)> = c.thread("a", &["<m1@x>".into()]).into_iter().map(|m| (m.folder, m.uid)).collect();
        assert_eq!(t.len(), 3, "{t:?}");
        assert!(t.contains(&("Sent".into(), 7)) && t.contains(&("INBOX".into(), 3)));
        assert!(c.thread("a", &["other@x".into()]).is_empty());
        c.remove("a", "Sent", 7);
        assert_eq!(c.thread("a", &["m7@x".into()]).len(), 1, "only who quotes it");
    }

    #[test]
    fn triage_is_stored() {
        let c = Cache::memory();
        let e = |id: &str, cat: &str| TriageEntry { account: "a".into(), message_id: id.into(), cat: cat.into(), why: "x".into() };
        c.put_triage(&[e("1@x", "work"), e("2@x", "newsletter")]);
        c.put_triage(&[e("1@x", "important")]);
        let mut got = c.triage(&[("a".into(), "1@x".into()), ("a".into(), "2@x".into()), ("a".into(), "3@x".into())]);
        got.sort_by(|a, b| a.message_id.cmp(&b.message_id));
        assert_eq!(got, vec![e("1@x", "important"), e("2@x", "newsletter")]);
    }

    #[cfg(unix)]
    #[test]
    fn file_is_private_and_old_schema_is_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let work = crate::ai::new_workdir().unwrap();
        let path = work.path().join("sub").join("mail.db");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        std::fs::set_permissions(path.parent().unwrap(), std::fs::Permissions::from_mode(0o755)).unwrap();
        // file with the v1 schema (no user_version)
        Connection::open(&path).unwrap().execute_batch("CREATE TABLE body (raw BLOB);").unwrap();
        let c = Cache::open(&path).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        c.put_body("a", "INBOX", 1, b"ok");
        // read from the read-only connection
        assert_eq!(c.body("a", "INBOX", 1).unwrap(), b"ok");
        assert!(c.reader.lock().unwrap().is_some());
        let mode: i64 = c.with(|db| db.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))).unwrap();
        assert_eq!(mode, 2, "incremental auto_vacuum");
        // future schema change: the cache is rebuilt, the triage stays
        c.put_triage(&[TriageEntry { account: "a".into(), message_id: "1@x".into(), cat: "work".into(), why: String::new() }]);
        c.with(|db| db.execute_batch("PRAGMA user_version = 99;"));
        drop(c);
        let c = Cache::open(&path).unwrap();
        assert!(c.body("a", "INBOX", 1).is_none());
        assert_eq!(c.triage(&[("a".into(), "1@x".into())]).len(), 1);
    }
}
