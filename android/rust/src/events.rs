//! Turns the engine's change notifications into calls to the Kotlin
//! listener. They run on a thread of their own, so the engine's threads never
//! wait for Kotlin, and a burst of changes becomes one call.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use antarshare::model::{Direction, Shared, Status, lock};
use antarshare::secure::PairingState;
use chrono::{DateTime, Local};

use crate::Listener;
use crate::views::{Arrival, path_string};

/// At most about ten rounds a second.
const COALESCE: Duration = Duration::from_millis(100);

pub fn watch(shared: Arc<Shared>, listener: Arc<dyn Listener>) {
    let signal = Arc::new((Mutex::new(false), Condvar::new()));
    let notify = signal.clone();
    shared.set_notifier(move || {
        let (dirty, wake) = &*notify;
        *lock(dirty) = true;
        wake.notify_one();
    });
    let spawned = thread::Builder::new()
        .name("bridge-events".into())
        .spawn(move || {
            let mut seen = Seen::new();
            loop {
                {
                    let (dirty, wake) = &*signal;
                    let mut d = lock(dirty);
                    while !*d {
                        d = wake.wait(d).unwrap_or_else(|e| e.into_inner());
                    }
                    *d = false;
                }
                listener.changed();
                for arrival in seen.arrivals(&shared) {
                    listener.arrived(arrival);
                }
                let placed = seen.placed(&shared);
                if !placed.is_empty() {
                    listener.placed(placed);
                }
                thread::sleep(COALESCE);
            }
        });
    if let Err(e) = spawned {
        log::error!("couldn't start the bridge's event thread: {e}");
    }
}

/// What has been reported, so each thing is reported once. Only what
/// happens in this run counts, not what history loads.
pub struct Seen {
    started: DateTime<Local>,
    reported: HashSet<String>,
}

impl Seen {
    pub fn new() -> Self {
        Self {
            started: Local::now(),
            reported: HashSet::new(),
        }
    }

    pub fn arrivals(&mut self, shared: &Shared) -> Vec<Arrival> {
        let names: HashMap<String, String> = lock(&shared.peers)
            .values()
            .map(|p| (p.uuid.clone(), p.name.clone()))
            .collect();
        let name = |uuid: &str| names.get(uuid).cloned().unwrap_or_default();
        let mut out = Vec::new();
        for m in lock(&shared.messages).iter() {
            if m.direction == Direction::Incoming
                && !m.is_seen()
                && !m.is_deleted()
                && m.created >= self.started
                && self.reported.insert(format!("m:{}", m.id))
            {
                out.push(Arrival::Message {
                    uuid: m.peer_uuid.clone(),
                    name: name(&m.peer_uuid),
                    id: m.id.clone(),
                    text: m.text(),
                });
            }
        }
        for t in lock(&shared.transfers).iter() {
            if t.direction != Direction::Incoming || t.created < self.started {
                continue;
            }
            let status = t.status();
            if matches!(status, Status::Preparing | Status::Connecting)
                || !self.reported.insert(format!("t:{}", t.id))
            {
                continue;
            }
            out.push(Arrival::Transfer {
                uuid: t.peer_uuid.clone(),
                name: name(&t.peer_uuid),
                id: t.id.clone(),
                title: t.snapshot().title,
                waiting: status == Status::Pending,
            });
        }
        for (uuid, r) in lock(&shared.contact_requests).iter() {
            if r.incoming && self.reported.insert(format!("c:{}", r.id)) {
                out.push(Arrival::ContactRequest {
                    uuid: uuid.clone(),
                    name: r.name.clone(),
                });
            }
        }
        for p in lock(&shared.pairings).values() {
            let state = p.state();
            if p.incoming && state.is_open() && self.reported.insert(format!("p:{}", p.id)) {
                out.push(Arrival::Pairing {
                    uuid: p.peer_uuid.clone(),
                    name: p.peer_name.clone(),
                });
            }
            if state == PairingState::Confirmed
                && self.reported.insert(format!("p:{}:confirmed", p.id))
            {
                out.push(Arrival::Confirmed {
                    uuid: p.peer_uuid.clone(),
                    name: p.peer_name.clone(),
                });
            }
        }
        out
    }

    /// Files received in this run, once each, for the media scanner.
    pub fn placed(&mut self, shared: &Shared) -> Vec<String> {
        let mut paths = Vec::new();
        for t in lock(&shared.transfers).iter() {
            if t.direction == Direction::Incoming
                && t.created >= self.started
                && t.status() == Status::Done
                && self.reported.insert(format!("d:{}", t.id))
            {
                paths.extend(t.placed().iter().map(|p| path_string(p)));
            }
        }
        paths
    }
}
