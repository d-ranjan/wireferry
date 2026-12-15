use std::net::{Shutdown, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};

use super::{Direction, Versions, lock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Scanning the files to send.
    Preparing,
    Connecting,
    /// Waiting for Accept or Decline.
    Pending,
    Running,
    Done,
    Failed(String),
    Cancelled,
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

/// Shown for transfers that were still running when WireFerry closed.
pub fn interrupted() -> String {
    format!("Interrupted when {} closed", crate::NAME)
}

pub struct Transfer {
    pub id: String,
    pub peer_uuid: String,
    pub direction: Direction,
    /// Outgoing only, for Retry.
    pub sources: Vec<PathBuf>,
    pub created: DateTime<Local>,
    pub done: AtomicU64,
    pub total: AtomicU64,
    seen: AtomicBool,
    cancelled: AtomicBool,
    deleted: AtomicBool,
    inner: Mutex<Inner>,
    /// `Some(true)`: accepted.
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
    /// Bytes already there when it started (resumed).
    done_before: u64,
    location: Option<PathBuf>,
    /// Incoming: what it put in the download folder (what deleting removes).
    placed: Vec<PathBuf>,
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
    /// Bytes already there when it started (resumed); they took no time.
    pub done_before: u64,
    pub location: Option<PathBuf>,
}

impl Snapshot {
    /// Bytes per second; `None` when the time isn't known (nothing was sent,
    /// or stored before times were kept).
    pub fn speed(&self) -> Option<f64> {
        let moved = self.done.saturating_sub(self.done_before);
        let secs = self.elapsed.as_secs_f64();
        (moved > 0 && secs > 0.0).then(|| moved as f64 / secs)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransferRecord {
    pub id: String,
    pub peer: String,
    pub direction: Direction,
    pub title: String,
    pub files: usize,
    pub total: u64,
    pub done: u64,
    /// `done`, `failed`, `cancelled`, `declined` or `deleted`.
    pub status: String,
    pub error: Option<String>,
    pub created: DateTime<Local>,
    pub elapsed_ms: u64,
    pub done_before: u64,
    pub location: Option<PathBuf>,
    /// Outgoing: the paths that were sent. Incoming: what the transfer put
    /// in the download folder.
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
            deleted: AtomicBool::new(false),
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
                done_before: 0,
                location: None,
                placed: Vec::new(),
                sockets: Vec::new(),
            }),
            decision: Mutex::new(None),
            decided: Condvar::new(),
            versions: Versions::new(true),
        })
    }

    /// One still running is stored as interrupted: that is what it will be if
    /// WireFerry closes first.
    pub fn record(&self) -> TransferRecord {
        let s = self.snapshot();
        let (status, error) = match s.status {
            _ if self.is_deleted() => ("deleted", None),
            Status::Done => ("done", None),
            Status::Failed(e) => ("failed", Some(e)),
            Status::Cancelled => ("cancelled", None),
            Status::Declined => ("declined", None),
            _ => ("failed", Some(interrupted())),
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
            done_before: s.done_before,
            location: s.location,
            sources: match self.direction {
                _ if self.is_deleted() => Vec::new(),
                Direction::Outgoing => self.sources.clone(),
                Direction::Incoming => self.placed(),
            },
            seen: self.is_seen(),
        }
    }

    pub fn from_record(r: TransferRecord) -> Arc<Self> {
        let status = match r.status.as_str() {
            "done" | "deleted" => Status::Done,
            "cancelled" => Status::Cancelled,
            "declined" => Status::Declined,
            _ => Status::Failed(r.error.unwrap_or_else(interrupted)),
        };
        let (sources, placed) = match r.direction {
            Direction::Outgoing => (r.sources, Vec::new()),
            Direction::Incoming => (Vec::new(), r.sources),
        };
        Arc::new(Self {
            id: r.id,
            peer_uuid: r.peer,
            direction: r.direction,
            sources,
            created: r.created,
            done: AtomicU64::new(r.done),
            total: AtomicU64::new(r.total),
            seen: AtomicBool::new(r.seen),
            cancelled: AtomicBool::new(false),
            deleted: AtomicBool::new(r.status == "deleted"),
            inner: Mutex::new(Inner {
                status,
                title: r.title,
                files: r.files,
                streams: 1,
                started: None,
                finished: None,
                elapsed_saved: Some(Duration::from_millis(r.elapsed_ms)),
                done_before: r.done_before,
                location: r.location,
                placed,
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

    /// Clears its name, in history too. A received file stays on disk.
    pub fn mark_deleted(&self) {
        {
            let mut inner = lock(&self.inner);
            inner.title.clear();
            inner.location = None;
            inner.placed.clear();
        }
        self.deleted.store(true, Ordering::Relaxed);
        self.versions.bump();
    }

    pub fn is_deleted(&self) -> bool {
        self.deleted.load(Ordering::Relaxed)
    }

    pub fn mark_seen(&self) {
        if !self.seen.swap(true, Ordering::Relaxed) {
            self.versions.bump();
        }
    }

    /// The first answer counts.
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
            done_before: inner.done_before,
            location: inner.location.clone(),
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.inner).status.clone()
    }

    /// Finished states are final.
    pub fn set_status(&self, status: Status) {
        let mut inner = lock(&self.inner);
        if inner.status.is_finished() {
            return;
        }
        if status == Status::Running && inner.started.is_none() {
            inner.started = Some(Instant::now());
            inner.done_before = self.done.load(Ordering::Relaxed);
        }
        if status.is_finished() {
            inner.finished = Some(Instant::now());
            inner.sockets.clear();
        }
        self.log_change(&inner, &status);
        inner.status = status;
        self.versions.bump();
    }

    fn log_change(&self, inner: &Inner, status: &Status) {
        let way = match self.direction {
            Direction::Outgoing => "to",
            Direction::Incoming => "from",
        };
        let size = self.total.load(Ordering::Relaxed);
        let what = format!(
            "transfer {} {way} {}: \"{}\" ({} files, {} bytes)",
            &self.id[..self.id.len().min(8)],
            &self.peer_uuid[..self.peer_uuid.len().min(8)],
            inner.title,
            inner.files,
            size
        );
        match status {
            Status::Running if inner.status != Status::Running => {
                log::info!("{what} started, {} streams", inner.streams)
            }
            Status::Done => {
                let secs = inner
                    .started
                    .map_or(0.0, |s| s.elapsed().as_secs_f64())
                    .max(0.001);
                let moved = size.saturating_sub(inner.done_before);
                log::info!(
                    "{what} done in {secs:.1} s ({:.1} MB/s)",
                    moved as f64 / secs / 1_000_000.0
                )
            }
            Status::Failed(e) => log::warn!("{what} failed: {e}"),
            Status::Cancelled => log::info!("{what} cancelled"),
            Status::Declined => log::info!("{what} declined"),
            _ => {}
        }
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

    pub fn set_placed(&self, placed: Vec<PathBuf>) {
        lock(&self.inner).placed = placed;
        self.versions.bump();
    }

    pub fn placed(&self) -> Vec<PathBuf> {
        lock(&self.inner).placed.clone()
    }

    pub fn add_done(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        // A request still waiting for an answer is declined.
        self.decide(false);
        self.shutdown_sockets();
    }

    pub fn add_socket(&self, stream: &TcpStream) {
        if let Ok(clone) = stream.try_clone() {
            if self.is_cancelled() {
                let _ = clone.shutdown(Shutdown::Both);
            }
            lock(&self.inner).sockets.push(clone);
        }
    }

    /// Blocked reads and writes return errors.
    pub fn shutdown_sockets(&self) {
        for s in &lock(&self.inner).sockets {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}
