//! Co-work: keeping a folder in sync between this PC and one other device.
//!
//! The design is in `docs/cowork.md`. In short:
//!
//! * A shared folder is between exactly two contacts. Asking, and
//!   answering, happens over an encrypted [`session`] between them, which
//!   also carries the files.
//! * Each side remembers, per file, the version both last agreed on
//!   ([`decide`]); from that and what both have now, both reach the same
//!   decision without asking each other.
//! * Everything that touches a shared folder runs on that folder's worker
//!   thread ([`folder`]); nothing replaces or deletes a file without keeping
//!   it in [`history`] first.
//!
//! The engine is independent of chat and the UI. It reads the device list
//! and keys from [`Shared`] and gets its connections from the listener.

pub mod db;
pub mod decide;
pub mod folder;
pub mod fsx;
pub mod history;
pub mod ignore;
pub mod paths;
pub mod session;
pub mod wire;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use db::{Db, FolderRow, FolderState};
pub use folder::{
    Attention, FileState, FileView, Folder, FolderView, Progress, SyncState, VersionView,
};
use session::{Link, Session};
use wire::Msg;

use crate::model::{Shared, lock};
use crate::proto::CoworkRequest;
use crate::secure::{Key, SecureStream};

/// The reply to a co-work session from a device that isn't a contact; the
/// other PC then counts what it offered as declined.
pub const NOT_A_CONTACT: &str = "This PC isn't a contact";

/// Timings; tests shorten them.
#[derive(Clone, Debug)]
pub struct Tuning {
    /// A changed file is looked at once it has been quiet this long.
    pub settle: Duration,
    /// The whole folder is scanned again this often, in case the watcher missed something.
    pub scan_every: Duration,
    /// How often open Office files are looked for.
    pub edit_every: Duration,
    /// How often files waiting for a program to close are tried again.
    pub retry_every: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            settle: Duration::from_secs(2),
            scan_every: Duration::from_secs(600),
            edit_every: Duration::from_secs(5),
            retry_every: Duration::from_secs(5),
        }
    }
}

/// A file the other PC asked for.
pub struct FolderJob {
    pub folder: String,
    pub id: u32,
    pub path: String,
    pub hash: String,
    pub offset: u64,
}

/// A request to share, waiting for an answer.
#[derive(Clone, Debug)]
pub struct ShareRow {
    pub id: String,
    pub name: String,
}

pub struct Engine {
    shared: Weak<Shared>,
    pub(crate) db: Db,
    pub tuning: Tuning,
    rows: Mutex<Vec<FolderRow>>,
    folders: Mutex<HashMap<String, Arc<Folder>>>,
    links: Mutex<HashMap<String, Arc<Link>>>,
    declined: Mutex<HashSet<String>>,
    notices: Mutex<Vec<String>>,
    next_download: AtomicU32,
    stopped: AtomicBool,
}

/// Start the engine for this run: it keeps its data in `cowork.db` and
/// registers itself in `shared`.
pub fn init(shared: &Arc<Shared>) {
    let path = crate::config::data_file("cowork", "db");
    if let Err(e) = Engine::start(shared, path.as_deref(), Tuning::default()) {
        shared.warn(
            "cowork",
            format!("Working on folders together is unavailable: {e}"),
        );
    }
}

impl Engine {
    /// Open the database (`None`: in memory), restore the shared folders and
    /// start working on them. The engine is also registered in `shared`.
    pub fn start(
        shared: &Arc<Shared>,
        db_path: Option<&Path>,
        tuning: Tuning,
    ) -> Result<Arc<Engine>, String> {
        let db = Db::open(db_path).map_err(|e| e.to_string())?;
        let rows = db.folders();
        let engine = Arc::new(Engine {
            shared: Arc::downgrade(shared),
            db,
            tuning,
            rows: Mutex::new(rows.clone()),
            folders: Mutex::new(HashMap::new()),
            links: Mutex::new(HashMap::new()),
            declined: Mutex::new(HashSet::new()),
            notices: Mutex::new(Vec::new()),
            next_download: AtomicU32::new(1),
            stopped: AtomicBool::new(false),
        });
        for row in rows {
            if row.state == FolderState::Active {
                engine.activate(&row);
            }
            if row.state != FolderState::Requested {
                engine.ensure_link(&row.peer);
            }
        }
        // The first engine registered stays (tests make more than one `Shared`).
        let _ = shared.cowork.set(engine.clone());
        Ok(engine)
    }

    /// Stop everything (closing connections and workers).
    pub fn shutdown(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        for f in lock(&self.folders).values() {
            f.stop();
        }
        for l in lock(&self.links).values() {
            if let Some(s) = l.session() {
                s.close();
            }
            l.poke();
        }
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }

    pub(crate) fn shared(&self) -> Option<Arc<Shared>> {
        self.shared.upgrade()
    }

    pub(crate) fn notify(&self) {
        if let Some(s) = self.shared() {
            s.notify();
        }
    }

    pub(crate) fn my_key(&self) -> Key {
        self.shared().map_or(Key([0; 32]), |s| s.identity.public)
    }

    pub(crate) fn my_name(&self) -> String {
        self.shared().map_or_else(String::new, |s| s.config().name)
    }

    pub fn peer_name(&self, uuid: &str) -> String {
        self.shared()
            .and_then(|s| lock(&s.peers).get(uuid).map(|p| p.name.clone()))
            .unwrap_or_else(|| "The other PC".into())
    }

    pub(crate) fn peer_online(&self, uuid: &str) -> bool {
        self.shared().is_some_and(|s| {
            let timeout = s.offline_after();
            lock(&s.peers)
                .get(uuid)
                .is_some_and(|p| p.is_online(timeout))
        })
    }

    pub(crate) fn next_download_id(&self) -> u32 {
        self.next_download.fetch_add(1, Ordering::Relaxed)
    }

    pub fn add_notice(&self, text: String) {
        lock(&self.notices).push(text);
        self.notify();
    }

    /// Short messages for the person (a share was declined...), once each.
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.notices))
    }

    pub fn link(&self, peer: &str) -> Arc<Link> {
        lock(&self.links)
            .entry(peer.to_string())
            .or_insert_with(|| Arc::new(Link::new(peer)))
            .clone()
    }

    fn ensure_link(self: &Arc<Self>, peer: &str) {
        let link = self.link(peer);
        session::ensure_thread(self, &link);
    }

    /// Whether anything is shared (or being asked) with the device.
    pub(crate) fn has_folders_with(&self, peer: &str) -> bool {
        lock(&self.rows).iter().any(|r| r.peer == peer)
    }

    fn row(&self, id: &str) -> Option<FolderRow> {
        lock(&self.rows).iter().find(|r| r.id == id).cloned()
    }

    fn put_row(&self, row: FolderRow) {
        self.db.put_folder(&row);
        let mut rows = lock(&self.rows);
        match rows.iter_mut().find(|r| r.id == row.id) {
            Some(r) => *r = row,
            None => rows.push(row),
        }
        drop(rows);
        self.notify();
    }

    fn remove_row(&self, id: &str) {
        self.db.delete_folder(id);
        lock(&self.rows).retain(|r| r.id != id);
        if let Some(f) = lock(&self.folders).remove(id) {
            f.stop();
        }
        self.notify();
    }

    fn activate(self: &Arc<Self>, row: &FolderRow) {
        if let Some(folder) = Folder::new(self, row) {
            lock(&self.folders).insert(row.id.clone(), folder.clone());
            folder.spawn();
            // The other side may have sent its list before this folder existed.
            self.link(&row.peer).send(&Msg::Resync {
                folder: row.id.clone(),
            });
        }
    }

    // For the UI

    /// Requests from the device that wait for an answer here.
    pub fn requests(&self, peer: &str) -> Vec<ShareRow> {
        self.share_rows(peer, FolderState::Requested)
    }

    /// Requests made here that the device hasn't answered.
    pub fn offers(&self, peer: &str) -> Vec<ShareRow> {
        self.share_rows(peer, FolderState::Offered)
    }

    fn share_rows(&self, peer: &str, state: FolderState) -> Vec<ShareRow> {
        lock(&self.rows)
            .iter()
            .filter(|r| r.peer == peer && r.state == state)
            .map(|r| ShareRow {
                id: r.id.clone(),
                name: r.name.clone(),
            })
            .collect()
    }

    /// Every request waiting for an answer here, with the device it came from.
    pub fn all_requests(&self) -> Vec<(String, ShareRow)> {
        lock(&self.rows)
            .iter()
            .filter(|r| r.state == FolderState::Requested)
            .map(|r| {
                (
                    r.peer.clone(),
                    ShareRow {
                        id: r.id.clone(),
                        name: r.name.clone(),
                    },
                )
            })
            .collect()
    }

    /// Every shared folder.
    pub fn all_folders(&self) -> Vec<Arc<Folder>> {
        lock(&self.folders).values().cloned().collect()
    }

    /// The folders shared with the device, by name.
    pub fn folders_with(&self, peer: &str) -> Vec<Arc<Folder>> {
        let mut list: Vec<Arc<Folder>> = lock(&self.folders)
            .values()
            .filter(|f| f.peer == peer)
            .cloned()
            .collect();
        list.sort_by_key(|f| f.name.to_lowercase());
        list
    }

    pub fn folder(&self, id: &str) -> Option<Arc<Folder>> {
        lock(&self.folders).get(id).cloned()
    }

    /// Where an accepted folder goes unless the person picks another place.
    pub fn default_path(&self, name: &str) -> PathBuf {
        let base = crate::config::documents_folder()
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let base = base.join("LANShare");
        match crate::config::profile() {
            Some(p) => base.join(format!("{name}-{p}")),
            None => base.join(name),
        }
    }

    // Sharing

    /// Ask `peer` to work on `path` together.
    pub fn share(self: &Arc<Self>, peer: &str, path: &Path) -> Result<(), String> {
        let shared = self.shared().ok_or("LANShare is closing")?;
        let name = self.peer_name(peer);
        if !shared.trust.is_contact(peer) {
            return Err(format!("{name} isn't a contact yet"));
        }
        if !path.is_dir() {
            return Err("That folder isn't there".into());
        }
        self.check_free(path)?;
        let id = uuid::Uuid::new_v4().to_string();
        write_id(path, &id).map_err(|e| format!("Can't use that folder: {e}"))?;
        self.put_row(FolderRow {
            id,
            peer: peer.to_string(),
            name: folder_name(path),
            path: Some(path.to_path_buf()),
            state: FolderState::Offered,
        });
        self.ensure_link(peer);
        self.link(peer).poke();
        Ok(())
    }

    /// A folder can't be inside another shared folder or contain one.
    fn check_free(&self, path: &Path) -> Result<(), String> {
        let mine = components(path);
        for r in lock(&self.rows).iter() {
            let Some(other) = r.path.as_deref().map(components) else {
                continue;
            };
            let n = mine.len().min(other.len());
            if mine[..n] == other[..n] {
                return Err(format!(
                    "That folder overlaps with {}, which is already shared",
                    r.name
                ));
            }
        }
        Ok(())
    }

    /// Accept a request and put the folder at `path`.
    pub fn accept(self: &Arc<Self>, id: &str, path: &Path) -> Result<(), String> {
        let mut row = self
            .row(id)
            .filter(|r| r.state == FolderState::Requested)
            .ok_or("That request is gone")?;
        std::fs::create_dir_all(path).map_err(|e| format!("Can't use that folder: {e}"))?;
        self.check_free(path)?;
        write_id(path, id).map_err(|e| format!("Can't use that folder: {e}"))?;
        row.path = Some(path.to_path_buf());
        row.state = FolderState::Active;
        self.put_row(row.clone());
        self.activate(&row);
        self.ensure_link(&row.peer);
        self.link(&row.peer).send(&Msg::ShareAnswer {
            folder: id.to_string(),
            accepted: true,
        });
        Ok(())
    }

    pub fn decline(&self, id: &str) {
        let Some(row) = self.row(id).filter(|r| r.state == FolderState::Requested) else {
            return;
        };
        lock(&self.declined).insert(id.to_string());
        self.link(&row.peer).send(&Msg::ShareAnswer {
            folder: id.to_string(),
            accepted: false,
        });
        self.remove_row(id);
    }

    /// Stop sharing (or withdraw a request); the files stay where they are.
    pub fn stop(self: &Arc<Self>, id: &str) {
        let Some(mut row) = self.row(id) else { return };
        if row.state == FolderState::Requested {
            return self.decline(id);
        }
        if let Some(f) = lock(&self.folders).remove(id) {
            f.stop();
        }
        if let Some(path) = &row.path {
            let meta = path.join(paths::META_DIR);
            let _ = std::fs::remove_file(meta.join("id"));
            let _ = std::fs::remove_dir_all(meta.join("incoming"));
        }
        self.db.delete_folder(id);
        row.state = FolderState::Stopping;
        row.path = None;
        self.put_row(row.clone());
        let link = self.link(&row.peer);
        link.send(&Msg::ShareStop {
            folder: id.to_string(),
        });
        self.ensure_link(&row.peer);
    }

    /// `peer` refused a session because this PC isn't its contact (any more):
    /// what was offered to it counts as declined, and stops it can't take
    /// are dropped.
    pub(crate) fn refused_by(self: &Arc<Self>, peer: &str) {
        let rows: Vec<FolderRow> = lock(&self.rows)
            .iter()
            .filter(|r| r.peer == peer)
            .cloned()
            .collect();
        for row in rows {
            match row.state {
                FolderState::Offered => self.on_share_answer(peer, row.id, false),
                FolderState::Stopping => self.remove_row(&row.id),
                _ => {}
            }
        }
        self.notify();
    }

    /// Whether co-work sessions with `peer` may run: it is a contact, or a
    /// folder shared with it still has to tell it that sharing stopped.
    pub fn may_connect(&self, shared: &Shared, peer: &str) -> bool {
        shared.trust.is_contact(peer)
            || lock(&self.rows)
                .iter()
                .any(|r| r.peer == peer && r.state == FolderState::Stopping)
    }

    /// Stop everything shared with `peer` (it is no longer a contact):
    /// folders, requests made here and requests from it. The files stay.
    pub fn stop_all_with(self: &Arc<Self>, peer: &str) {
        let ids: Vec<String> = lock(&self.rows)
            .iter()
            .filter(|r| r.peer == peer && r.state != FolderState::Stopping)
            .map(|r| r.id.clone())
            .collect();
        for id in ids {
            self.stop(&id);
        }
    }

    // From the other PC

    /// A connection from a contact arrived (see `recv`).
    pub fn accept_session(self: &Arc<Self>, stream: SecureStream, _request: &CoworkRequest) {
        let link = self.link(&stream.remote().uuid);
        session::run(self, &link, stream, false);
    }

    /// A connection is up: say what is open, and let the folders send their lists.
    pub(crate) fn session_up(self: &Arc<Self>, link: &Arc<Link>, session: &Arc<Session>) {
        for f in self.folders_with(&link.peer) {
            f.session_started();
        }
        session.send(&Msg::Hello {
            name: self.my_name(),
            version: crate::VERSION.into(),
        });
        for row in lock(&self.rows)
            .clone()
            .into_iter()
            .filter(|r| r.peer == link.peer)
        {
            match row.state {
                FolderState::Offered => {
                    session.send(&Msg::ShareRequest {
                        folder: row.id,
                        name: row.name,
                    });
                }
                FolderState::Stopping => {
                    session.send(&Msg::ShareStop { folder: row.id });
                }
                _ => {}
            }
        }
        self.notify();
    }

    pub(crate) fn session_down(&self, link: &Arc<Link>) {
        for f in self.folders_with(&link.peer) {
            f.wake();
        }
        self.notify();
    }

    pub(crate) fn on_message(
        self: &Arc<Self>,
        link: &Arc<Link>,
        session: &Arc<Session>,
        msg: Msg,
        jobs: &Sender<FolderJob>,
    ) {
        let peer = &link.peer;
        let folder_of = |id: &str| self.folder(id).filter(|f| &f.peer == peer);
        match msg {
            Msg::Hello { version, .. } => {
                log::info!("co-work: {peer} runs LANShare {version}");
            }
            Msg::Ping => {}
            Msg::ShareRequest { folder, name } => {
                self.on_share_request(link, session, folder, name)
            }
            Msg::ShareAnswer { folder, accepted } => self.on_share_answer(peer, folder, accepted),
            Msg::ShareStop { folder } => self.on_share_stop(peer, session, folder),
            Msg::Resync { folder } => {
                if let Some(f) = folder_of(&folder) {
                    f.resend_state();
                }
            }
            Msg::State {
                folder,
                page,
                last,
                entries,
            } => {
                if let Some(f) = folder_of(&folder) {
                    f.on_state(page, last, entries);
                }
            }
            Msg::Change {
                folder,
                path,
                entry,
            } => {
                if let Some(f) = folder_of(&folder) {
                    f.on_change(path, entry);
                }
            }
            Msg::Applied { folder, path, hash } => {
                if let Some(f) = folder_of(&folder) {
                    f.on_applied(path, hash);
                }
            }
            Msg::Editing { folder, files } => {
                if let Some(f) = folder_of(&folder) {
                    f.on_editing(files);
                }
            }
            Msg::Get {
                folder,
                id,
                path,
                hash,
                offset,
            } => {
                let _ = jobs.send(FolderJob {
                    folder,
                    id,
                    path,
                    hash,
                    offset,
                });
            }
            Msg::GetFailed { id, reason } => {
                for f in self.folders_with(peer) {
                    if f.on_download_end(id, Err(reason.clone())) {
                        break;
                    }
                }
            }
            Msg::FileDone { id } => {
                for f in self.folders_with(peer) {
                    if f.on_download_end(id, Ok(())) {
                        break;
                    }
                }
            }
        }
    }

    pub(crate) fn on_data(&self, link: &Arc<Link>, id: u32, offset: u64, bytes: &[u8]) {
        for f in self.folders_with(&link.peer) {
            if f.on_data(id, offset, bytes) {
                break;
            }
        }
    }

    /// Send a file the other PC asked for (on the connection's server thread).
    pub(crate) fn serve(&self, link: &Arc<Link>, session: &Arc<Session>, job: FolderJob) {
        match self.folder(&job.folder).filter(|f| f.peer == link.peer) {
            Some(f) => f.serve(session, job),
            None => {
                session.send(&Msg::GetFailed {
                    id: job.id,
                    reason: "not shared".into(),
                });
            }
        }
    }

    fn on_share_request(&self, link: &Arc<Link>, session: &Arc<Session>, id: String, name: String) {
        let peer = &link.peer;
        match self.row(&id) {
            Some(r) if &r.peer != peer => {}
            Some(r) => match r.state {
                FolderState::Active => {
                    session.send(&Msg::ShareAnswer {
                        folder: id,
                        accepted: true,
                    });
                }
                FolderState::Stopping => {
                    session.send(&Msg::ShareStop { folder: id });
                }
                // Already asked, or crossed with our own request.
                FolderState::Requested | FolderState::Offered => {}
            },
            None if lock(&self.declined).contains(&id) => {
                session.send(&Msg::ShareAnswer {
                    folder: id,
                    accepted: false,
                });
            }
            // Only contacts share folders (a session can outlive removing one).
            None if !self.shared().is_some_and(|s| s.trust.is_contact(peer)) => {
                session.send(&Msg::ShareAnswer {
                    folder: id,
                    accepted: false,
                });
            }
            None => {
                // Names come from the other PC: keep only what a folder name can hold.
                let name: String = name
                    .chars()
                    .filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c))
                    .take(100)
                    .collect();
                let name = name.trim().trim_end_matches(['.', ' ']).to_string();
                let name = if name.is_empty() {
                    "Shared folder".to_string()
                } else {
                    name
                };
                log::info!("co-work: {peer} wants to share a folder");
                self.put_row(FolderRow {
                    id,
                    peer: peer.clone(),
                    name,
                    path: None,
                    state: FolderState::Requested,
                });
            }
        }
    }

    fn on_share_answer(self: &Arc<Self>, peer: &str, id: String, accepted: bool) {
        let Some(mut row) = self
            .row(&id)
            .filter(|r| r.peer == peer && r.state == FolderState::Offered)
        else {
            return;
        };
        if accepted {
            row.state = FolderState::Active;
            self.put_row(row.clone());
            self.activate(&row);
        } else {
            if let Some(path) = &row.path {
                let _ = std::fs::remove_file(path.join(paths::META_DIR).join("id"));
            }
            self.remove_row(&id);
            self.add_notice(format!(
                "{} declined to share {}",
                self.peer_name(peer),
                row.name
            ));
        }
    }

    fn on_share_stop(&self, peer: &str, session: &Arc<Session>, id: String) {
        let Some(row) = self.row(&id).filter(|r| r.peer == peer) else {
            return;
        };
        if row.state != FolderState::Stopping {
            if let Some(path) = &row.path {
                let meta = path.join(paths::META_DIR);
                let _ = std::fs::remove_file(meta.join("id"));
                let _ = std::fs::remove_dir_all(meta.join("incoming"));
            }
            if row.state != FolderState::Requested {
                self.add_notice(format!(
                    "{} stopped sharing {}",
                    self.peer_name(peer),
                    row.name
                ));
            }
            session.send(&Msg::ShareStop { folder: id.clone() });
        }
        self.remove_row(&id);
    }
}

/// The folder's name for display.
fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

/// The parts of a path, compared the way Windows compares names.
fn components(path: &Path) -> Vec<String> {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

/// Create the hidden `.lanshare` folder with the folder's ID file.
fn write_id(path: &Path, id: &str) -> std::io::Result<()> {
    let meta = path.join(paths::META_DIR);
    std::fs::create_dir_all(meta.join("incoming"))?;
    fsx::hide(&meta);
    std::fs::write(meta.join("id"), id)
}
