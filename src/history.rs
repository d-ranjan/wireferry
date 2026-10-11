//! Conversation history in SQLite (`history.db` next to the config).
//!
//! * At startup the retention setting is applied (the only time anything is
//!   cleaned up), then the remembered devices are restored together with each
//!   one's latest item and unread count, for the device list.
//! * Conversations are loaded a page at a time when they are opened.
//! * A background thread stores whatever changed in memory about once a
//!   second, in one transaction, so the UI never waits on the disk.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, Local, TimeZone};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use crate::config::KeepHistory;
use crate::model::{
    Direction, Message, MessageRecord, Peer, Shared, Transfer, TransferRecord, lock,
};
use crate::search::{Hit, Query};

/// Items loaded per page when a conversation is opened or scrolled back.
pub const PAGE: usize = 50;
const SCHEMA_VERSION: i64 = 3;
const SCHEMA: &str = "
    CREATE TABLE peers (
        uuid  TEXT PRIMARY KEY,
        name  TEXT NOT NULL,
        os    TEXT NOT NULL DEFAULT '',
        addrs TEXT NOT NULL DEFAULT '[]'
    );
    CREATE TABLE transfers (
        id         TEXT PRIMARY KEY,
        peer       TEXT NOT NULL,
        direction  TEXT NOT NULL,
        title      TEXT NOT NULL,
        files      INTEGER NOT NULL,
        total      INTEGER NOT NULL,
        done       INTEGER NOT NULL,
        status     TEXT NOT NULL,
        error      TEXT,
        created    INTEGER NOT NULL,
        elapsed_ms INTEGER NOT NULL,
        location   TEXT,
        sources    TEXT NOT NULL DEFAULT '[]',
        seen       INTEGER NOT NULL,
        done_before INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX transfers_by_peer ON transfers (peer, created);
    CREATE TABLE messages (
        id        TEXT PRIMARY KEY,
        peer      TEXT NOT NULL,
        direction TEXT NOT NULL,
        text      TEXT NOT NULL,
        created   INTEGER NOT NULL,
        status    TEXT NOT NULL,
        error     TEXT,
        seen      INTEGER NOT NULL,
        edited    INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX messages_by_peer ON messages (peer, created);
";

enum Op {
    MarkSeen(String),
    Clear(String),
    /// Delete one message (`false`) or transfer (`true`) by id.
    Forget {
        transfer: bool,
        id: String,
    },
    Flush(Sender<()>),
}

/// Result of loading part of a conversation.
pub struct Page {
    /// Creation time of the oldest item loaded; pass it to load the next page.
    pub oldest: Option<DateTime<Local>>,
    /// Whether older items remain in the database.
    pub more: bool,
}

pub struct History {
    reader: Mutex<Connection>,
    writer: Sender<Op>,
}

/// The database path for the current profile.
pub fn path() -> Option<PathBuf> {
    crate::config::data_file("history", "db")
}

/// Set up history for this run according to the "Keep history" setting.
/// With "No", any stored history is deleted and nothing is written.
pub fn init(shared: &Arc<Shared>) {
    let Some(path) = path() else { return };
    let keep = shared.config().keep_history;
    if keep == KeepHistory::No {
        delete_files(&path);
        return;
    }
    if let Err(e) = History::start(shared, &path, keep) {
        shared.warn(
            "history",
            format!("Conversation history is unavailable: {e}"),
        );
    }
}

/// Remove the database and SQLite's side files.
fn delete_files(path: &Path) {
    let _ = std::fs::remove_file(path);
    for ext in ["db-wal", "db-shm"] {
        let _ = std::fs::remove_file(path.with_extension(ext));
    }
}

impl History {
    /// Open (or create) the database, apply retention, restore devices and
    /// their latest items into `shared`, start the background writer and
    /// register the history in `shared` (if none is registered yet).
    pub fn start(
        shared: &Arc<Shared>,
        path: &Path,
        keep: KeepHistory,
    ) -> rusqlite::Result<Arc<Self>> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = open(path)?;
        if let Some(days) = keep.days() {
            let cutoff = to_ms(Local::now()) - days * 86_400_000;
            conn.execute("DELETE FROM messages WHERE created < ?1", [cutoff])?;
            conn.execute("DELETE FROM transfers WHERE created < ?1", [cutoff])?;
            conn.execute(
                "DELETE FROM peers WHERE uuid NOT IN (SELECT peer FROM messages UNION SELECT peer FROM transfers)",
                [],
            )?;
        }
        let written = restore(&conn, shared)?;
        register_matches(&conn)?;

        let writer_conn = open(path)?;
        let (tx, rx) = mpsc::channel();
        let sh = shared.clone();
        thread::Builder::new()
            .name("history".into())
            .spawn(move || writer_loop(writer_conn, sh, rx, written))
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let history = Arc::new(Self {
            reader: Mutex::new(conn),
            writer: tx,
        });
        let _ = shared.history.set(history.clone());
        Ok(history)
    }

    /// Mark every stored item of a conversation as read.
    pub fn mark_seen(&self, uuid: &str) {
        let _ = self.writer.send(Op::MarkSeen(uuid.to_string()));
    }

    /// Delete a conversation (and the device, unless it has items still pending).
    pub fn clear(&self, uuid: &str) {
        let _ = self.writer.send(Op::Clear(uuid.to_string()));
    }

    /// Delete one message from the database ("Delete for me").
    pub fn forget_message(&self, id: &str) {
        let _ = self.writer.send(Op::Forget {
            transfer: false,
            id: id.to_string(),
        });
    }

    /// Delete one transfer from the database ("Delete for me").
    pub fn forget_transfer(&self, id: &str) {
        let _ = self.writer.send(Op::Forget {
            transfer: true,
            id: id.to_string(),
        });
    }

    /// Store everything changed so far and wait until it's on disk.
    pub fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        if self.writer.send(Op::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(10));
        }
    }

    /// Load up to [`PAGE`] items of a conversation created before `before`
    /// (the newest ones when `None`) into `shared`, skipping any already there.
    pub fn load_page(
        &self,
        shared: &Shared,
        uuid: &str,
        before: Option<DateTime<Local>>,
    ) -> rusqlite::Result<Page> {
        let conn = lock(&self.reader);
        let before = before.map(to_ms).unwrap_or(i64::MAX);
        // One more than a page from each table tells whether older items remain.
        let limit = PAGE as i64 + 1;
        let transfers: Vec<TransferRecord> = conn
            .prepare_cached(
                "SELECT * FROM transfers WHERE peer = ?1 AND created < ?2 ORDER BY created DESC LIMIT ?3",
            )?
            .query_map(params![uuid, before, limit], transfer_from_row)?
            .collect::<Result<_, _>>()?;
        let messages: Vec<MessageRecord> = conn
            .prepare_cached(
                "SELECT * FROM messages WHERE peer = ?1 AND created < ?2 ORDER BY created DESC LIMIT ?3",
            )?
            .query_map(params![uuid, before, limit], message_from_row)?
            .collect::<Result<_, _>>()?;
        drop(conn);

        let mut items: Vec<(DateTime<Local>, Result<TransferRecord, MessageRecord>)> = transfers
            .into_iter()
            .map(|t| (t.created, Ok(t)))
            .chain(messages.into_iter().map(|m| (m.created, Err(m))))
            .collect();
        items.sort_by_key(|(created, _)| std::cmp::Reverse(*created));
        let more = items.len() > PAGE;
        items.truncate(PAGE);
        let oldest = items.last().map(|(created, _)| *created);

        let mut transfers = lock(&shared.transfers);
        let mut messages = lock(&shared.messages);
        let mut have_t: HashSet<String> = transfers.iter().map(|t| t.id.clone()).collect();
        let mut have_m: HashSet<String> = messages.iter().map(|m| m.id.clone()).collect();
        for (_, item) in items {
            match item {
                Ok(t) if have_t.insert(t.id.clone()) => transfers.push(Transfer::from_record(t)),
                Err(m) if have_m.insert(m.id.clone()) => messages.push(Message::from_record(m)),
                _ => {}
            }
        }
        Ok(Page { oldest, more })
    }

    /// A stored message that isn't in memory (an old one).
    pub fn get_message(&self, id: &str) -> Option<MessageRecord> {
        let conn = lock(&self.reader);
        conn.query_row(
            "SELECT * FROM messages WHERE id = ?1",
            [id],
            message_from_row,
        )
        .optional()
        .ok()
        .flatten()
    }

    /// A stored transfer that isn't in memory (an old one).
    pub fn get_transfer(&self, id: &str) -> Option<TransferRecord> {
        let conn = lock(&self.reader);
        conn.query_row(
            "SELECT * FROM transfers WHERE id = ?1",
            [id],
            transfer_from_row,
        )
        .optional()
        .ok()
        .flatten()
    }

    /// The newest `limit` stored items of a conversation that match (from
    /// each table, so at most twice that), newest first: messages by their
    /// text, transfers by their file or folder name.
    pub fn search(&self, uuid: &str, query: &Query, limit: usize) -> rusqlite::Result<Vec<Hit>> {
        let conn = lock(&self.reader);
        let words = query.words().join("\n");
        let limit = limit as i64;
        let mut hits = Vec::new();
        let mut messages = conn.prepare_cached(
            "SELECT id, direction, text, created FROM messages
             WHERE peer = ?1 AND lanshare_matches(text, ?2) ORDER BY created DESC LIMIT ?3",
        )?;
        let rows = messages.query_map(params![uuid, words, limit], |r| {
            Ok(Hit {
                id: r.get(0)?,
                direction: parse_direction(&r.get::<_, String>(1)?),
                text: r.get(2)?,
                created: from_ms(r.get(3)?),
                files: None,
            })
        })?;
        for hit in rows {
            hits.push(hit?);
        }
        let mut transfers = conn.prepare_cached(
            "SELECT id, direction, title, created, files FROM transfers
             WHERE peer = ?1 AND lanshare_matches(title, ?2) ORDER BY created DESC LIMIT ?3",
        )?;
        let rows = transfers.query_map(params![uuid, words, limit], |r| {
            Ok(Hit {
                id: r.get(0)?,
                direction: parse_direction(&r.get::<_, String>(1)?),
                text: r.get(2)?,
                created: from_ms(r.get(3)?),
                files: Some(r.get::<_, i64>(4)? as usize),
            })
        })?;
        for hit in rows {
            hits.push(hit?);
        }
        hits.sort_by_key(|h| std::cmp::Reverse(h.created));
        Ok(hits)
    }
}

/// `lanshare_matches(text, words)`: [`Query::matches`] inside SQLite (words
/// separated by newlines), so a search reads only the rows it returns and
/// case is ignored for every language, as in memory.
fn register_matches(conn: &Connection) -> rusqlite::Result<()> {
    use rusqlite::functions::FunctionFlags;
    conn.create_scalar_function(
        "lanshare_matches",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let text = ctx.get_raw(0).as_str().unwrap_or("");
            let words = ctx.get_raw(1).as_str().unwrap_or("");
            Ok(Query::from_words(words.split('\n')).matches(text))
        },
    )
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    // WAL lets the UI read while the writer thread writes.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    match version {
        0 => {
            conn.execute_batch(SCHEMA)?;
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        1 | 2 => {
            if version == 1 {
                conn.execute_batch(
                    "ALTER TABLE messages ADD COLUMN edited INTEGER NOT NULL DEFAULT 0",
                )?;
            }
            conn.execute_batch(
                "ALTER TABLE transfers ADD COLUMN done_before INTEGER NOT NULL DEFAULT 0",
            )?;
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        SCHEMA_VERSION => {}
        // Written by a newer LANShare: don't touch it.
        _ => return Err(rusqlite::Error::InvalidQuery),
    }
    Ok(conn)
}

/// Restore remembered devices (offline until they announce themselves), each
/// one's latest item and the number of unread items not loaded.
/// Returns the stored device details, so unchanged ones aren't rewritten.
fn restore(conn: &Connection, shared: &Shared) -> rusqlite::Result<HashMap<String, PeerRow>> {
    let rows: Vec<(String, PeerRow)> = conn
        .prepare("SELECT uuid, name, os, addrs FROM peers")?
        .query_map([], |r| {
            let addrs: String = r.get(3)?;
            Ok((
                r.get(0)?,
                PeerRow {
                    name: r.get(1)?,
                    os: r.get(2)?,
                    addrs: serde_json::from_str(&addrs).unwrap_or_default(),
                },
            ))
        })?
        .collect::<Result<_, _>>()?;

    let mut latest_t =
        conn.prepare("SELECT * FROM transfers WHERE peer = ?1 ORDER BY created DESC LIMIT 1")?;
    let mut latest_m =
        conn.prepare("SELECT * FROM messages WHERE peer = ?1 ORDER BY created DESC LIMIT 1")?;
    let mut unread = conn.prepare(
        "SELECT (SELECT COUNT(*) FROM transfers WHERE peer = ?1 AND seen = 0 AND direction = 'in')
              + (SELECT COUNT(*) FROM messages WHERE peer = ?1 AND seen = 0 AND direction = 'in')",
    )?;

    let mut peers = lock(&shared.peers);
    let mut transfers = lock(&shared.transfers);
    let mut messages = lock(&shared.messages);
    let mut unread_stored = lock(&shared.unread_stored);
    for (uuid, row) in &rows {
        peers.entry(uuid.clone()).or_insert_with(|| Peer {
            uuid: uuid.clone(),
            name: row.name.clone(),
            os: row.os.clone(),
            addrs: row.addrs.clone(),
            last_seen: None,
            protocol: None,
            version: None,
        });
        let t = latest_t.query_row([uuid], transfer_from_row).optional()?;
        let m = latest_m.query_row([uuid], message_from_row).optional()?;
        let mut count: i64 = unread.query_row([uuid], |r| r.get(0))?;
        // Only the newer of the two is loaded; it counts itself if unread.
        let newest_is_transfer = match (&t, &m) {
            (Some(t), Some(m)) => t.created >= m.created,
            (t, _) => t.is_some(),
        };
        if newest_is_transfer {
            let t = t.unwrap();
            count -= (!t.seen && t.direction == Direction::Incoming) as i64;
            transfers.push(Transfer::from_record(t));
        } else if let Some(m) = m {
            count -= (!m.seen && m.direction == Direction::Incoming) as i64;
            messages.push(Message::from_record(m));
        }
        if count > 0 {
            unread_stored.insert(uuid.clone(), count as usize);
        }
    }
    // Everything still waiting for its device, however old: it is sent when
    // the device is back (`send::send_waiting`).
    let have: HashSet<String> = transfers.iter().map(|t| t.id.clone()).collect();
    for t in conn
        .prepare("SELECT * FROM transfers WHERE status = 'waiting'")?
        .query_map([], transfer_from_row)?
    {
        let t = t?;
        if !have.contains(&t.id) {
            transfers.push(Transfer::from_record(t));
        }
    }
    let have: HashSet<String> = messages.iter().map(|m| m.id.clone()).collect();
    for m in conn
        .prepare("SELECT * FROM messages WHERE status = 'waiting'")?
        .query_map([], message_from_row)?
    {
        let m = m?;
        if !have.contains(&m.id) {
            messages.push(Message::from_record(m));
        }
    }
    Ok(rows.into_iter().collect())
}

/// Device details as last stored.
#[derive(Clone, PartialEq)]
struct PeerRow {
    name: String,
    os: String,
    addrs: Vec<SocketAddr>,
}

fn writer_loop(
    mut conn: Connection,
    shared: Arc<Shared>,
    ops: mpsc::Receiver<Op>,
    mut written: HashMap<String, PeerRow>,
) {
    loop {
        let op = match ops.recv_timeout(Duration::from_secs(1)) {
            Ok(op) => Some(op),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let mut flushed = None;
        let result = (|| -> rusqlite::Result<()> {
            match op {
                Some(Op::MarkSeen(uuid)) => {
                    conn.execute("UPDATE transfers SET seen = 1 WHERE peer = ?1", [&uuid])?;
                    conn.execute("UPDATE messages SET seen = 1 WHERE peer = ?1", [&uuid])?;
                }
                Some(Op::Clear(uuid)) => {
                    conn.execute("DELETE FROM transfers WHERE peer = ?1", [&uuid])?;
                    conn.execute("DELETE FROM messages WHERE peer = ?1", [&uuid])?;
                    conn.execute("DELETE FROM peers WHERE uuid = ?1", [&uuid])?;
                    written.remove(&uuid);
                }
                Some(Op::Forget { transfer, id }) => {
                    let table = if transfer { "transfers" } else { "messages" };
                    conn.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [&id])?;
                }
                Some(Op::Flush(done)) => flushed = Some(done),
                None => {}
            }
            sync(&mut conn, &shared, &mut written)
        })();
        match result {
            Ok(()) => shared.clear_warning("history"),
            Err(e) => shared.warn(
                "history",
                format!("Couldn't save conversation history: {e}"),
            ),
        }
        if let Some(done) = flushed {
            let _ = done.send(());
        }
    }
}

/// Store every item and device that changed since the last call.
fn sync(
    conn: &mut Connection,
    shared: &Shared,
    written: &mut HashMap<String, PeerRow>,
) -> rusqlite::Result<()> {
    // Switched to "No" during this run: stop writing (stored history goes at the next start).
    if shared.config().keep_history == KeepHistory::No {
        return Ok(());
    }
    let transfers: Vec<(Arc<Transfer>, u64)> = lock(&shared.transfers)
        .iter()
        .filter_map(|t| t.versions.unsaved().map(|v| (t.clone(), v)))
        .collect();
    let messages: Vec<(Arc<Message>, u64)> = lock(&shared.messages)
        .iter()
        .filter_map(|m| m.versions.unsaved().map(|v| (m.clone(), v)))
        .collect();

    // Devices with something stored, whose details are new or changed.
    let mut uuids: Vec<String> = written.keys().cloned().collect();
    uuids.extend(transfers.iter().map(|(t, _)| t.peer_uuid.clone()));
    uuids.extend(messages.iter().map(|(m, _)| m.peer_uuid.clone()));
    uuids.sort();
    uuids.dedup();
    let peers: Vec<(String, PeerRow)> = {
        let known = lock(&shared.peers);
        uuids
            .into_iter()
            .filter_map(|u| {
                let p = known.get(&u)?;
                let row = PeerRow {
                    name: p.name.clone(),
                    os: p.os.clone(),
                    addrs: p.addrs.clone(),
                };
                (written.get(&u) != Some(&row)).then_some((u, row))
            })
            .collect()
    };
    if transfers.is_empty() && messages.is_empty() && peers.is_empty() {
        return Ok(());
    }

    let tx = conn.transaction()?;
    for (uuid, row) in &peers {
        tx.execute(
            "INSERT OR REPLACE INTO peers (uuid, name, os, addrs) VALUES (?1, ?2, ?3, ?4)",
            params![
                uuid,
                row.name,
                row.os,
                serde_json::to_string(&row.addrs).unwrap_or_default()
            ],
        )?;
    }
    for (t, _) in &transfers {
        save_transfer(&tx, &t.record())?;
    }
    for (m, _) in &messages {
        save_message(&tx, &m.record())?;
    }
    tx.commit()?;

    for (t, v) in transfers {
        t.versions.mark_saved(v);
    }
    for (m, v) in messages {
        m.versions.mark_saved(v);
    }
    written.extend(peers);
    Ok(())
}

fn save_transfer(tx: &Transaction, r: &TransferRecord) -> rusqlite::Result<()> {
    let sources: Vec<String> = r
        .sources
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    tx.prepare_cached(
        "INSERT OR REPLACE INTO transfers
            (id, peer, direction, title, files, total, done, status, error, created, elapsed_ms, location, sources, seen, done_before)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
    )?
    .execute(params![
        r.id,
        r.peer,
        direction_str(r.direction),
        r.title,
        r.files as i64,
        r.total as i64,
        r.done as i64,
        r.status,
        r.error,
        to_ms(r.created),
        r.elapsed_ms as i64,
        r.location.as_ref().map(|p| p.to_string_lossy().into_owned()),
        serde_json::to_string(&sources).unwrap_or_default(),
        r.seen,
        r.done_before as i64,
    ])?;
    Ok(())
}

fn save_message(tx: &Transaction, r: &MessageRecord) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO messages (id, peer, direction, text, created, status, error, seen, edited)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?
    .execute(params![
        r.id,
        r.peer,
        direction_str(r.direction),
        r.text,
        to_ms(r.created),
        r.status,
        r.error,
        r.seen,
        r.edited,
    ])?;
    Ok(())
}

fn transfer_from_row(r: &Row) -> rusqlite::Result<TransferRecord> {
    let sources: String = r.get("sources")?;
    let sources: Vec<String> = serde_json::from_str(&sources).unwrap_or_default();
    Ok(TransferRecord {
        id: r.get("id")?,
        peer: r.get("peer")?,
        direction: parse_direction(&r.get::<_, String>("direction")?),
        title: r.get("title")?,
        files: r.get::<_, i64>("files")?.max(0) as usize,
        total: r.get::<_, i64>("total")?.max(0) as u64,
        done: r.get::<_, i64>("done")?.max(0) as u64,
        status: r.get("status")?,
        error: r.get("error")?,
        created: from_ms(r.get("created")?),
        elapsed_ms: r.get::<_, i64>("elapsed_ms")?.max(0) as u64,
        done_before: r.get::<_, i64>("done_before")?.max(0) as u64,
        location: r.get::<_, Option<String>>("location")?.map(PathBuf::from),
        sources: sources.into_iter().map(PathBuf::from).collect(),
        seen: r.get("seen")?,
    })
}

fn message_from_row(r: &Row) -> rusqlite::Result<MessageRecord> {
    Ok(MessageRecord {
        id: r.get("id")?,
        peer: r.get("peer")?,
        direction: parse_direction(&r.get::<_, String>("direction")?),
        text: r.get("text")?,
        created: from_ms(r.get("created")?),
        edited: r.get("edited")?,
        status: r.get("status")?,
        error: r.get("error")?,
        seen: r.get("seen")?,
    })
}

fn direction_str(d: Direction) -> &'static str {
    match d {
        Direction::Outgoing => "out",
        Direction::Incoming => "in",
    }
}

fn parse_direction(s: &str) -> Direction {
    if s == "in" {
        Direction::Incoming
    } else {
        Direction::Outgoing
    }
}

fn to_ms(t: DateTime<Local>) -> i64 {
    t.timestamp_millis()
}

fn from_ms(ms: i64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::model::{Delivery, Status};

    fn shared() -> Arc<Shared> {
        Shared::new(Config {
            uuid: "me".into(),
            name: "Me".into(),
            ..Config::default()
        })
    }

    fn message(peer: &str, id: &str, days_ago: i64, incoming: bool, seen: bool) -> MessageRecord {
        MessageRecord {
            id: id.into(),
            peer: peer.into(),
            direction: if incoming {
                Direction::Incoming
            } else {
                Direction::Outgoing
            },
            text: format!("message {id}"),
            created: Local::now()
                - chrono::Duration::days(days_ago)
                - chrono::Duration::seconds(id.len() as i64),
            edited: false,
            status: "delivered".into(),
            error: None,
            seen,
        }
    }

    /// Write records straight into a database (to simulate an earlier run).
    fn seed(path: &Path, peers: &[(&str, &str)], messages: &[MessageRecord]) {
        let mut conn = open(path).unwrap();
        let tx = conn.transaction().unwrap();
        for (uuid, name) in peers {
            tx.execute(
                "INSERT INTO peers (uuid, name) VALUES (?1, ?2)",
                params![uuid, name],
            )
            .unwrap();
        }
        for m in messages {
            save_message(&tx, m).unwrap();
        }
        tx.commit().unwrap();
    }

    #[test]
    fn delete_for_me_removes_an_item_from_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        seed(
            &path,
            &[("bob", "Bob")],
            &[
                message("bob", "kept", 2, true, true),
                message("bob", "gone", 1, true, true),
            ],
        );
        let sh = shared();
        let h = History::start(&sh, &path, KeepHistory::Forever).unwrap();
        sh.forget_message("gone");
        h.flush();
        assert!(h.get_message("gone").is_none());
        assert!(h.get_message("kept").is_some());
        assert!(lock(&sh.messages).iter().all(|m| m.id != "gone"));
    }

    #[test]
    fn what_waits_for_a_device_is_restored_at_startup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        let mut waiting = message("bob", "waiting", 3, false, true);
        waiting.status = "waiting".into();
        seed(
            &path,
            &[("bob", "Bob")],
            &[
                waiting,
                message("bob", "old", 4, false, true),
                message("bob", "new", 1, true, true),
            ],
        );
        let sh = shared();
        History::start(&sh, &path, KeepHistory::Forever).unwrap();
        // The newest item (for the device list) and the waiting one, not
        // the rest.
        let mut ids: Vec<(String, Delivery)> = lock(&sh.messages)
            .iter()
            .map(|m| (m.id.clone(), m.delivery()))
            .collect();
        ids.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            ids,
            [
                ("new".to_string(), Delivery::Delivered),
                ("waiting".to_string(), Delivery::Waiting)
            ]
        );
    }

    #[test]
    fn search_finds_stored_items_once_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        seed(
            &path,
            &[("bob", "Bob"), ("carol", "Carol")],
            &[
                message("bob", "a", 3, true, true),
                message("bob", "bb", 2, false, true),
                message("carol", "ccc", 1, true, true),
            ],
        );
        let sh = shared();
        let h = History::start(&sh, &path, KeepHistory::Forever).unwrap();
        // Bob's newest item is also in memory now (restored for the device
        // list); it must not show up twice.
        let ids = |hits: &[Hit]| hits.iter().map(|h| h.id.clone()).collect::<Vec<_>>();
        let (hits, more) = crate::search::search(&sh, "bob", &Query::new("MESSAGE"), 10);
        assert_eq!(
            (ids(&hits), more),
            (vec!["bb".to_string(), "a".to_string()], false)
        );
        let (hits, more) = crate::search::search(&sh, "bob", &Query::new("message"), 1);
        assert_eq!((ids(&hits), more), (vec!["bb".to_string()], true));
        // Only this conversation, and every word must match.
        assert_eq!(
            ids(&h.search("bob", &Query::new("message c"), 50).unwrap()),
            Vec::<String>::new()
        );
        assert_eq!(
            ids(&h.search("carol", &Query::new("ccc"), 50).unwrap()),
            ["ccc"]
        );
    }

    #[test]
    fn session_items_are_saved_and_restored_as_finished() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        let sh = shared();
        let history = History::start(&sh, &path, KeepHistory::Forever).unwrap();
        sh.upsert_peer(
            "bob",
            "Bob's PC",
            "windows",
            vec!["10.0.0.2:41818".parse().unwrap()],
        );

        let running = Transfer::new(
            "t1".into(),
            "bob".into(),
            Direction::Outgoing,
            "big.iso".into(),
            vec![],
        );
        running.set_status(Status::Running);
        sh.add_transfer(running);
        let sent = Message::new(
            "m1".into(),
            "bob".into(),
            Direction::Outgoing,
            "hello".into(),
        );
        sent.set_delivery(Delivery::Delivered);
        sh.add_message(sent);
        sh.add_message(Message::new(
            "m2".into(),
            "bob".into(),
            Direction::Incoming,
            "hi!".into(),
        ));
        history.flush();

        // A new run: the device is remembered offline, with one item loaded and the rest unread in the database.
        let again = shared();
        let h2 = History::start(&again, &path, KeepHistory::Forever).unwrap();
        let peer = lock(&again.peers).get("bob").cloned().unwrap();
        assert_eq!(peer.name, "Bob's PC");
        assert!(peer.last_seen.is_none(), "remembered devices start offline");
        assert_eq!(
            peer.addrs,
            vec!["10.0.0.2:41818".parse::<SocketAddr>().unwrap()]
        );
        let loaded = lock(&again.messages).len() + lock(&again.transfers).len();
        assert_eq!(loaded, 1, "only the latest item per device at startup");

        let page = h2.load_page(&again, "bob", None).unwrap();
        assert!(!page.more);
        let t = lock(&again.transfers)
            .iter()
            .find(|t| t.id == "t1")
            .cloned()
            .unwrap();
        assert_eq!(t.status(), Status::Failed(crate::model::INTERRUPTED.into()));
        let msgs = lock(&again.messages);
        assert_eq!(
            msgs.len(),
            2,
            "the page doesn't duplicate the preloaded item"
        );
        assert!(
            msgs.iter()
                .any(|m| m.id == "m1" && m.delivery() == Delivery::Delivered)
        );
        assert!(msgs.iter().any(|m| m.id == "m2" && !m.is_seen()));
    }

    #[test]
    fn a_version_1_database_gains_the_edited_column() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                &SCHEMA
                    .replace(
                        ",
        edited    INTEGER NOT NULL DEFAULT 0",
                        "",
                    )
                    .replace(
                        ",
        done_before INTEGER NOT NULL DEFAULT 0",
                        "",
                    ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages (id, peer, direction, text, created, status, error, seen) VALUES ('m', 'p', 'in', 'old text', 5, 'delivered', NULL, 1)",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        let conn = open(&path).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let m = conn
            .query_row(
                "SELECT * FROM messages WHERE id = 'm'",
                [],
                message_from_row,
            )
            .unwrap();
        assert_eq!((m.text.as_str(), m.edited), ("old text", false));
    }

    #[test]
    fn a_version_2_database_gains_the_done_before_column() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(&SCHEMA.replace(
                ",
        done_before INTEGER NOT NULL DEFAULT 0",
                "",
            ))
            .unwrap();
            conn.execute(
                "INSERT INTO transfers (id, peer, direction, title, files, total, done, status, error, created, elapsed_ms, location, sources, seen)
                 VALUES ('t', 'p', 'out', 'a.iso', 1, 100, 100, 'done', NULL, 5, 2000, NULL, '[]', 1)",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
        }
        let conn = open(&path).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let t = conn
            .query_row(
                "SELECT * FROM transfers WHERE id = 't'",
                [],
                transfer_from_row,
            )
            .unwrap();
        assert_eq!((t.elapsed_ms, t.done_before), (2000, 0));
    }

    #[test]
    fn conversations_load_in_pages_of_fifty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        let records: Vec<MessageRecord> = (0..120)
            .map(|i| {
                let mut m = message("bob", &format!("m{i:03}"), 0, true, true);
                m.created = Local::now() - chrono::Duration::minutes(120 - i);
                m
            })
            .collect();
        seed(&path, &[("bob", "Bob")], &records);

        let sh = shared();
        let h = History::start(&sh, &path, KeepHistory::Forever).unwrap();
        let first = h.load_page(&sh, "bob", None).unwrap();
        assert!(first.more);
        assert_eq!(lock(&sh.messages).len(), 50);
        assert!(
            lock(&sh.messages).iter().any(|m| m.id == "m119"),
            "newest first"
        );
        let second = h.load_page(&sh, "bob", first.oldest).unwrap();
        assert!(second.more);
        assert_eq!(lock(&sh.messages).len(), 100);
        let third = h.load_page(&sh, "bob", second.oldest).unwrap();
        assert!(!third.more);
        assert_eq!(lock(&sh.messages).len(), 120);
    }

    #[test]
    fn unread_counts_cover_items_not_loaded_yet() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        let msgs = [
            message("bob", "a", 0, true, false),
            message("bob", "bb", 0, true, false),
            message("bob", "ccc", 0, false, false), // outgoing: never "unread"
            message("bob", "dddd", 0, true, true),
        ];
        seed(&path, &[("bob", "Bob")], &msgs);
        let sh = shared();
        let h = History::start(&sh, &path, KeepHistory::Forever).unwrap();
        // "a" is the newest (created furthest from the epoch... i.e. least offset) and is preloaded unread.
        let preloaded_unread = lock(&sh.messages).iter().filter(|m| !m.is_seen()).count();
        assert_eq!(
            lock(&sh.unread_stored).get("bob").copied().unwrap_or(0) + preloaded_unread,
            2
        );

        sh.mark_conversation_seen("bob");
        h.flush();
        let again = shared();
        let _h = History::start(&again, &path, KeepHistory::Forever).unwrap();
        assert!(lock(&again.unread_stored).is_empty());
        assert!(lock(&again.messages).iter().all(|m| m.is_seen()));
    }

    #[test]
    fn retention_runs_at_startup_and_forgets_empty_devices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        seed(
            &path,
            &[("bob", "Bob"), ("old", "Old PC")],
            &[
                message("bob", "recent", 2, true, true),
                message("bob", "stale", 40, true, true),
                message("old", "x", 400, true, true),
            ],
        );
        let sh = shared();
        let h = History::start(&sh, &path, KeepHistory::Month).unwrap();
        assert!(
            !lock(&sh.peers).contains_key("old"),
            "a device with no history left is forgotten"
        );
        h.load_page(&sh, "bob", None).unwrap();
        let ids: Vec<String> = lock(&sh.messages).iter().map(|m| m.id.clone()).collect();
        assert_eq!(ids, ["recent"]);
    }

    #[test]
    fn clearing_a_conversation_deletes_it_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        seed(
            &path,
            &[("bob", "Bob")],
            &[message("bob", "a", 0, true, true)],
        );
        let sh = shared();
        History::start(&sh, &path, KeepHistory::Forever).unwrap();
        sh.clear_conversation("bob");
        sh.history.get().unwrap().flush();
        let again = shared();
        History::start(&again, &path, KeepHistory::Forever).unwrap();
        assert!(lock(&again.peers).is_empty());
        assert!(lock(&again.messages).is_empty());
    }

    #[test]
    fn keep_history_no_deletes_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        seed(
            &path,
            &[("bob", "Bob")],
            &[message("bob", "a", 0, true, true)],
        );
        assert!(path.exists());
        delete_files(&path);
        assert!(!path.exists());
    }
}
