//! State shared between the network threads and the UI.

use std::collections::{BTreeMap, HashMap};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};

use crate::config::Config;
use crate::history::History;

/// Lock a mutex, ignoring poisoning (a panicked worker must not take the UI down).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Debug)]
pub struct Peer {
    pub uuid: String,
    pub name: String,
    pub os: String,
    /// Where to reach it, most promising first (a PC can have several IPs).
    pub addrs: Vec<SocketAddr>,
    /// When it last announced itself; `None` for devices only known from history.
    pub last_seen: Option<Instant>,
}

impl Peer {
    /// Online if it announced itself within `timeout`.
    pub fn is_online(&self, timeout: Duration) -> bool {
        self.last_seen.is_some_and(|t| t.elapsed() < timeout)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Outgoing,
    Incoming,
}

/// Tracks unsaved changes: `version` moves on every change worth saving,
/// `saved` is the version the history writer last stored.
#[derive(Default)]
pub(crate) struct Versions {
    version: AtomicU64,
    saved: AtomicU64,
}

impl Versions {
    /// Freshly created items start dirty; restored ones start clean.
    fn new(dirty: bool) -> Self {
        Self {
            version: AtomicU64::new(dirty as u64),
            saved: AtomicU64::new(0),
        }
    }

    fn bump(&self) {
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// The version to store if it changed since the last save.
    pub(crate) fn unsaved(&self) -> Option<u64> {
        let v = self.version.load(Ordering::Relaxed);
        (v != self.saved.load(Ordering::Relaxed)).then_some(v)
    }

    pub(crate) fn mark_saved(&self, version: u64) {
        self.saved.store(version, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Scanning the files to send.
    Preparing,
    Connecting,
    /// Incoming transfer waiting for the user to accept or decline it.
    Pending,
    Running,
    Done,
    Failed(String),
    Cancelled,
    /// Incoming transfer the user declined.
    Declined,
}

impl Status {
    pub fn is_finished(&self) -> bool {
        matches!(
            self,
            Status::Done | Status::Failed(_) | Status::Cancelled | Status::Declined
        )
    }
}

/// Shown for transfers that were still running when LANShare closed.
pub const INTERRUPTED: &str = "Interrupted when LANShare closed";
/// Shown for messages that were still being sent when LANShare closed.
pub const NOT_DELIVERED: &str = "Not delivered";

/// One transfer, rendered as one chat bubble.
pub struct Transfer {
    pub id: String,
    pub peer_uuid: String,
    pub direction: Direction,
    /// Paths that were sent (outgoing only), kept for "retry".
    pub sources: Vec<PathBuf>,
    pub created: DateTime<Local>,
    pub done: AtomicU64,
    pub total: AtomicU64,
    /// Whether the user has seen this transfer (drives unread badges).
    seen: AtomicBool,
    cancelled: AtomicBool,
    inner: Mutex<Inner>,
    /// The user's answer to an incoming request (`Some(true)` = accept).
    decision: Mutex<Option<bool>>,
    decided: Condvar,
    pub(crate) versions: Versions,
}

struct Inner {
    status: Status,
    title: String,
    files: usize,
    streams: u32,
    started: Option<Instant>,
    finished: Option<Instant>,
    /// Duration of a transfer restored from history (its Instants are gone).
    elapsed_saved: Option<Duration>,
    location: Option<PathBuf>,
    sockets: Vec<TcpStream>,
}

/// A consistent copy of a transfer's mutable fields.
pub struct Snapshot {
    pub status: Status,
    pub title: String,
    pub files: usize,
    pub streams: u32,
    pub done: u64,
    pub total: u64,
    /// Time spent actually transferring.
    pub elapsed: Duration,
    pub location: Option<PathBuf>,
}

/// A transfer as stored in the history database.
#[derive(Clone, Debug, PartialEq)]
pub struct TransferRecord {
    pub id: String,
    pub peer: String,
    pub direction: Direction,
    pub title: String,
    pub files: usize,
    pub total: u64,
    pub done: u64,
    /// `done`, `failed`, `cancelled` or `declined`.
    pub status: String,
    pub error: Option<String>,
    pub created: DateTime<Local>,
    pub elapsed_ms: u64,
    pub location: Option<PathBuf>,
    pub sources: Vec<PathBuf>,
    pub seen: bool,
}

impl Transfer {
    pub fn new(
        id: String,
        peer_uuid: String,
        direction: Direction,
        title: String,
        sources: Vec<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            peer_uuid,
            direction,
            sources,
            created: Local::now(),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            seen: AtomicBool::new(direction == Direction::Outgoing),
            cancelled: AtomicBool::new(false),
            inner: Mutex::new(Inner {
                status: if direction == Direction::Outgoing {
                    Status::Preparing
                } else {
                    Status::Connecting
                },
                title,
                files: 0,
                streams: 1,
                started: None,
                finished: None,
                elapsed_saved: None,
                location: None,
                sockets: Vec::new(),
            }),
            decision: Mutex::new(None),
            decided: Condvar::new(),
            versions: Versions::new(true),
        })
    }

    /// The transfer as it should be stored. One still running is stored as
    /// interrupted: that is what it will be if LANShare closes before it ends.
    pub fn record(&self) -> TransferRecord {
        let s = self.snapshot();
        let (status, error) = match s.status {
            Status::Done => ("done", None),
            Status::Failed(e) => ("failed", Some(e)),
            Status::Cancelled => ("cancelled", None),
            Status::Declined => ("declined", None),
            _ => ("failed", Some(INTERRUPTED.to_string())),
        };
        TransferRecord {
            id: self.id.clone(),
            peer: self.peer_uuid.clone(),
            direction: self.direction,
            title: s.title,
            files: s.files,
            total: s.total,
            done: s.done,
            status: status.into(),
            error,
            created: self.created,
            elapsed_ms: s.elapsed.as_millis() as u64,
            location: s.location,
            sources: self.sources.clone(),
            seen: self.is_seen(),
        }
    }

    /// Rebuild a finished transfer from the history database.
    pub fn from_record(r: TransferRecord) -> Arc<Self> {
        let status = match r.status.as_str() {
            "done" => Status::Done,
            "cancelled" => Status::Cancelled,
            "declined" => Status::Declined,
            _ => Status::Failed(r.error.unwrap_or_else(|| INTERRUPTED.into())),
        };
        Arc::new(Self {
            id: r.id,
            peer_uuid: r.peer,
            direction: r.direction,
            sources: r.sources,
            created: r.created,
            done: AtomicU64::new(r.done),
            total: AtomicU64::new(r.total),
            seen: AtomicBool::new(r.seen),
            cancelled: AtomicBool::new(false),
            inner: Mutex::new(Inner {
                status,
                title: r.title,
                files: r.files,
                streams: 1,
                started: None,
                finished: None,
                elapsed_saved: Some(Duration::from_millis(r.elapsed_ms)),
                location: r.location,
                sockets: Vec::new(),
            }),
            decision: Mutex::new(Some(false)),
            decided: Condvar::new(),
            versions: Versions::new(false),
        })
    }

    pub fn is_seen(&self) -> bool {
        self.seen.load(Ordering::Relaxed)
    }

    pub fn mark_seen(&self) {
        if !self.seen.swap(true, Ordering::Relaxed) {
            self.versions.bump();
        }
    }

    /// Accept or decline an incoming transfer (the first answer counts).
    pub fn decide(&self, accept: bool) {
        lock(&self.decision).get_or_insert(accept);
        self.decided.notify_all();
    }

    /// Wait for [`Self::decide`]; `None` if nobody answered within `timeout`.
    pub fn wait_decision(&self, timeout: Duration) -> Option<bool> {
        let guard = lock(&self.decision);
        let (guard, _) = self
            .decided
            .wait_timeout_while(guard, timeout, |d| d.is_none())
            .unwrap_or_else(|e| e.into_inner());
        *guard
    }

    pub fn snapshot(&self) -> Snapshot {
        let inner = lock(&self.inner);
        let elapsed = match (inner.started, inner.finished) {
            (Some(s), Some(f)) => f.duration_since(s),
            (Some(s), None) => s.elapsed(),
            _ => inner.elapsed_saved.unwrap_or_default(),
        };
        Snapshot {
            status: inner.status.clone(),
            title: inner.title.clone(),
            files: inner.files,
            streams: inner.streams,
            done: self.done.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            elapsed,
            location: inner.location.clone(),
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.inner).status.clone()
    }

    /// Update the status. Finished states are final.
    pub fn set_status(&self, status: Status) {
        let mut inner = lock(&self.inner);
        if inner.status.is_finished() {
            return;
        }
        if status == Status::Running && inner.started.is_none() {
            inner.started = Some(Instant::now());
        }
        if status.is_finished() {
            inner.finished = Some(Instant::now());
            inner.sockets.clear();
        }
        inner.status = status;
        self.versions.bump();
    }

    pub fn set_title(&self, title: String, files: usize) {
        let mut inner = lock(&self.inner);
        inner.title = title;
        inner.files = files;
        self.versions.bump();
    }

    pub fn set_streams(&self, streams: u32) {
        lock(&self.inner).streams = streams;
    }

    pub fn set_location(&self, location: PathBuf) {
        lock(&self.inner).location = Some(location);
        self.versions.bump();
    }

    pub fn add_done(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Cancel at the user's request: unblocks every socket immediately.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        // A request still waiting for an answer is declined.
        self.decide(false);
        self.shutdown_sockets();
    }

    /// Register a stream so it can be torn down on cancel or failure.
    pub fn add_socket(&self, stream: &TcpStream) {
        if let Ok(clone) = stream.try_clone() {
            if self.is_cancelled() {
                let _ = clone.shutdown(Shutdown::Both);
            }
            lock(&self.inner).sockets.push(clone);
        }
    }

    /// Abort all streams of this transfer (blocked reads/writes return errors).
    pub fn shutdown_sockets(&self) {
        for s in &lock(&self.inner).sockets {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    Sending,
    /// Outgoing: acknowledged by the other device. Incoming: received.
    Delivered,
    Failed(String),
}

/// One text message, rendered as one chat bubble.
pub struct Message {
    pub id: String,
    pub peer_uuid: String,
    pub direction: Direction,
    pub text: String,
    pub created: DateTime<Local>,
    /// Whether the user has seen this message (drives unread badges).
    seen: AtomicBool,
    delivery: Mutex<Delivery>,
    pub(crate) versions: Versions,
}

/// A message as stored in the history database.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageRecord {
    pub id: String,
    pub peer: String,
    pub direction: Direction,
    pub text: String,
    pub created: DateTime<Local>,
    /// `delivered` or `failed`.
    pub status: String,
    pub error: Option<String>,
    pub seen: bool,
}

impl Message {
    pub fn new(id: String, peer_uuid: String, direction: Direction, text: String) -> Arc<Self> {
        let incoming = direction == Direction::Incoming;
        Arc::new(Self {
            id,
            peer_uuid,
            direction,
            text,
            created: Local::now(),
            seen: AtomicBool::new(!incoming),
            delivery: Mutex::new(if incoming {
                Delivery::Delivered
            } else {
                Delivery::Sending
            }),
            versions: Versions::new(true),
        })
    }

    pub fn delivery(&self) -> Delivery {
        lock(&self.delivery).clone()
    }

    pub fn set_delivery(&self, delivery: Delivery) {
        *lock(&self.delivery) = delivery;
        self.versions.bump();
    }

    pub fn is_seen(&self) -> bool {
        self.seen.load(Ordering::Relaxed)
    }

    pub fn mark_seen(&self) {
        if !self.seen.swap(true, Ordering::Relaxed) {
            self.versions.bump();
        }
    }

    /// The message as it should be stored. One still being sent is stored as
    /// not delivered: that is what it will be if LANShare closes first.
    pub fn record(&self) -> MessageRecord {
        let (status, error) = match self.delivery() {
            Delivery::Delivered => ("delivered", None),
            Delivery::Failed(e) => ("failed", Some(e)),
            Delivery::Sending => ("failed", Some(NOT_DELIVERED.to_string())),
        };
        MessageRecord {
            id: self.id.clone(),
            peer: self.peer_uuid.clone(),
            direction: self.direction,
            text: self.text.clone(),
            created: self.created,
            status: status.into(),
            error,
            seen: self.is_seen(),
        }
    }

    pub fn from_record(r: MessageRecord) -> Arc<Self> {
        let delivery = match r.status.as_str() {
            "delivered" => Delivery::Delivered,
            _ => Delivery::Failed(r.error.unwrap_or_else(|| NOT_DELIVERED.into())),
        };
        Arc::new(Self {
            id: r.id,
            peer_uuid: r.peer,
            direction: r.direction,
            text: r.text,
            created: r.created,
            seen: AtomicBool::new(r.seen),
            delivery: Mutex::new(delivery),
            versions: Versions::new(false),
        })
    }
}

/// Everything the threads and the UI share.
pub struct Shared {
    pub config: Mutex<Config>,
    pub peers: Mutex<HashMap<String, Peer>>,
    /// Transfers of this session plus those loaded from history.
    pub transfers: Mutex<Vec<Arc<Transfer>>>,
    /// Messages of this session plus those loaded from history.
    pub messages: Mutex<Vec<Arc<Message>>>,
    /// Unread items in the history database that are not loaded yet, per device.
    pub unread_stored: Mutex<HashMap<String, usize>>,
    /// The history database, if it is enabled and could be opened.
    pub history: OnceLock<Arc<History>>,
    /// Port the transfer listener is bound to (0 = not listening).
    pub listen_port: AtomicU16,
    /// Port discovery is bound to (0 = not running).
    pub discovery_port: AtomicU16,
    /// Problems worth showing to the user, by topic (e.g. a port that could not be bound).
    pub warnings: Mutex<BTreeMap<&'static str, String>>,
    notifier: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Shared {
    pub fn new(config: Config) -> Arc<Self> {
        Arc::new(Self {
            config: Mutex::new(config),
            peers: Mutex::new(HashMap::new()),
            transfers: Mutex::new(Vec::new()),
            messages: Mutex::new(Vec::new()),
            unread_stored: Mutex::new(HashMap::new()),
            history: OnceLock::new(),
            listen_port: AtomicU16::new(0),
            discovery_port: AtomicU16::new(0),
            warnings: Mutex::new(BTreeMap::new()),
            notifier: Mutex::new(None),
        })
    }

    /// Install a callback that wakes the UI.
    pub fn set_notifier(&self, f: impl Fn() + Send + Sync + 'static) {
        *lock(&self.notifier) = Some(Box::new(f));
    }

    pub fn notify(&self) {
        if let Some(f) = lock(&self.notifier).as_ref() {
            f();
        }
    }

    pub fn config(&self) -> Config {
        lock(&self.config).clone()
    }

    /// How long a device may stay silent before it is shown as offline.
    pub fn offline_after(&self) -> Duration {
        Duration::from_secs(lock(&self.config).offline_after.max(1))
    }

    pub fn warn(&self, topic: &'static str, message: String) {
        lock(&self.warnings).insert(topic, message);
        self.notify();
    }

    pub fn clear_warning(&self, topic: &'static str) {
        if lock(&self.warnings).remove(topic).is_some() {
            self.notify();
        }
    }

    pub fn add_transfer(&self, transfer: Arc<Transfer>) {
        lock(&self.transfers).push(transfer);
        self.notify();
    }

    pub fn add_message(&self, message: Arc<Message>) {
        lock(&self.messages).push(message);
        self.notify();
    }

    /// Mark a conversation as read, including items only in the database.
    pub fn mark_conversation_seen(&self, uuid: &str) {
        for t in lock(&self.transfers).iter().filter(|t| t.peer_uuid == uuid) {
            t.mark_seen();
        }
        for m in lock(&self.messages).iter().filter(|m| m.peer_uuid == uuid) {
            m.mark_seen();
        }
        if lock(&self.unread_stored)
            .remove(uuid)
            .is_some_and(|n| n > 0)
            && let Some(h) = self.history.get()
        {
            h.mark_seen(uuid);
        }
    }

    /// Forget the conversation with a device, in memory and in the database.
    /// Transfers still running and messages still being sent are kept;
    /// received files stay on disk.
    pub fn clear_conversation(&self, uuid: &str) {
        lock(&self.transfers).retain(|t| t.peer_uuid != uuid || !t.status().is_finished());
        lock(&self.messages).retain(|m| m.peer_uuid != uuid || m.delivery() == Delivery::Sending);
        lock(&self.unread_stored).remove(uuid);
        if let Some(h) = self.history.get() {
            h.clear(uuid);
        }
        self.notify();
    }

    /// Record that a peer is alive. Notifies the UI when something visible changed.
    pub fn upsert_peer(&self, uuid: &str, name: &str, os: &str, addrs: Vec<SocketAddr>) -> bool {
        let mut peers = lock(&self.peers);
        let now = Instant::now();
        let timeout = self.offline_after();
        let (is_new, changed) = match peers.get_mut(uuid) {
            Some(p) => {
                let came_back = !p.is_online(timeout);
                let changed = came_back || p.name != name || p.addrs != addrs || p.os != os;
                p.name = name.to_string();
                p.os = os.to_string();
                p.addrs = addrs;
                p.last_seen = Some(now);
                (came_back, changed)
            }
            None => {
                peers.insert(
                    uuid.to_string(),
                    Peer {
                        uuid: uuid.to_string(),
                        name: name.to_string(),
                        os: os.to_string(),
                        addrs,
                        last_seen: Some(now),
                    },
                );
                (true, true)
            }
        };
        drop(peers);
        if changed {
            self.notify();
        }
        is_new
    }

    /// Record a peer that connected to us, unless discovery already knows it
    /// (its ranked address list is better than this single address).
    pub fn remember_peer(&self, uuid: &str, name: &str, os: &str, addr: SocketAddr) {
        let online = lock(&self.peers)
            .get(uuid)
            .is_some_and(|p| p.last_seen.is_some());
        if !online {
            self.upsert_peer(uuid, name, os, vec![addr]);
        }
    }
}
