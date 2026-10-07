//! The hub every thread and the UI share.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::atomic::AtomicU16;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{Delivery, Message, Peer, Transfer, lock};
use crate::config::Config;
use crate::history::History;
use crate::secure::{Identity, Pairing, PairingState, Trust};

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
    /// A conversation (device id) the UI should open, e.g. after a
    /// notification was clicked.
    pub open_conversation: Mutex<Option<String>>,
    /// This PC's key pair.
    pub identity: Identity,
    /// The keys of the devices this PC has talked to.
    pub trust: Trust,
    /// The latest code check with each device, by device id.
    pub pairings: Mutex<HashMap<String, Arc<Pairing>>>,
    /// Shared folders ("co-work"); set once the engine has started.
    pub cowork: OnceLock<Arc<crate::cowork::Engine>>,
    notifier: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Shared {
    /// State with a fresh key that is kept in memory only (tests, previews).
    pub fn new(config: Config) -> Arc<Self> {
        Self::with_keys(config, Identity::generate(), Trust::in_memory())
    }

    /// State with this PC's stored key and the devices it remembers.
    pub fn open(config: Config) -> Arc<Self> {
        Self::with_keys(config, Identity::load_or_create(), Trust::load())
    }

    fn with_keys(config: Config, identity: Identity, trust: Trust) -> Arc<Self> {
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
            open_conversation: Mutex::new(None),
            identity,
            trust,
            pairings: Mutex::new(HashMap::new()),
            cowork: OnceLock::new(),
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
        log::warn!("{topic}: {message}");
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

    /// Track a code check (replacing an earlier one with the same device).
    pub fn add_pairing(&self, pairing: Arc<Pairing>) {
        lock(&self.pairings).insert(pairing.peer_uuid.clone(), pairing);
        self.notify();
    }

    /// The person here compared the codes. If they match, the device's key
    /// from this check is trusted from now on.
    pub fn answer_pairing(&self, pairing: &Pairing, codes_match: bool) {
        if !matches!(pairing.state(), PairingState::Code(_)) {
            return;
        }
        match (codes_match, pairing.key()) {
            (true, Some(key)) => {
                self.trust.confirm(&pairing.peer_uuid, &key);
                pairing.set_state(PairingState::Confirmed);
            }
            _ => {
                log::warn!("codes with {} didn't match", pairing.peer_name);
                pairing.set_state(PairingState::Rejected);
            }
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
                        protocol: None,
                        version: None,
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

    /// Record which protocol and LANShare version a device has.
    pub fn set_peer_version(&self, uuid: &str, protocol: u32, version: &str) {
        let mut peers = lock(&self.peers);
        let Some(p) = peers.get_mut(uuid) else {
            return;
        };
        if p.protocol == Some(protocol) && p.version.as_deref() == Some(version) {
            return;
        }
        p.protocol = Some(protocol);
        p.version = Some(version.to_string());
        drop(peers);
        self.notify();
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
