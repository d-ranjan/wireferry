//! One text message and how it is stored in history.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Local};

use super::{Direction, Versions, lock};

/// Shown for messages that were still being sent when LANShare closed.
pub const NOT_DELIVERED: &str = "Not delivered";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    Sending,
    /// Outgoing: acknowledged by the other device. Incoming: received.
    Delivered,
    Failed(String),
    /// Outgoing, sent to everyone: the device is offline (or can't receive
    /// yet), so it is sent when the device is back. Kept in history.
    Waiting,
}

/// One text message, rendered as one chat bubble.
pub struct Message {
    pub id: String,
    pub peer_uuid: String,
    pub direction: Direction,
    text: Mutex<String>,
    pub created: DateTime<Local>,
    edited: AtomicBool,
    deleted: AtomicBool,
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
    pub edited: bool,
    /// `delivered`, `failed`, `waiting` or `deleted`.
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
            text: Mutex::new(text),
            created: Local::now(),
            edited: AtomicBool::new(false),
            deleted: AtomicBool::new(false),
            seen: AtomicBool::new(!incoming),
            delivery: Mutex::new(if incoming {
                Delivery::Delivered
            } else {
                Delivery::Sending
            }),
            versions: Versions::new(true),
        })
    }

    /// The text now (empty once the message was deleted).
    pub fn text(&self) -> String {
        lock(&self.text).clone()
    }

    /// Replace the text; the message then shows as edited.
    pub fn set_text(&self, text: String) {
        *lock(&self.text) = text;
        self.edited.store(true, Ordering::Relaxed);
        self.versions.bump();
    }

    pub fn is_edited(&self) -> bool {
        self.edited.load(Ordering::Relaxed)
    }

    /// Remove the message's text for good (here and in history).
    pub fn mark_deleted(&self) {
        lock(&self.text).clear();
        self.deleted.store(true, Ordering::Relaxed);
        self.versions.bump();
    }

    pub fn is_deleted(&self) -> bool {
        self.deleted.load(Ordering::Relaxed)
    }

    pub fn delivery(&self) -> Delivery {
        lock(&self.delivery).clone()
    }

    pub fn set_delivery(&self, delivery: Delivery) {
        if let Delivery::Failed(e) = &delivery {
            log::warn!(
                "message {} to {} not delivered: {e}",
                &self.id[..self.id.len().min(8)],
                &self.peer_uuid[..self.peer_uuid.len().min(8)]
            );
        }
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
        let (status, error) = if self.is_deleted() {
            ("deleted", None)
        } else {
            match self.delivery() {
                Delivery::Delivered => ("delivered", None),
                Delivery::Failed(e) => ("failed", Some(e)),
                Delivery::Waiting => ("waiting", None),
                Delivery::Sending => ("failed", Some(NOT_DELIVERED.to_string())),
            }
        };
        MessageRecord {
            id: self.id.clone(),
            peer: self.peer_uuid.clone(),
            direction: self.direction,
            text: self.text(),
            created: self.created,
            edited: self.is_edited(),
            status: status.into(),
            error,
            seen: self.is_seen(),
        }
    }

    pub fn from_record(r: MessageRecord) -> Arc<Self> {
        let delivery = match r.status.as_str() {
            "delivered" | "deleted" => Delivery::Delivered,
            "waiting" => Delivery::Waiting,
            _ => Delivery::Failed(r.error.unwrap_or_else(|| NOT_DELIVERED.into())),
        };
        Arc::new(Self {
            id: r.id,
            peer_uuid: r.peer,
            direction: r.direction,
            text: Mutex::new(r.text),
            created: r.created,
            edited: AtomicBool::new(r.edited),
            deleted: AtomicBool::new(r.status == "deleted"),
            seen: AtomicBool::new(r.seen),
            delivery: Mutex::new(delivery),
            versions: Versions::new(false),
        })
    }
}
