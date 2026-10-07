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
