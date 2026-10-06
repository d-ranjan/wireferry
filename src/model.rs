//! State shared between the network threads and the UI.

use std::collections::{BTreeMap, HashMap};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};

use crate::config::Config;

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
    pub last_seen: Instant,
}

impl Peer {
    /// Online if it announced itself within `timeout`.
    pub fn is_online(&self, timeout: Duration) -> bool {
        self.last_seen.elapsed() < timeout
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Outgoing,
    Incoming,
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
    pub seen: AtomicBool,
    cancelled: AtomicBool,
    inner: Mutex<Inner>,
    /// The user's answer to an incoming request (`Some(true)` = accept).
    decision: Mutex<Option<bool>>,
    decided: Condvar,
}

struct Inner {
    status: Status,
    title: String,
    files: usize,
    streams: u32,
    started: Option<Instant>,
    finished: Option<Instant>,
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
                location: None,
                sockets: Vec::new(),
            }),
            decision: Mutex::new(None),
            decided: Condvar::new(),
        })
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
            _ => Duration::ZERO,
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
    }

    pub fn set_title(&self, title: String, files: usize) {
        let mut inner = lock(&self.inner);
        inner.title = title;
        inner.files = files;
    }

    pub fn set_streams(&self, streams: u32) {
        lock(&self.inner).streams = streams;
    }

    pub fn set_location(&self, location: PathBuf) {
        lock(&self.inner).location = Some(location);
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

/// Everything the threads and the UI share.
pub struct Shared {
    pub config: Mutex<Config>,
    pub peers: Mutex<HashMap<String, Peer>>,
    pub transfers: Mutex<Vec<Arc<Transfer>>>,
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
                p.last_seen = now;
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
                        last_seen: now,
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
        if !lock(&self.peers).contains_key(uuid) {
            self.upsert_peer(uuid, name, os, vec![addr]);
        }
    }
}
