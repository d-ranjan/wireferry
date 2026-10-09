//! State shared between the network threads and the UI: devices, transfers
//! and messages, and the [`Shared`] hub that holds them.

mod message;
mod peer;
mod shared;
mod transfer;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

pub use message::{Delivery, Message, MessageRecord, NOT_DELIVERED};
pub use peer::{Compat, Peer};
pub use shared::{FINDABLE_FOR, PendingContact, Shared};
pub use transfer::{INTERRUPTED, Snapshot, Status, Transfer, TransferRecord};

/// Lock a mutex, ignoring poisoning (a panicked worker must not take the UI down).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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
