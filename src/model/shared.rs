//! The hub every thread and the UI share.

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{Delivery, Direction, Message, Peer, Transfer, lock};
use crate::config::{Config, Visibility};
use crate::history::History;
use crate::proto::Change;
use crate::secure::{Identity, Pairing, Trust};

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
    /// The latest key confirmation with each device, by device id.
    pub pairings: Mutex<HashMap<String, Arc<Pairing>>>,
    /// Contact requests waiting for an answer, by device id. Kept in memory
    /// only: a request needs both PCs online.
    pub contact_requests: Mutex<HashMap<String, PendingContact>>,
    /// Until when a hidden PC can be found by everyone ("Let people find me").
    findable_until: Mutex<Option<Instant>>,
    /// Short messages for the person (something couldn't be done...), shown once.
    pub toasts: Mutex<Vec<String>>,
    /// Shared folders ("co-work"); set once the engine has started.
    pub cowork: OnceLock<Arc<crate::cowork::Engine>>,
    /// Sounds are only played by the app, not in tests.
    sound_enabled: AtomicBool,
    notifier: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

/// How long "Let people find me" lasts.
pub const FINDABLE_FOR: Duration = Duration::from_secs(10 * 60);

/// A contact request with a device that waits for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingContact {
    /// Tells one request from a later one (for notifications).
    pub id: String,
    /// The device's name when it asked or was asked.
    pub name: String,
    /// The other PC asked; the person here answers.
    pub incoming: bool,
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
            contact_requests: Mutex::new(HashMap::new()),
            findable_until: Mutex::new(None),
            toasts: Mutex::new(Vec::new()),
            cowork: OnceLock::new(),
            sound_enabled: AtomicBool::new(false),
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

    /// Show a warning in the sidebar. Repeating the one already shown does
    /// nothing, so a failure retried every second isn't logged every second.
    pub fn warn(&self, topic: &'static str, message: String) {
        {
            let mut warnings = lock(&self.warnings);
            if warnings.get(topic) == Some(&message) {
                return;
            }
            log::warn!("{topic}: {message}");
            warnings.insert(topic, message);
        }
        self.notify();
    }

    pub fn clear_warning(&self, topic: &'static str) {
        if lock(&self.warnings).remove(topic).is_some() {
            self.notify();
        }
    }

    /// Let the program play sounds (the app does; tests stay quiet).
    pub fn enable_sound(&self) {
        self.sound_enabled.store(true, Ordering::Relaxed);
    }

    fn chime(&self) {
        if self.sound_enabled.load(Ordering::Relaxed) && lock(&self.config).sound {
            crate::sound::chime();
        }
    }

    pub fn add_transfer(&self, transfer: Arc<Transfer>) {
        let incoming = transfer.direction == Direction::Incoming;
        lock(&self.transfers).push(transfer);
        if incoming {
            self.chime();
        }
        self.notify();
    }

    pub fn add_message(&self, message: Arc<Message>) {
        let incoming = message.direction == Direction::Incoming;
        lock(&self.messages).push(message);
        if incoming {
            self.chime();
        }
        self.notify();
    }

    /// Where files received from a device are saved: a subfolder of the
    /// download folder named after the device as it is called now. Files
    /// received under an earlier name stay in that name's folder.
    pub fn chat_folder(&self, name: &str) -> PathBuf {
        lock(&self.config)
            .download_dir
            .join(crate::util::folder_name(name))
    }

    /// The same folder, if anything was received into it.
    pub fn existing_chat_folder(&self, name: &str) -> Option<PathBuf> {
        let folder = self.chat_folder(name);
        folder.is_dir().then_some(folder)
    }

    /// Transfers that haven't finished (quitting stops them).
    pub fn running_transfers(&self) -> usize {
        lock(&self.transfers)
            .iter()
            .filter(|t| !t.status().is_finished())
            .count()
    }

    /// Whether this PC is set to be seen by its contacts only.
    pub fn only_contacts(&self) -> bool {
        lock(&self.config).visible_to == Visibility::Contacts
    }

    /// Whether only contacts can see and reach this PC right now: it is set
    /// to [`Visibility::Contacts`] and "Let people find me" isn't running.
    pub fn hidden(&self) -> bool {
        self.only_contacts() && self.findable_for().is_none()
    }

    /// How much longer everyone can find this hidden PC, if they can.
    pub fn findable_for(&self) -> Option<Duration> {
        if !self.only_contacts() {
            return None;
        }
        let until = (*lock(&self.findable_until))?;
        let left = until.saturating_duration_since(Instant::now());
        (!left.is_zero()).then_some(left)
    }

    /// Let everyone find this hidden PC for [`FINDABLE_FOR`], so that someone
    /// can send it a contact request.
    pub fn let_people_find(&self) {
        *lock(&self.findable_until) = Some(Instant::now() + FINDABLE_FOR);
        log::info!("everyone can find this PC for a while");
        self.notify();
    }

    /// Hide again (also once a contact was added while findable).
    pub fn stop_findable(&self) {
        if lock(&self.findable_until).take().is_some() {
            log::info!("only contacts can find this PC again");
            self.notify();
        }
    }

    /// Whether `uuid` may reach this PC while it is hidden: a contact, or a
    /// PC this one asked to be a contact (so that it can answer).
    pub fn may_reach(&self, uuid: &str) -> bool {
        self.trust.in_contacts(uuid)
            || lock(&self.contact_requests)
                .get(uuid)
                .is_some_and(|r| !r.incoming)
    }

    /// Whether a connection from `ip` may even start while this PC is hidden:
    /// it is an address of a device that [`Self::may_reach`] it. Checked
    /// before the handshake, which would tell the other side who this is.
    pub fn may_connect_from(&self, ip: IpAddr) -> bool {
        let peers: Vec<(String, Vec<SocketAddr>)> = lock(&self.peers)
            .values()
            .map(|p| (p.uuid.clone(), p.addrs.clone()))
            .collect();
        peers
            .iter()
            .any(|(uuid, addrs)| addrs.iter().any(|a| a.ip() == ip) && self.may_reach(uuid))
            || self.trust.contact_ips().contains(&ip)
    }

    /// Where a hidden PC announces itself: the addresses of everyone who
    /// [`Self::may_reach`] it.
    pub fn hidden_targets(&self) -> Vec<IpAddr> {
        let peers: Vec<(String, Vec<SocketAddr>)> = lock(&self.peers)
            .values()
            .map(|p| (p.uuid.clone(), p.addrs.clone()))
            .collect();
        let mut ips: Vec<IpAddr> = peers
            .into_iter()
            .filter(|(uuid, _)| self.may_reach(uuid))
            .flat_map(|(_, addrs)| addrs.into_iter().map(|a| a.ip()))
            .chain(self.trust.contact_ips())
            .collect();
        ips.sort();
        ips.dedup();
        ips
    }

    /// `uuid` is no longer a contact. Everything shared with it stops (the
    /// files stay); its key stays remembered. Only this PC changes.
    pub fn remove_contact(&self, uuid: &str) {
        if let Some(engine) = self.cowork.get() {
            engine.stop_all_with(uuid);
        }
        self.trust.remove_contact(uuid);
        lock(&self.contact_requests).remove(uuid);
        self.notify();
    }

    /// Tell the person something once (the UI shows it as a toast).
    pub fn toast(&self, text: impl Into<String>) {
        lock(&self.toasts).push(text.into());
        self.notify();
    }

    /// Edit or delete something sent earlier, here. `direction` is the
    /// direction of the item: outgoing when this PC sent it. Items not in
    /// memory are loaded from history first. `false` when it isn't there, or
    /// can't be changed.
    pub fn apply_change(&self, peer: &str, change: &Change, direction: Direction) -> bool {
        let done = match change {
            Change::EditMessage { id, text } => {
                self.find_message(peer, id, direction).is_some_and(|m| {
                    !m.is_deleted() && {
                        m.set_text(text.clone());
                        true
                    }
                })
            }
            Change::DeleteMessage { id } => {
                self.find_message(peer, id, direction).is_some_and(|m| {
                    m.mark_deleted();
                    true
                })
            }
            Change::DeleteTransfer { id } => {
                self.find_transfer(peer, id, direction).is_some_and(|t| {
                    t.status().is_finished() && {
                        // What was received is deleted for good (not into the
                        // Recycle Bin: it may be something sent by mistake);
                        // what was sent is the sender's own and stays. Only
                        // what this transfer put there is removed, never the
                        // folder it went into.
                        if direction == Direction::Incoming {
                            for path in t.placed() {
                                if let Err(e) = remove(&path) {
                                    log::warn!("couldn't delete {}: {e}", path.display());
                                    return false;
                                }
                            }
                        }
                        t.mark_deleted();
                        true
                    }
                })
            }
        };
        if done {
            self.notify();
        }
        done
    }

    /// Whether a message with this id is here, in memory or in history.
    pub fn has_message(&self, id: &str) -> bool {
        lock(&self.messages).iter().any(|m| m.id == id)
            || self
                .history
                .get()
                .is_some_and(|h| h.get_message(id).is_some())
    }

    /// Whether a transfer with this id is here, in memory or in history.
    pub fn has_transfer(&self, id: &str) -> bool {
        lock(&self.transfers).iter().any(|t| t.id == id)
            || self
                .history
                .get()
                .is_some_and(|h| h.get_transfer(id).is_some())
    }

    fn find_message(&self, peer: &str, id: &str, direction: Direction) -> Option<Arc<Message>> {
        let known = lock(&self.messages).iter().find(|m| m.id == id).cloned();
        let m = known.or_else(|| {
            let record = self.history.get()?.get_message(id)?;
            let m = Message::from_record(record);
            lock(&self.messages).push(m.clone());
            Some(m)
        })?;
        (m.peer_uuid == peer && m.direction == direction).then_some(m)
    }

    fn find_transfer(&self, peer: &str, id: &str, direction: Direction) -> Option<Arc<Transfer>> {
        let known = lock(&self.transfers).iter().find(|t| t.id == id).cloned();
        let t = known.or_else(|| {
            let record = self.history.get()?.get_transfer(id)?;
            let t = Transfer::from_record(record);
            lock(&self.transfers).push(t.clone());
            Some(t)
        })?;
        (t.peer_uuid == peer && t.direction == direction).then_some(t)
    }

    /// "Delete for me": on this PC only, the message becomes "This message
    /// was deleted", as it does when deleted for everyone.
    pub fn delete_message_here(&self, id: &str) {
        let m = lock(&self.messages).iter().find(|m| m.id == id).cloned();
        if let Some(m) = m {
            m.mark_deleted();
            self.notify();
        }
    }

    /// "Delete for me": on this PC only, the transfer becomes "This message
    /// was deleted". One still running can't be deleted. With
    /// `delete_files`, what a received one put in the download folder is
    /// deleted for good first; if that fails, nothing changes.
    pub fn delete_transfer_here(&self, id: &str, delete_files: bool) -> Result<(), String> {
        let Some(t) = lock(&self.transfers).iter().find(|t| t.id == id).cloned() else {
            return Ok(());
        };
        if !t.status().is_finished() {
            return Err("It is still being sent".into());
        }
        if delete_files && t.direction == Direction::Incoming {
            for path in t.placed() {
                if let Err(e) = remove(&path) {
                    log::warn!("couldn't delete {}: {e}", path.display());
                    let name = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                    return Err(format!("Couldn't delete {name}. Is it open?"));
                }
            }
        }
        t.mark_deleted();
        self.notify();
        Ok(())
    }

    /// Remove what is left of a deleted message from this PC, in memory and
    /// in history.
    pub fn forget_message(&self, id: &str) {
        lock(&self.messages).retain(|m| m.id != id);
        if let Some(h) = self.history.get() {
            h.forget_message(id);
        }
        self.notify();
    }

    /// Remove what is left of a deleted transfer from this PC, in memory and
    /// in history.
    pub fn forget_transfer(&self, id: &str) {
        lock(&self.transfers).retain(|t| t.id != id);
        if let Some(h) = self.history.get() {
            h.forget_transfer(id);
        }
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

    /// Track a request for trust, replacing (and closing) an earlier one
    /// with the same device.
    pub fn add_pairing(&self, pairing: Arc<Pairing>) {
        let old = lock(&self.pairings).insert(pairing.peer_uuid.clone(), pairing);
        if let Some(old) = old {
            old.close();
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

/// Delete a file or folder for good; already gone counts as done.
fn remove(path: &std::path::Path) -> std::io::Result<()> {
    let result = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    match result {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn a_repeated_warning_is_shown_once() {
        let shared = Shared::new(Config::default());
        let notified = Arc::new(AtomicUsize::new(0));
        let n = notified.clone();
        shared.set_notifier(move || {
            n.fetch_add(1, Ordering::Relaxed);
        });
        shared.warn("history", "disk full".into());
        shared.warn("history", "disk full".into());
        assert_eq!(notified.load(Ordering::Relaxed), 1);
        shared.warn("history", "locked".into());
        assert_eq!(notified.load(Ordering::Relaxed), 2);
        assert_eq!(lock(&shared.warnings)["history"], "locked");
    }
}
