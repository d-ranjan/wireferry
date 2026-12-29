//! One shared folder. Its worker thread does everything that touches the
//! files and the database; messages from the other PC only record what they
//! say and wake it, except file data, which goes to a partial file as it
//! arrives.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use walkdir::WalkDir;

use super::db::{FileRow, FolderRow};
use super::decide::{DIR_ID, Verdict, Version, decide, valid_id};
use super::session::{Link, Session};
use super::wire::{DATA_CHUNK, Entry, Msg, STATE_PAGE};
use super::{Engine, FolderJob, fsx, history, ignore, paths};

/// Tries before a file that keeps arriving damaged is reported.
const MAX_BAD_ARRIVALS: u32 = 3;
/// Wait before fetching a file again after a failure.
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// Files asked for at once, and bytes still to come from them, before
/// waiting: the other PC sends one file after the other, so asking ahead
/// saves a round trip per file without much waiting data.
const MAX_IN_FLIGHT: usize = 8;
const MAX_IN_FLIGHT_BYTES: u64 = 16 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncState {
    /// The folder or its ID file isn't there.
    Missing,
    Offline,
    Syncing(usize),
    UpToDate,
}

/// Names Linux allows and Windows doesn't stay on the Linux PC.
const NOT_SHARED_NAME: &str = "Not shared: Windows can't use this name";
/// Linux: another name in the folder differs only in capitals.
#[cfg(unix)]
const NOT_SHARED_CASE: &str = "Not shared: another name here differs only in capitals";

/// Something the person should look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attention {
    /// Both PCs changed the file; this PC's version was kept as the copy.
    Conflict {
        path: String,
        copy: String,
    },
    /// A new version waits until the file is closed.
    Waiting(String),
    /// The other PC deleted this many files; waiting for a yes.
    Deletions(usize),
    Problem {
        path: String,
        text: String,
    },
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub path: String,
    pub done: u64,
    pub total: u64,
}

/// For the header and the folder panel.
#[derive(Clone, Debug)]
pub struct FolderView {
    pub state: SyncState,
    pub attention: Vec<Attention>,
    pub remote_editing: Vec<String>,
    /// Files both PCs have open.
    pub both_editing: Vec<String>,
    /// Read-only marks are set while the other PC is away.
    pub locked: bool,
    pub downloading: Option<Progress>,
    pub uploading: Option<Progress>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileState {
    Synced,
    /// Changed here, not yet taken by the other PC.
    Sending,
    Fetching,
    /// The other PC is editing it.
    Editing,
    /// Here and not on the other PC (never agreed).
    Waiting,
}

#[derive(Clone, Debug)]
pub struct FileView {
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub state: FileState,
}

#[derive(Clone, Debug)]
pub struct VersionView {
    pub id: i64,
    pub path: String,
    /// When it was replaced, local time.
    pub when: String,
    pub deleted: bool,
}

enum DlState {
    Receiving,
    Done,
    /// Failed; the flag says whether the partial file is still good.
    Failed(String, bool),
}

struct Download {
    id: u32,
    rel: String,
    hash: String,
    size: u64,
    mtime: i64,
    part: PathBuf,
    file: Option<File>,
    hasher: blake3::Hasher,
    received: u64,
    state: DlState,
}

struct Waiting {
    rel: String,
    hash: String,
    mtime: i64,
    source: PathBuf,
}

#[derive(Default)]
struct Inner {
    remote: HashMap<String, Entry>,
    remote_complete: bool,
    remote_editing: BTreeSet<String>,
    local_editing: BTreeSet<String>,
    owners: BTreeSet<String>,
    eval: BTreeSet<String>,
    later: HashMap<String, Instant>,
    applied: Vec<(String, Option<String>)>,
    dirty: HashMap<String, (String, Instant)>,
    rescan: bool,
    send_state: bool,
    wants: VecDeque<String>,
    /// Files asked for, in the order the other PC sends them.
    downloads: Vec<Download>,
    bad_arrivals: HashMap<String, u32>,
    waiting: BTreeMap<String, Waiting>,
    pending_deletes: Vec<String>,
    attention: Vec<Attention>,
    restores: Vec<i64>,
    unlocked: bool,
    uploading: Option<Progress>,
    missing: bool,
    state: Option<SyncState>,
    edit_check_now: bool,
    marks_now: bool,
    held_deletes: BTreeSet<String>,
    held_at: Option<Instant>,
}

pub struct Folder {
    pub id: String,
    pub peer: String,
    pub name: String,
    pub path: PathBuf,
    engine: Weak<Engine>,
    inner: Mutex<Inner>,
    wake: Condvar,
    stopped: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    crate::model::lock(m)
}

impl Folder {
    pub fn new(engine: &Arc<Engine>, row: &FolderRow) -> Option<Arc<Folder>> {
        let path = row.path.clone()?;
        // Lists that arrive before the worker's first look belong to this connection.
        let link = engine.link(&row.peer);
        Some(Arc::new(Folder {
            id: row.id.clone(),
            peer: row.peer.clone(),
            name: row.name.clone(),
            path,
            engine: Arc::downgrade(engine),
            inner: Mutex::new(Inner {
                rescan: true,
                send_state: link.is_connected(),
                ..Inner::default()
            }),
            wake: Condvar::new(),
            stopped: AtomicBool::new(false),
        }))
    }

    pub fn spawn(self: &Arc<Self>) {
        let me = self.clone();
        let spawned = thread::Builder::new()
            .name("cowork-folder".into())
            .spawn(move || me.run());
        if let Err(e) = spawned {
            log::warn!("co-work: couldn't start the worker of {}: {e}", self.name);
        }
    }

    /// Stop the worker and take back the read-only marks.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.wake.notify_all();
        if let Some(engine) = self.engine.upgrade() {
            for key in engine.db.marks(&self.id) {
                self.clear_mark(&engine, &key);
            }
        }
    }

    fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.upgrade()
    }

    fn poke(&self) {
        self.wake.notify_all();
    }

    /// The other PC asks for this PC's list again.
    pub fn resend_state(&self) {
        lock(&self.inner).send_state = true;
        self.poke();
    }

    /// Look at the connection again (it came or went).
    pub fn wake(&self) {
        self.poke();
    }

    // Messages from the other PC

    pub fn on_state(&self, page: u32, last: bool, entries: Vec<Entry>) {
        let mut inner = lock(&self.inner);
        if page == 0 {
            inner.remote.clear();
        }
        for e in entries {
            if self.accepts_entry(&e) {
                inner.remote.insert(paths::fold(&e.path), e);
            }
        }
        if last {
            inner.remote_complete = true;
            let mut keys: BTreeSet<String> = inner.remote.keys().cloned().collect();
            drop(inner);
            if let Some(engine) = self.engine() {
                keys.extend(engine.db.files(&self.id).into_iter().map(|r| r.key));
            }
            lock(&self.inner).eval.extend(keys);
        }
        self.poke();
    }

    pub fn on_change(&self, path: String, entry: Option<Entry>) {
        if !self.accepts(&path) {
            return;
        }
        let key = paths::fold(&path);
        let mut inner = lock(&self.inner);
        match entry {
            Some(e) if self.accepts_entry(&e) => inner.remote.insert(key.clone(), e),
            _ => inner.remote.remove(&key),
        };
        inner.eval.insert(key);
        drop(inner);
        self.poke();
    }

    pub fn on_applied(&self, path: String, hash: Option<String>) {
        if self.accepts(&path) && hash.as_deref().is_none_or(valid_id) {
            lock(&self.inner).applied.push((path, hash));
            self.poke();
        }
    }

    pub fn on_editing(&self, files: Vec<String>) {
        let mut inner = lock(&self.inner);
        inner.remote_editing = files.into_iter().filter(|f| self.accepts(f)).collect();
        inner.marks_now = true;
        drop(inner);
        self.poke();
    }

    /// A path from the other PC that is safe to use and meant to sync.
    fn accepts(&self, path: &str) -> bool {
        match paths::check(path) {
            Ok(()) => !ignore::is_ignored(path),
            Err(why) => {
                log::warn!("co-work: refused a path from the other PC: {why}");
                false
            }
        }
    }

    /// A file or folder from the other PC with a safe path and a real id.
    fn accepts_entry(&self, e: &Entry) -> bool {
        if !valid_id(&e.id) {
            log::warn!("co-work: refused an entry from the other PC: bad id");
            return false;
        }
        self.accepts(&e.path)
    }

    /// File data for download `id`. `false` when it isn't ours.
    pub fn on_data(&self, id: u32, offset: u64, bytes: &[u8]) -> bool {
        let mut inner = lock(&self.inner);
        let Some(d) = inner.downloads.iter_mut().find(|d| d.id == id) else {
            return false;
        };
        if !matches!(d.state, DlState::Receiving) {
            return true;
        }
        if offset != d.received || d.received + bytes.len() as u64 > d.size {
            d.state = DlState::Failed("data out of order".into(), false);
        } else if let Some(file) = d.file.as_mut()
            && let Err(e) = file.write_all(bytes)
        {
            d.state = DlState::Failed(e.to_string(), true);
        } else {
            d.hasher.update(bytes);
            d.received += bytes.len() as u64;
        }
        drop(inner);
        self.poke();
        true
    }

    /// The other PC finished or gave up on download `id`.
    pub fn on_download_end(&self, id: u32, result: Result<(), String>) -> bool {
        let mut inner = lock(&self.inner);
        let Some(d) = inner.downloads.iter_mut().find(|d| d.id == id) else {
            return false;
        };
        d.state = match result {
            Ok(()) if d.received == d.size => DlState::Done,
            Ok(()) => DlState::Failed("incomplete".into(), false),
            Err(reason) => DlState::Failed(reason, false),
        };
        drop(inner);
        self.poke();
        true
    }

    pub fn serve(&self, session: &Session, job: FolderJob) {
        let fail = |reason: &str| {
            session.send(&Msg::GetFailed {
                id: job.id,
                reason: reason.into(),
            });
        };
        let Some(engine) = self.engine() else { return };
        if !self.accepts(&job.path) {
            return fail("not shared");
        }
        let key = paths::fold(&job.path);
        let size = match engine.db.file(&self.id, &key) {
            Some(r)
                if r.hash.as_deref() == Some(job.hash.as_str())
                    && r.hash.as_deref() != Some(DIR_ID) =>
            {
                r.size
            }
            _ => return fail("changed"),
        };
        let Ok(path) = paths::resolve(&self.path, &job.path) else {
            return fail("not shared");
        };
        let Ok(mut file) = File::open(&path) else {
            return fail("can't be read");
        };
        if job.offset > size || file.seek(SeekFrom::Start(job.offset)).is_err() {
            return fail("changed");
        }
        let mut offset = job.offset;
        let mut buf = vec![0u8; DATA_CHUNK];
        loop {
            let n = match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(_) => return fail("can't be read"),
            };
            if !session.send_data(job.id, offset, buf[..n].to_vec()) {
                lock(&self.inner).uploading = None;
                return;
            }
            offset += n as u64;
            lock(&self.inner).uploading = Some(Progress {
                path: job.path.clone(),
                done: offset,
                total: size,
            });
        }
        lock(&self.inner).uploading = None;
        session.send(&Msg::FileDone { id: job.id });
    }

    // The worker

    fn run(self: Arc<Self>) {
        let mut watcher: Option<fsx::Watcher> = None;
        let mut last_scan = Instant::now();
        let mut last_edit = Instant::now();
        let mut last_retry = Instant::now();
        let mut last_retention = Instant::now() - Duration::from_secs(86_400);
        loop {
            {
                let mut inner = lock(&self.inner);
                if !self.stopped.load(Ordering::Relaxed) {
                    inner = self
                        .wake
                        .wait_timeout(inner, Duration::from_millis(200))
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                drop(inner);
            }
            let Some(engine) = self.engine() else { break };
            if self.stopped.load(Ordering::Relaxed) || engine.is_stopped() {
                break;
            }
            let link = engine.link(&self.peer);
            if !self.is_present() {
                watcher = None;
                let mut inner = lock(&self.inner);
                if !inner.missing {
                    log::warn!("co-work: folder {} is missing", self.name);
                }
                inner.missing = true;
                inner.rescan = true;
                drop(inner);
                self.set_state(&engine, SyncState::Missing);
                continue;
            }
            if lock(&self.inner).missing {
                lock(&self.inner).missing = false;
                log::info!("co-work: folder {} is back", self.name);
            }
            if watcher.is_none() {
                let me = Arc::downgrade(&self);
                watcher = fsx::Watcher::start(&self.path, move |rel| {
                    if let Some(me) = me.upgrade() {
                        me.on_fs_event(rel);
                    }
                })
                .map_err(|e| log::warn!("co-work: can't watch {}: {e}", self.name))
                .ok();
            }
            if last_retention.elapsed() > Duration::from_secs(86_400) {
                last_retention = Instant::now();
                history::apply_retention(&engine.db, &self.id, &self.path, fsx::now_ms());
            }
            self.tick(
                &engine,
                &link,
                &mut last_scan,
                &mut last_edit,
                &mut last_retry,
            );
        }
        drop(watcher);
    }

    fn is_present(&self) -> bool {
        fs::read_to_string(self.path.join(paths::META_DIR).join("id"))
            .is_ok_and(|id| id.trim() == self.id)
    }

    fn on_fs_event(&self, rel: String) {
        let mut inner = lock(&self.inner);
        if rel.is_empty() {
            inner.rescan = true;
        } else if let Some(top) = rel.split('/').next()
            && top.eq_ignore_ascii_case(paths::META_DIR)
        {
            return;
        } else if ignore::owner(paths::name(&rel)).is_some() {
            inner.owners.insert(rel);
            inner.edit_check_now = true;
        } else if !ignore::is_ignored(&rel) {
            inner.dirty.insert(paths::fold(&rel), (rel, Instant::now()));
        }
        drop(inner);
        self.poke();
    }

    fn tick(
        self: &Arc<Self>,
        engine: &Arc<Engine>,
        link: &Arc<Link>,
        last_scan: &mut Instant,
        last_edit: &mut Instant,
        last_retry: &mut Instant,
    ) {
        let tuning = &engine.tuning;
        let connected = link.is_connected();
        self.follow_session(connected);
        if connected && std::mem::take(&mut lock(&self.inner).send_state) {
            self.send_state(engine, link);
        }
        let rescan = std::mem::take(&mut lock(&self.inner).rescan);
        if rescan || last_scan.elapsed() > tuning.scan_every {
            *last_scan = Instant::now();
            self.scan_all(engine, link);
        }
        self.process_dirty(engine, link);
        self.process_restores(engine, link);
        self.process_applied();
        self.finish_download(engine, link);
        self.process_eval(engine, link);
        self.flush_deletes(engine, link);
        if last_retry.elapsed() >= tuning.retry_every {
            *last_retry = Instant::now();
            self.retry_waiting(engine, link);
        }
        let check_edits = std::mem::take(&mut lock(&self.inner).edit_check_now)
            || last_edit.elapsed() >= tuning.edit_every;
        if check_edits {
            *last_edit = Instant::now();
            self.check_editing(engine, link);
        }
        if std::mem::take(&mut lock(&self.inner).marks_now) || check_edits {
            self.refresh_marks(engine);
        }
        if connected {
            self.start_download(engine, link);
        }
        self.update_state(engine, connected);
    }

    /// A new connection starts with the other PC's list; until it arrives
    /// nothing is known about the other side. Called before anything is
    /// read from the connection, so a list can't arrive and then be wiped.
    pub fn session_started(&self) {
        let mut inner = lock(&self.inner);
        inner.remote.clear();
        inner.remote_complete = false;
        inner.wants.clear();
        inner.downloads.clear();
        inner.unlocked = false;
        inner.send_state = true;
        inner.marks_now = true;
        drop(inner);
        self.poke();
    }

    /// Without a connection nothing can be fetched.
    fn follow_session(&self, connected: bool) {
        if !connected {
            let mut inner = lock(&self.inner);
            if inner.remote_complete {
                inner.remote_complete = false;
                inner.wants.clear();
                inner.downloads.clear();
            }
        }
    }

    fn set_state(&self, engine: &Engine, state: SyncState) {
        let mut inner = lock(&self.inner);
        if inner.state.as_ref() != Some(&state) {
            inner.state = Some(state);
            drop(inner);
            engine.notify();
        }
    }

    fn update_state(&self, engine: &Engine, connected: bool) {
        let state = {
            let inner = lock(&self.inner);
            let pending = inner.wants.len()
                + inner.downloads.len()
                + inner.waiting.len()
                + inner.held_deletes.len()
                + inner.eval.len();
            if !connected {
                SyncState::Offline
            } else if !inner.remote_complete || pending > 0 {
                SyncState::Syncing(pending)
            } else {
                SyncState::UpToDate
            }
        };
        self.set_state(engine, state);
        // Progress of a running download is shown too.
        if !lock(&self.inner).downloads.is_empty() {
            engine.notify();
        }
    }

    // Local changes

    fn db_row(&self, engine: &Engine, key: &str) -> Option<FileRow> {
        engine.db.file(&self.id, key)
    }

    fn announce(&self, link: &Link, entry: &Entry) {
        link.send(&Msg::Change {
            folder: self.id.clone(),
            path: entry.path.clone(),
            entry: Some(entry.clone()),
        });
    }

    fn announce_gone(&self, link: &Link, path: &str) {
        link.send(&Msg::Change {
            folder: self.id.clone(),
            path: path.to_string(),
            entry: None,
        });
    }

    fn scan_all(&self, engine: &Engine, link: &Link) {
        let mut seen = BTreeSet::new();
        let mut owners = BTreeSet::new();
        // Read once: most files haven't changed since the last look.
        let known: HashMap<String, FileRow> = engine
            .db
            .files(&self.id)
            .into_iter()
            .map(|r| (r.key.clone(), r))
            .collect();
        let mut walker = WalkDir::new(&self.path)
            .min_depth(1)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| {
                !(e.depth() == 1 && e.file_name().eq_ignore_ascii_case(paths::META_DIR))
                    && !e.metadata().is_ok_and(|m| fsx::is_reparse_point(&m))
            });
        while let Some(entry) = walker.next() {
            let Ok(entry) = entry else {
                continue;
            };
            if self.stopped.load(Ordering::Relaxed) {
                return;
            }
            let Some(rel) = paths::relative(&self.path, entry.path()) else {
                continue;
            };
            // Not shared, and neither is what such a folder holds.
            if paths::check(&rel).is_err() {
                if !ignore::is_ignored(&rel) {
                    self.observe(engine, link, &rel);
                }
                if entry.file_type().is_dir() {
                    walker.skip_current_dir();
                }
                continue;
            }
            // Linux: a name that differs only in capitals from one before it.
            #[cfg(unix)]
            if seen.contains(&paths::fold(&rel)) && !ignore::is_ignored(&rel) {
                self.problem(&rel, NOT_SHARED_CASE);
                if entry.file_type().is_dir() {
                    walker.skip_current_dir();
                }
                continue;
            }
            if ignore::owner(paths::name(&rel)).is_some() {
                owners.insert(rel);
                continue;
            }
            if ignore::is_ignored(&rel) {
                continue;
            }
            let key = paths::fold(&rel);
            seen.insert(key.clone());
            if let Ok(meta) = entry.metadata() {
                let unchanged = known.get(&key).is_some_and(|r| {
                    if meta.is_dir() {
                        r.hash.as_deref() == Some(DIR_ID)
                    } else {
                        r.hash.as_deref().is_some_and(|h| h != DIR_ID)
                            && r.size == meta.len()
                            && r.mtime == fsx::mtime_ms(&meta)
                    }
                });
                if unchanged {
                    continue;
                }
                if meta.is_file() && self.too_fresh(&meta) {
                    // Still being written; the watcher will report it when it settles.
                    lock(&self.inner).dirty.insert(key, (rel, Instant::now()));
                    continue;
                }
            }
            self.observe(engine, link, &rel);
        }
        for key in known.keys().filter(|k| !seen.contains(*k)) {
            // As it is now: the scan itself may have changed it.
            if let Some(row) = self.db_row(engine, key)
                && row.hash.is_some()
            {
                self.local_deleted(engine, link, &row);
            }
        }
        lock(&self.inner).owners.extend(owners);
    }

    fn too_fresh(&self, meta: &fs::Metadata) -> bool {
        let Some(engine) = self.engine() else {
            return false;
        };
        fsx::now_ms() - fsx::mtime_ms(meta) < engine.tuning.settle.as_millis() as i64
    }

    fn process_dirty(&self, engine: &Engine, link: &Link) {
        let due: Vec<(String, String)> = {
            let mut inner = lock(&self.inner);
            let settle = engine.tuning.settle;
            let due: Vec<String> = inner
                .dirty
                .iter()
                .filter(|(_, (_, at))| at.elapsed() >= settle)
                .map(|(k, _)| k.clone())
                .collect();
            due.into_iter()
                .filter_map(|k| inner.dirty.remove(&k).map(|(rel, _)| (k, rel)))
                .collect()
        };
        for (key, rel) in due {
            let path = paths::native(&self.path, &rel);
            #[cfg(unix)]
            if path.exists() && paths::is_case_twin(&self.path, &rel) {
                self.problem(&rel, NOT_SHARED_CASE);
                continue;
            }
            if path.is_file() && !fsx::can_read(&path) {
                // Still held by the program writing it.
                lock(&self.inner).dirty.insert(key, (rel, Instant::now()));
                continue;
            }
            if path.is_file() && fs::metadata(&path).is_ok_and(|m| self.too_fresh(&m)) {
                lock(&self.inner).dirty.insert(key, (rel, Instant::now()));
                continue;
            }
            self.observe(engine, link, &rel);
        }
    }

    /// Brings the database (and the other PC) up to date.
    fn observe(&self, engine: &Engine, link: &Link, rel: &str) {
        let key = paths::fold(rel);
        let path = match paths::resolve_exact(&self.path, rel) {
            Ok(p) => p,
            Err(e) => {
                log::debug!("co-work: not syncing {rel}: {e}");
                // A name only Linux can use: say so where it is, once
                // (not for everything inside a folder with such a name).
                let parent = paths::parent(rel);
                if paths::check(rel).is_err() && (parent.is_empty() || paths::check(parent).is_ok())
                {
                    if fs::symlink_metadata(paths::native(&self.path, rel)).is_ok() {
                        self.problem(rel, NOT_SHARED_NAME);
                    } else {
                        self.drop_problem(rel);
                    }
                }
                return;
            }
        };
        match fs::symlink_metadata(&path) {
            Ok(m) if fsx::is_reparse_point(&m) => {}
            Ok(m) if m.is_dir() => {
                self.ensure_parents(engine, link, rel);
                let known = self
                    .db_row(engine, &key)
                    .is_some_and(|r| r.hash.as_deref() == Some(DIR_ID));
                if !known {
                    self.record_local(engine, link, rel, &key, DIR_ID.into(), 0, fsx::mtime_ms(&m));
                    // Something moved in: look inside too.
                    for e in WalkDir::new(&path)
                        .min_depth(1)
                        .follow_links(false)
                        .sort_by_file_name()
                        .into_iter()
                        .flatten()
                    {
                        if let Some(child) = paths::relative(&self.path, e.path())
                            && !ignore::is_ignored(&child)
                        {
                            self.observe(engine, link, &child);
                        }
                    }
                }
            }
            Ok(m) => {
                self.ensure_parents(engine, link, rel);
                let (size, mtime) = (m.len(), fsx::mtime_ms(&m));
                let row = self.db_row(engine, &key);
                if let Some(r) = &row
                    && r.hash.is_some()
                    && r.hash.as_deref() != Some(DIR_ID)
                    && r.size == size
                    && r.mtime == mtime
                {
                    return;
                }
                let Ok(hash) = fsx::hash_file(&path) else {
                    // Can't be read now; look again soon.
                    lock(&self.inner)
                        .dirty
                        .insert(key, (rel.to_string(), Instant::now()));
                    return;
                };
                if let Some(r) = &row
                    && r.hash.as_deref() == Some(hash.as_str())
                {
                    // Only the time changed.
                    engine.db.put_file(
                        &self.id,
                        &FileRow {
                            size,
                            mtime,
                            ..r.clone()
                        },
                    );
                    return;
                }
                self.record_local(engine, link, rel, &key, hash, size, mtime);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.drop_problem(rel);
                // Linux: renamed in capitals only, or a name that differed
                // only in capitals went away: the file is still there.
                #[cfg(unix)]
                if let Ok(other) = paths::resolve(&self.path, rel)
                    && other != path
                    && other.exists()
                    && let Some(other_rel) = paths::relative(&self.path, &other)
                {
                    return self.observe(engine, link, &other_rel);
                }
                if let Some(row) = self.db_row(engine, &key)
                    && row.hash.is_some()
                {
                    self.local_deleted(engine, link, &row);
                }
            }
            Err(e) => log::debug!("co-work: can't look at {rel}: {e}"),
        }
    }

    /// Folders above a path are files too (empty folders sync).
    fn ensure_parents(&self, engine: &Engine, link: &Link, rel: &str) {
        let parent = paths::parent(rel);
        if parent.is_empty() {
            return;
        }
        let key = paths::fold(parent);
        if self
            .db_row(engine, &key)
            .is_some_and(|r| r.hash.as_deref() == Some(DIR_ID))
        {
            return;
        }
        self.observe(engine, link, parent);
    }

    #[allow(clippy::too_many_arguments)]
    fn record_local(
        &self,
        engine: &Engine,
        link: &Link,
        rel: &str,
        key: &str,
        hash: String,
        size: u64,
        mtime: i64,
    ) {
        let agreed = self.db_row(engine, key).and_then(|r| r.agreed);
        engine.db.put_file(
            &self.id,
            &FileRow {
                key: key.to_string(),
                path: rel.to_string(),
                size,
                mtime,
                hash: Some(hash.clone()),
                agreed,
            },
        );
        self.announce(
            link,
            &Entry {
                path: rel.to_string(),
                id: hash,
                size,
                mtime,
            },
        );
        lock(&self.inner).eval.insert(key.to_string());
    }

    /// The file (or a folder with everything in it) is gone from this PC.
    fn local_deleted(&self, engine: &Engine, link: &Link, row: &FileRow) {
        let prefix = format!("{}/", row.key);
        for child in engine.db.files(&self.id) {
            if child.key.starts_with(&prefix) && child.hash.is_some() {
                self.local_deleted(engine, link, &child);
            }
        }
        if row.agreed.is_none() {
            engine.db.delete_file(&self.id, &row.key);
        } else {
            engine.db.put_file(
                &self.id,
                &FileRow {
                    hash: None,
                    size: 0,
                    ..row.clone()
                },
            );
        }
        self.announce_gone(link, &row.path);
        lock(&self.inner).eval.insert(row.key.clone());
    }

    // The other PC's list

    fn send_state(&self, engine: &Engine, link: &Link) {
        let entries: Vec<Entry> = engine
            .db
            .files(&self.id)
            .into_iter()
            .filter_map(|r| {
                r.hash.map(|id| Entry {
                    path: r.path,
                    id,
                    size: r.size,
                    mtime: r.mtime,
                })
            })
            .collect();
        let pages: Vec<&[Entry]> = if entries.is_empty() {
            vec![&[]]
        } else {
            entries.chunks(STATE_PAGE).collect()
        };
        let count = pages.len();
        for (i, page) in pages.into_iter().enumerate() {
            link.send(&Msg::State {
                folder: self.id.clone(),
                page: i as u32,
                last: i + 1 == count,
                entries: page.to_vec(),
            });
        }
        let files: Vec<String> = lock(&self.inner).local_editing.iter().cloned().collect();
        link.send(&Msg::Editing {
            folder: self.id.clone(),
            files,
        });
    }

    /// The other PC now has these versions: they are agreed.
    fn process_applied(&self) {
        let applied = std::mem::take(&mut lock(&self.inner).applied);
        for (path, hash) in applied {
            let key = paths::fold(&path);
            {
                let mut inner = lock(&self.inner);
                match &hash {
                    Some(id) => {
                        let mtime = inner.remote.get(&key).map_or(0, |e| e.mtime);
                        let size = inner.remote.get(&key).map_or(0, |e| e.size);
                        inner.remote.insert(
                            key.clone(),
                            Entry {
                                path: path.clone(),
                                id: id.clone(),
                                size,
                                mtime,
                            },
                        );
                    }
                    None => {
                        inner.remote.remove(&key);
                    }
                }
                inner.eval.insert(key);
            }
        }
    }

    fn process_eval(&self, engine: &Arc<Engine>, link: &Arc<Link>) {
        let keys: Vec<String> = {
            let mut inner = lock(&self.inner);
            let now = Instant::now();
            let due: Vec<String> = inner
                .later
                .iter()
                .filter(|(_, at)| **at <= now)
                .map(|(k, _)| k.clone())
                .collect();
            for k in due {
                inner.later.remove(&k);
                inner.eval.insert(k);
            }
            if !inner.remote_complete {
                return;
            }
            std::mem::take(&mut inner.eval).into_iter().collect()
        };
        if keys.is_empty() {
            return;
        }
        for key in keys {
            let (verdict, row, remote_entry) = self.judge(engine, link, &key);
            match verdict {
                Verdict::Nothing => self.settle(engine, &key, row.as_ref(), remote_entry.as_ref()),
                Verdict::Take => {
                    if let Some(e) = remote_entry {
                        self.take(engine, link, &key, e);
                    }
                }
                Verdict::Delete => {
                    let mut inner = lock(&self.inner);
                    inner.held_deletes.insert(key);
                    inner.held_at = Some(Instant::now());
                }
                Verdict::Conflict { keep_mine: true } => {}
                Verdict::Conflict { keep_mine: false } => {
                    if let Some(row) = row {
                        self.resolve_conflict(engine, link, &key, &row);
                    }
                }
            }
        }
    }

    fn judge(
        &self,
        engine: &Engine,
        link: &Link,
        key: &str,
    ) -> (Verdict, Option<FileRow>, Option<Entry>) {
        let win_ties = link.remote_key().is_some_and(|k| engine.my_key().0 < k.0);
        let row = self.db_row(engine, key);
        let local = row.as_ref().and_then(|r| {
            r.hash.as_ref().map(|h| Version {
                id: h.clone(),
                mtime: r.mtime,
            })
        });
        let remote_entry = lock(&self.inner).remote.get(key).cloned();
        let remote = remote_entry.as_ref().map(|e| Version {
            id: e.id.clone(),
            mtime: e.mtime,
        });
        let agreed = row.as_ref().and_then(|r| r.agreed.clone());
        let verdict = decide(local.as_ref(), remote.as_ref(), agreed.as_deref(), win_ties);
        (verdict, row, remote_entry)
    }

    /// Deletions asked for by the other PC wait until they stop coming in, so
    /// that a big deletion is seen as one (see the size guard).
    fn flush_deletes(&self, engine: &Engine, link: &Link) {
        let keys: Vec<String> = {
            let mut inner = lock(&self.inner);
            let quiet = engine.tuning.settle * 2;
            match inner.held_at {
                Some(at) if at.elapsed() >= quiet => {
                    inner.held_at = None;
                    std::mem::take(&mut inner.held_deletes)
                        .into_iter()
                        .collect()
                }
                _ => return,
            }
        };
        let deletes = keys
            .into_iter()
            .filter(|k| self.judge(engine, link, k).0 == Verdict::Delete)
            .collect();
        self.handle_deletes(engine, link, deletes);
    }

    /// Both PCs have the same: remember it as agreed.
    fn settle(&self, engine: &Engine, key: &str, row: Option<&FileRow>, remote: Option<&Entry>) {
        let Some(row) = row else { return };
        match (row.hash.as_deref(), remote) {
            (Some(l), Some(r)) if l == r.id && row.agreed.as_deref() != Some(l) => {
                engine.db.put_file(
                    &self.id,
                    &FileRow {
                        agreed: Some(l.to_string()),
                        ..row.clone()
                    },
                );
            }
            (None, None) => engine.db.delete_file(&self.id, key),
            _ => {}
        }
    }

    fn later(&self, key: &str, after: Duration) {
        lock(&self.inner)
            .later
            .insert(key.to_string(), Instant::now() + after);
    }

    fn take(&self, engine: &Engine, link: &Link, key: &str, entry: Entry) {
        if entry.id == DIR_ID {
            self.take_dir(engine, link, key, &entry);
            return;
        }
        let mut inner = lock(&self.inner);
        let busy = inner.wants.iter().any(|k| k == key)
            || inner
                .downloads
                .iter()
                .any(|d| paths::fold(&d.rel) == key && d.hash == entry.id)
            || inner.waiting.get(key).is_some_and(|w| w.hash == entry.id);
        if !busy {
            inner.wants.push_back(key.to_string());
        }
    }

    fn take_dir(&self, engine: &Engine, link: &Link, key: &str, entry: &Entry) {
        let Ok(path) = paths::resolve(&self.path, &entry.path) else {
            return;
        };
        if path.is_file()
            && let Err(e) =
                history::keep(&engine.db, &self.id, &self.path, &entry.path, &path, false)
        {
            self.problem(
                &entry.path,
                &format!("Can't replace the file with a folder: {e}"),
            );
            self.later(key, RETRY_DELAY * 6);
            return;
        }
        if let Err(e) = fs::create_dir_all(&path) {
            self.problem(&entry.path, &format!("Can't create the folder: {e}"));
            self.later(key, RETRY_DELAY * 6);
            return;
        }
        let mtime = fs::metadata(&path).map_or(0, |m| fsx::mtime_ms(&m));
        engine.db.put_file(
            &self.id,
            &FileRow {
                key: key.to_string(),
                path: entry.path.clone(),
                size: 0,
                mtime,
                hash: Some(DIR_ID.into()),
                agreed: Some(DIR_ID.into()),
            },
        );
        link.send(&Msg::Applied {
            folder: self.id.clone(),
            path: entry.path.clone(),
            hash: Some(DIR_ID.into()),
        });
    }

    fn problem(&self, path: &str, text: &str) {
        let mut inner = lock(&self.inner);
        inner
            .attention
            .retain(|a| !matches!(a, Attention::Problem { path: p, .. } if p == path));
        inner.attention.push(Attention::Problem {
            path: path.to_string(),
            text: text.to_string(),
        });
    }

    /// Only the problem: a waiting version stays.
    fn drop_problem(&self, path: &str) {
        lock(&self.inner)
            .attention
            .retain(|a| !matches!(a, Attention::Problem { path: p, .. } if p == path));
    }

    fn clear_problem(&self, path: &str) {
        lock(&self.inner).attention.retain(|a| {
            !matches!(a, Attention::Problem { path: p, .. } if p == path)
                && !matches!(a, Attention::Waiting(p) if p == path)
        });
    }

    fn handle_deletes(&self, engine: &Engine, link: &Link, mut deletes: Vec<String>) {
        if deletes.is_empty() {
            return;
        }
        let present = engine
            .db
            .files(&self.id)
            .iter()
            .filter(|r| r.hash.is_some())
            .count();
        if deletes.len() > 10 && deletes.len() * 2 > present {
            log::warn!(
                "co-work: the other PC wants to delete {} of {present} files in {}; waiting for approval",
                deletes.len(),
                self.name
            );
            let mut inner = lock(&self.inner);
            inner.pending_deletes.extend(deletes);
            let n = inner.pending_deletes.len();
            inner
                .attention
                .retain(|a| !matches!(a, Attention::Deletions(_)));
            inner.attention.push(Attention::Deletions(n));
            return;
        }
        // Folders last, after what is inside them.
        deletes.sort_by_key(|k| std::cmp::Reverse(k.len()));
        for key in deletes {
            self.delete_local(engine, link, &key);
        }
    }

    /// The person said yes to a big deletion.
    pub fn approve_deletes(&self) {
        let (Some(engine), keys) = (self.engine(), {
            let mut inner = lock(&self.inner);
            inner
                .attention
                .retain(|a| !matches!(a, Attention::Deletions(_)));
            std::mem::take(&mut inner.pending_deletes)
        }) else {
            return;
        };
        let link = engine.link(&self.peer);
        lock(&self.inner).eval.extend(keys.iter().cloned());
        // Run them through the usual decision without the size guard.
        let mut keys = keys;
        keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
        for key in keys {
            self.delete_local(&engine, &link, &key);
        }
        self.poke();
    }

    /// The person said no: keep the files, and let them go back to the other PC.
    pub fn decline_deletes(&self) {
        let mut inner = lock(&self.inner);
        let keys = std::mem::take(&mut inner.pending_deletes);
        inner
            .attention
            .retain(|a| !matches!(a, Attention::Deletions(_)));
        for k in &keys {
            // Pretend the file is new here, so the other PC takes it back.
            inner.remote.remove(k);
        }
        drop(inner);
        let Some(engine) = self.engine() else { return };
        let link = engine.link(&self.peer);
        for key in keys {
            if let Some(row) = self.db_row(&engine, &key) {
                engine.db.put_file(
                    &self.id,
                    &FileRow {
                        agreed: None,
                        ..row.clone()
                    },
                );
                if let Some(id) = row.hash {
                    self.announce(
                        &link,
                        &Entry {
                            path: row.path,
                            id,
                            size: row.size,
                            mtime: row.mtime,
                        },
                    );
                }
            }
        }
        self.poke();
    }

    fn delete_local(&self, engine: &Engine, link: &Link, key: &str) {
        let Some(row) = self.db_row(engine, key) else {
            return;
        };
        let Ok(path) = paths::resolve(&self.path, &row.path) else {
            return;
        };
        let is_dir = row.hash.as_deref() == Some(DIR_ID);
        if path.exists() {
            let done = if is_dir {
                fs::remove_dir(&path)
            } else {
                self.release_mark(engine, key, &path);
                history::keep(&engine.db, &self.id, &self.path, &row.path, &path, true)
            };
            if let Err(e) = done {
                if fsx::is_locked(&e) {
                    lock(&self.inner)
                        .attention
                        .push(Attention::Waiting(row.path.clone()));
                }
                // Not empty yet, or open elsewhere: try again.
                self.later(key, RETRY_DELAY);
                return;
            }
        }
        self.clear_problem(&row.path);
        engine.db.delete_file(&self.id, key);
        link.send(&Msg::Applied {
            folder: self.id.clone(),
            path: row.path,
            hash: None,
        });
    }

    // Conflicts

    /// This PC's version loses the name: it is renamed, and becomes a new file.
    fn resolve_conflict(&self, engine: &Engine, link: &Link, key: &str, row: &FileRow) {
        let Ok(path) = paths::resolve(&self.path, &row.path) else {
            return;
        };
        if !path.exists() {
            return;
        }
        let copy = self.conflict_name(engine, &row.path, row.mtime);
        let Ok(copy_path) = paths::resolve(&self.path, &copy) else {
            return;
        };
        self.release_mark(engine, key, &path);
        if let Err(e) = fs::rename(&path, &copy_path) {
            if fsx::is_locked(&e) {
                lock(&self.inner)
                    .attention
                    .push(Attention::Waiting(row.path.clone()));
            } else {
                self.problem(&row.path, &format!("Can't save a copy: {e}"));
            }
            self.later(key, RETRY_DELAY);
            return;
        }
        log::info!(
            "co-work: both PCs changed a file in {}; one version was kept as a copy",
            self.name
        );
        // The old name is free: take the other PC's version there.
        engine.db.put_file(
            &self.id,
            &FileRow {
                hash: None,
                agreed: None,
                size: 0,
                ..row.clone()
            },
        );
        let copy_key = paths::fold(&copy);
        let (size, mtime) = fs::metadata(&copy_path)
            .map_or((row.size, row.mtime), |m| (m.len(), fsx::mtime_ms(&m)));
        let hash = row.hash.clone().unwrap_or_default();
        engine.db.put_file(
            &self.id,
            &FileRow {
                key: copy_key.clone(),
                path: copy.clone(),
                size,
                mtime,
                hash: Some(hash.clone()),
                agreed: None,
            },
        );
        self.announce(
            link,
            &Entry {
                path: copy.clone(),
                id: hash,
                size,
                mtime,
            },
        );
        {
            let mut inner = lock(&self.inner);
            inner.attention.push(Attention::Conflict {
                path: row.path.clone(),
                copy,
            });
            inner.eval.insert(key.to_string());
            inner.eval.insert(copy_key);
        }
        engine.notify();
    }

    /// `Report (Ana's PC 2026-10-07 14.32).docx`, unused: when that version was
    /// saved, not when the conflict was found.
    fn conflict_name(&self, engine: &Engine, rel: &str, mtime: i64) -> String {
        let who: String = engine
            .my_name()
            .chars()
            .filter(|c| !"<>:\"/\\|?*".contains(*c) && !c.is_control())
            .collect();
        let when = Local
            .timestamp_millis_opt(mtime)
            .single()
            .unwrap_or_else(Local::now)
            .format("%Y-%m-%d %H.%M");
        let name = paths::name(rel);
        let (stem, ext) = match name.rfind('.') {
            Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
            _ => (name, ""),
        };
        let parent = paths::parent(rel);
        let join = |file: String| {
            if parent.is_empty() {
                file
            } else {
                format!("{parent}/{file}")
            }
        };
        let first = join(format!("{stem} ({who} {when}){ext}"));
        let taken = |candidate: &str| {
            engine.db.file(&self.id, &paths::fold(candidate)).is_some()
                || paths::native(&self.path, candidate).exists()
        };
        if !taken(&first) {
            return first;
        }
        (2..)
            .map(|n| join(format!("{stem} ({who} {when}) {n}{ext}")))
            .find(|c| !taken(c))
            .expect("an unused name exists")
    }

    // Fetching

    /// Ask for the next wanted files, a few ahead of what is arriving.
    fn start_download(&self, engine: &Engine, link: &Link) {
        // Wanted files whose contents are already on the way (the partial
        // file is named after them): asked for once that one is done.
        let mut later = Vec::new();
        self.start_downloads(engine, link, &mut later);
        let mut inner = lock(&self.inner);
        for key in later.into_iter().rev() {
            inner.wants.push_front(key);
        }
    }

    fn start_downloads(&self, engine: &Engine, link: &Link, later: &mut Vec<String>) {
        loop {
            let key = {
                let mut inner = lock(&self.inner);
                let coming: u64 = inner.downloads.iter().map(|d| d.size - d.received).sum();
                let full = !inner.downloads.is_empty()
                    && (inner.downloads.len() >= MAX_IN_FLIGHT || coming >= MAX_IN_FLIGHT_BYTES);
                if full || !inner.remote_complete {
                    return;
                }
                let Some(key) = inner.wants.pop_front() else {
                    return;
                };
                key
            };
            let (entry, row, on_the_way) = {
                let inner = lock(&self.inner);
                let entry = inner.remote.get(&key).cloned();
                let on_the_way = entry
                    .as_ref()
                    .is_some_and(|e| inner.downloads.iter().any(|d| d.hash == e.id));
                (entry, self.db_row(engine, &key), on_the_way)
            };
            let Some(entry) = entry else { continue };
            // Already have it (the change was already applied)?
            if row.as_ref().and_then(|r| r.hash.as_deref()) == Some(entry.id.as_str()) {
                continue;
            }
            if on_the_way {
                later.push(key);
                continue;
            }
            let part = fsx::incoming_dir(&self.path).join(format!("{}.part", entry.id));
            if let Some(dir) = part.parent()
                && fs::create_dir_all(dir).is_err()
            {
                return;
            }
            // The same contents may already be here: copy instead of fetching.
            if let Some(same) = engine.db.file_with_hash(&self.id, &entry.id)
                && let Ok(src) = paths::resolve(&self.path, &same.path)
                && fs::copy(&src, &part).is_ok()
                && fsx::hash_file(&part).is_ok_and(|h| h == entry.id)
            {
                self.apply_file(engine, link, &entry.path, &entry.id, entry.mtime, &part);
                continue;
            }
            let mut hasher = blake3::Hasher::new();
            let mut received = 0u64;
            let resume = fs::metadata(&part)
                .ok()
                .filter(|m| m.len() < entry.size && m.len() > 0)
                .map(|m| m.len());
            let mut file = None;
            if let Some(len) = resume
                && let Ok(mut f) = OpenOptions::new().read(true).append(true).open(&part)
            {
                // Resume: take in what is already there.
                let mut buf = vec![0u8; 1 << 20];
                let mut left = len;
                let mut ok = true;
                while left > 0 {
                    // In u64 first: on 32-bit Windows `left as usize` would
                    // drop everything above 4 GiB (and be 0 at exactly 4 GiB).
                    let want = left.min(buf.len() as u64) as usize;
                    match f.read(&mut buf[..want]) {
                        Ok(0) | Err(_) => {
                            ok = false;
                            break;
                        }
                        Ok(n) => {
                            hasher.update(&buf[..n]);
                            left -= n as u64;
                        }
                    }
                }
                if ok {
                    received = len;
                    file = Some(f);
                }
            }
            if file.is_none() {
                hasher = blake3::Hasher::new();
                received = 0;
                file = File::create(&part).ok();
            }
            let Some(file) = file else {
                self.problem(&entry.path, "Can't save the incoming file");
                self.later(&key, RETRY_DELAY * 6);
                continue;
            };
            let id = engine.next_download_id();
            lock(&self.inner).downloads.push(Download {
                id,
                rel: entry.path.clone(),
                hash: entry.id.clone(),
                size: entry.size,
                mtime: entry.mtime,
                part,
                file: Some(file),
                hasher,
                received,
                state: DlState::Receiving,
            });
            if entry.size == received {
                // Nothing left to fetch (a complete partial file).
                self.on_download_end(id, Ok(()));
                continue;
            }
            link.send(&Msg::Get {
                folder: self.id.clone(),
                id,
                path: entry.path.clone(),
                hash: entry.id.clone(),
                offset: received,
            });
        }
    }

    /// Put in place every file that has arrived (or deal with its failure).
    fn finish_download(&self, engine: &Engine, link: &Link) {
        let finished: Vec<Download> = {
            let mut inner = lock(&self.inner);
            let (done, receiving): (Vec<_>, Vec<_>) = std::mem::take(&mut inner.downloads)
                .into_iter()
                .partition(|d| !matches!(d.state, DlState::Receiving));
            inner.downloads = receiving;
            done
        };
        for d in finished {
            self.finish_one(engine, link, d);
        }
    }

    fn finish_one(&self, engine: &Engine, link: &Link, mut d: Download) {
        d.file = None;
        let key = paths::fold(&d.rel);
        match d.state {
            DlState::Done => {
                let got = d.hasher.finalize().to_hex().to_string();
                if got == d.hash {
                    lock(&self.inner).bad_arrivals.remove(&key);
                    self.apply_file(engine, link, &d.rel, &d.hash, d.mtime, &d.part);
                } else {
                    // Damaged or the file changed while it was sent.
                    let _ = fs::remove_file(&d.part);
                    let tries = {
                        let mut inner = lock(&self.inner);
                        let n = inner.bad_arrivals.entry(key.clone()).or_default();
                        *n += 1;
                        *n
                    };
                    if tries >= MAX_BAD_ARRIVALS {
                        self.problem(&d.rel, "Keeps arriving damaged");
                    }
                    self.later(&key, RETRY_DELAY);
                }
            }
            DlState::Failed(reason, keep) => {
                log::info!("co-work: fetching a file in {} failed: {reason}", self.name);
                if !keep {
                    let _ = fs::remove_file(&d.part);
                }
                self.later(&key, RETRY_DELAY);
            }
            DlState::Receiving => {}
        }
    }

    /// Put a received file in place: the old one goes to history first.
    fn apply_file(
        &self,
        engine: &Engine,
        link: &Link,
        rel: &str,
        hash: &str,
        mtime: i64,
        source: &Path,
    ) {
        let key = paths::fold(rel);
        let Ok(target) = paths::resolve(&self.path, rel) else {
            return;
        };
        // Has the file here changed since the decision was made?
        let row = self.db_row(engine, &key);
        let on_disk = fs::symlink_metadata(&target).ok();
        let changed_here = match (&row, &on_disk) {
            (Some(r), Some(m)) if r.hash.is_some() && !m.is_dir() => {
                r.size != m.len() || r.mtime != fsx::mtime_ms(m)
            }
            (Some(r), Some(m)) if r.hash.is_some() && m.is_dir() => {
                r.hash.as_deref() != Some(DIR_ID)
            }
            (Some(r), None) => r.hash.is_some(),
            (None, Some(_)) => true,
            (Some(r), Some(_)) => r.hash.is_none(),
            (None, None) => false,
        };
        if changed_here {
            self.observe(engine, link, rel);
            lock(&self.inner).eval.insert(key);
            return;
        }
        // Linux: replacing a file keeps who may run or change it.
        #[cfg(unix)]
        let mut permissions = None;
        if on_disk.is_some() {
            self.release_mark(engine, &key, &target);
            #[cfg(unix)]
            {
                permissions = fs::metadata(&target).ok().map(|m| m.permissions());
            }
            // Open in an office program here: LibreOffice (and Linux) don't
            // lock the document, so its lock file says so.
            let open_here = lock(&self.inner)
                .local_editing
                .iter()
                .any(|p| paths::fold(p) == key);
            let kept = if open_here {
                Err(None)
            } else {
                history::keep(&engine.db, &self.id, &self.path, rel, &target, false).map_err(Some)
            };
            if let Err(e) = kept {
                if e.as_ref().is_none_or(fsx::is_locked) {
                    let mut inner = lock(&self.inner);
                    inner.waiting.insert(
                        key,
                        Waiting {
                            rel: rel.to_string(),
                            hash: hash.to_string(),
                            mtime,
                            source: source.to_path_buf(),
                        },
                    );
                    if !inner
                        .attention
                        .iter()
                        .any(|a| matches!(a, Attention::Waiting(p) if p == rel))
                    {
                        inner.attention.push(Attention::Waiting(rel.to_string()));
                    }
                } else if let Some(e) = e {
                    self.problem(rel, &format!("Can't replace the file: {e}"));
                    self.later(&key, RETRY_DELAY * 6);
                }
                return;
            }
        }
        if let Some(parent) = target.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(e) = fs::rename(source, &target) {
            self.problem(rel, &format!("Can't save the file: {e}"));
            self.later(&key, RETRY_DELAY * 6);
            return;
        }
        let _ = fsx::set_mtime(&target, mtime);
        // After the time, which needs the file writable.
        #[cfg(unix)]
        if let Some(permissions) = permissions {
            let _ = fs::set_permissions(&target, permissions);
        }
        let (size, actual) =
            fs::metadata(&target).map_or((0, mtime), |m| (m.len(), fsx::mtime_ms(&m)));
        engine.db.put_file(
            &self.id,
            &FileRow {
                key: key.clone(),
                path: rel.to_string(),
                size,
                mtime: actual,
                hash: Some(hash.to_string()),
                agreed: Some(hash.to_string()),
            },
        );
        self.clear_problem(rel);
        lock(&self.inner).waiting.remove(&key);
        link.send(&Msg::Applied {
            folder: self.id.clone(),
            path: rel.to_string(),
            hash: Some(hash.to_string()),
        });
        lock(&self.inner).marks_now = true;
        engine.notify();
    }

    /// Files that waited for a program to close get another try.
    fn retry_waiting(&self, engine: &Engine, link: &Link) {
        let waiting: Vec<(String, Waiting)> = std::mem::take(&mut lock(&self.inner).waiting)
            .into_iter()
            .collect();
        for (key, w) in waiting {
            let still = lock(&self.inner)
                .remote
                .get(&key)
                .is_some_and(|e| e.id == w.hash);
            if !still || !w.source.exists() {
                self.clear_problem(&w.rel);
                continue;
            }
            self.apply_file(engine, link, &w.rel, &w.hash, w.mtime, &w.source);
        }
    }

    // Files being edited

    fn check_editing(&self, engine: &Engine, link: &Link) {
        let owners: Vec<String> = lock(&self.inner).owners.iter().cloned().collect();
        if owners.is_empty() && lock(&self.inner).local_editing.is_empty() {
            return;
        }
        let mut alive = BTreeSet::new();
        let mut open = BTreeSet::new();
        for owner in owners {
            let path = paths::native(&self.path, &owner);
            if !path.exists() {
                continue;
            }
            alive.insert(owner.clone());
            let Some(kind) = ignore::owner(paths::name(&owner)) else {
                continue;
            };
            let dir = paths::parent(&owner);
            let dir_path = path.parent().map(Path::to_path_buf).unwrap_or_default();
            let Ok(entries) = fs::read_dir(&dir_path) else {
                continue;
            };
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !kind.matches(&name) || !e.path().is_file() {
                    continue;
                }
                let rel = if dir.is_empty() {
                    name
                } else {
                    format!("{dir}/{name}")
                };
                if paths::check(&rel).is_ok()
                    && !ignore::is_ignored(&rel)
                    // LibreOffice doesn't lock the document: its file is
                    // taken at its word.
                    && (matches!(kind, ignore::Owner::LibreOffice(_))
                        || fsx::is_being_edited(&e.path()))
                {
                    open.insert(rel);
                }
            }
        }
        let mut inner = lock(&self.inner);
        inner.owners = alive;
        if inner.local_editing != open {
            inner.local_editing = open.clone();
            inner.marks_now = true;
            drop(inner);
            link.send(&Msg::Editing {
                folder: self.id.clone(),
                files: open.into_iter().collect(),
            });
            engine.notify();
        }
    }

    /// While the other PC edits a file, this PC's copy is read-only, unless
    /// it is being edited here too.
    fn refresh_marks(&self, engine: &Engine) {
        let (editing, local, unlocked, busy): (
            BTreeSet<String>,
            BTreeSet<String>,
            bool,
            BTreeSet<String>,
        ) = {
            let inner = lock(&self.inner);
            let mut busy: BTreeSet<String> = inner.wants.iter().cloned().collect();
            busy.extend(inner.waiting.keys().cloned());
            busy.extend(inner.eval.iter().cloned());
            busy.extend(inner.downloads.iter().map(|d| paths::fold(&d.rel)));
            (
                inner
                    .remote_editing
                    .iter()
                    .map(|p| paths::fold(p))
                    .collect(),
                inner.local_editing.iter().map(|p| paths::fold(p)).collect(),
                inner.unlocked,
                busy,
            )
        };
        let marked: BTreeSet<String> = engine.db.marks(&self.id).into_iter().collect();
        for key in &marked {
            // The mark stays while the other PC edits the file, and until its
            // last save has arrived here.
            let stays = !unlocked && (editing.contains(key) || busy.contains(key));
            if !stays {
                self.clear_mark(engine, key);
            }
        }
        if unlocked {
            return;
        }
        for key in &editing {
            if marked.contains(key) || local.contains(key) {
                continue;
            }
            let Some(row) = engine.db.file(&self.id, key) else {
                continue;
            };
            if row.hash.is_none() || row.hash.as_deref() == Some(DIR_ID) {
                continue;
            }
            let Ok(path) = paths::resolve(&self.path, &row.path) else {
                continue;
            };
            // A file the person made read-only themselves is left alone.
            if path.is_file() && !fsx::is_readonly(&path) && fsx::set_readonly(&path, true).is_ok()
            {
                engine.db.add_mark(&self.id, key);
            }
        }
        engine.notify();
    }

    fn clear_mark(&self, engine: &Engine, key: &str) {
        if let Some(row) = engine.db.file(&self.id, key)
            && let Ok(path) = paths::resolve(&self.path, &row.path)
            && path.exists()
        {
            let _ = fsx::set_readonly(&path, false);
        }
        engine.db.remove_mark(&self.id, key);
    }

    /// Before this PC changes a file itself, take back its read-only mark.
    fn release_mark(&self, engine: &Engine, key: &str, path: &Path) {
        if engine.db.marks(&self.id).iter().any(|m| m == key) {
            let _ = fsx::set_readonly(path, false);
            engine.db.remove_mark(&self.id, key);
        }
    }

    /// The other PC is away and the person wants to edit anyway.
    pub fn unlock(&self) {
        lock(&self.inner).unlocked = true;
        self.poke();
        if let Some(engine) = self.engine() {
            for key in engine.db.marks(&self.id) {
                self.clear_mark(&engine, &key);
            }
            engine.notify();
        }
    }

    // History

    pub fn versions(&self) -> Vec<VersionView> {
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        engine
            .db
            .all_versions(&self.id)
            .into_iter()
            .map(|v| VersionView {
                id: v.id,
                path: v.path,
                when: Local
                    .timestamp_millis_opt(v.at)
                    .single()
                    .map_or_else(String::new, |t| t.format("%Y-%m-%d %H:%M").to_string()),
                deleted: v.deleted,
            })
            .collect()
    }

    /// Where a stored version is, to open it.
    pub fn version_path(&self, id: i64) -> Option<PathBuf> {
        let v = self.engine()?.db.version(id)?;
        let path = history::dir(&self.path).join(&v.stored);
        path.exists().then_some(path)
    }

    /// Put an old version back as the current file (done by the worker).
    pub fn restore(&self, version: i64) {
        lock(&self.inner).restores.push(version);
        self.poke();
    }

    fn process_restores(&self, engine: &Engine, link: &Link) {
        let restores = std::mem::take(&mut lock(&self.inner).restores);
        for id in restores {
            let Some(v) = engine.db.version(id) else {
                continue;
            };
            if let Err(e) = self.restore_one(engine, link, &v.path, &v.stored) {
                engine.add_notice(format!("Couldn't restore {}: {e}", paths::name(&v.path)));
            }
        }
    }

    fn restore_one(&self, engine: &Engine, link: &Link, rel: &str, stored: &str) -> io::Result<()> {
        let source = history::dir(&self.path).join(stored);
        let target = paths::resolve(&self.path, rel)?;
        let key = paths::fold(rel);
        let temp = fsx::incoming_dir(&self.path).join(format!("restore-{}", uuid::Uuid::new_v4()));
        if let Some(dir) = temp.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::copy(&source, &temp)?;
        // Whatever is there now is kept too.
        if target.exists() {
            self.release_mark(engine, &key, &target);
            history::keep(&engine.db, &self.id, &self.path, rel, &target, false)?;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&temp, &target)?;
        let _ = fsx::set_mtime(&target, fsx::now_ms());
        // An ordinary change from here on.
        self.observe(engine, link, rel);
        engine.notify();
        Ok(())
    }

    // For the panel

    pub fn view(&self) -> FolderView {
        let inner = lock(&self.inner);
        let editing: BTreeSet<String> =
            inner.local_editing.iter().map(|p| paths::fold(p)).collect();
        let both: Vec<String> = inner
            .remote_editing
            .iter()
            .filter(|p| editing.contains(&paths::fold(p)))
            .cloned()
            .collect();
        let state = if inner.missing {
            SyncState::Missing
        } else {
            inner.state.clone().unwrap_or(SyncState::Syncing(0))
        };
        FolderView {
            state,
            attention: inner.attention.clone(),
            remote_editing: inner.remote_editing.iter().cloned().collect(),
            both_editing: both,
            locked: !inner.remote_editing.is_empty() || !self.marks_empty(),
            // The other PC sends them in turn: the first is the one arriving.
            downloading: inner.downloads.first().map(|d| Progress {
                path: d.rel.clone(),
                done: d.received,
                total: d.size,
            }),
            uploading: inner.uploading.clone(),
        }
    }

    fn marks_empty(&self) -> bool {
        self.engine()
            .is_none_or(|e| e.db.marks(&self.id).is_empty())
    }

    pub fn has_marks(&self) -> bool {
        !self.marks_empty()
    }

    pub fn files(&self) -> Vec<FileView> {
        let Some(engine) = self.engine() else {
            return Vec::new();
        };
        let inner = lock(&self.inner);
        let editing: BTreeSet<String> = inner
            .remote_editing
            .iter()
            .map(|p| paths::fold(p))
            .collect();
        let wanted: BTreeSet<&String> = inner.wants.iter().chain(inner.waiting.keys()).collect();
        let downloading: BTreeSet<String> = inner
            .downloads
            .iter()
            .map(|d| paths::fold(&d.rel))
            .collect();
        engine
            .db
            .files(&self.id)
            .into_iter()
            .filter(|r| r.hash.is_some())
            .map(|r| {
                let dir = r.hash.as_deref() == Some(DIR_ID);
                let state = if editing.contains(&r.key) {
                    FileState::Editing
                } else if wanted.contains(&r.key) || downloading.contains(&r.key) {
                    FileState::Fetching
                } else if r.hash == r.agreed {
                    FileState::Synced
                } else if r.agreed.is_none() {
                    FileState::Waiting
                } else {
                    FileState::Sending
                };
                FileView {
                    path: r.path,
                    dir,
                    size: r.size,
                    state,
                }
            })
            .collect()
    }

    /// Files still to be fetched or applied here.
    pub fn pending(&self) -> usize {
        let inner = lock(&self.inner);
        inner.wants.len() + inner.downloads.len() + inner.waiting.len()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mass_deletion_guard_numbers() {
        // More than 10 and more than half.
        let blocked = |deletes: usize, present: usize| deletes > 10 && deletes * 2 > present;
        assert!(blocked(11, 20));
        assert!(!blocked(10, 10));
        assert!(!blocked(11, 40));
        assert!(blocked(100, 150));
    }
}
