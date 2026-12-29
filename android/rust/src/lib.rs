//! WireFerry's engine for the Android app (see `docs/android.md`). Kotlin
//! reads plain views, calls the same engine actions the desktop's `App::act`
//! makes, and hears through its `Listener` when something changed. The rules
//! stay in `wireferry` and `wireferry::view`; this only translates.

uniffi::setup_scaffolding!();

mod events;
mod key_sealer;
mod media_list;
mod picked;
mod views;

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
pub use key_sealer::*;
pub use media_list::*;
pub use picked::*;
pub use views::*;
use wireferry::model::{Direction, Message, Shared, Transfer, lock};
use wireferry::proto::Change;
use wireferry::search::Query;
use wireferry::secure::pairing::parse_number;
use wireferry::send;
use wireferry::view::contacts::{Contact, contacts};
use wireferry::view::timeline::{Rates, UnreadMarker, timeline};

/// Messages longer than this are cut, as on the desktop.
const MAX_MESSAGE_CHARS: usize = 16_000;

/// Implemented in Kotlin. Called from a background thread of the bridge's
/// own; never from the engine's threads.
#[uniffi::export(with_foreign)]
pub trait Listener: Send + Sync {
    /// Something visible changed: read the views again.
    fn changed(&self);
    /// Something new, for a notification while the app isn't in front.
    fn arrived(&self, arrival: Arrival);
    /// Files were put in place or deleted: rescan them (media scanner).
    fn placed(&self, paths: Vec<String>);
}

#[derive(Debug, uniffi::Error)]
pub enum ActionError {
    /// Plain text to show, e.g. "Ana is offline".
    Refused { reason: String },
    /// The device, message or transfer isn't known (any more).
    NotFound,
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActionError::Refused { reason } => f.write_str(reason),
            ActionError::NotFound => f.write_str("not found"),
        }
    }
}

impl std::error::Error for ActionError {}

fn refused(reason: String) -> ActionError {
    ActionError::Refused { reason }
}

/// How much of a conversation's stored history is loaded.
/// As the PC lists them.
const SEARCH_LIMIT: usize = 100;

#[derive(Default)]
struct Loaded {
    oldest: Option<DateTime<Local>>,
    more: bool,
}

#[derive(uniffi::Object)]
pub struct Engine {
    shared: Arc<Shared>,
    listener: Arc<dyn Listener>,
    loaded: Mutex<HashMap<String, Loaded>>,
    /// Of the open conversation.
    marker: Mutex<Option<UnreadMarker>>,
    rates: Mutex<Rates>,
    /// Whether this phone has a network address, and when that was looked
    /// up: at most every 10 s, as on the PC.
    on_network: Mutex<Option<(Instant, bool)>>,
}

/// Starts the engine once per process, as the desktop's `main` does before
/// its window opens; later calls return the running one.
#[cfg(target_os = "android")]
#[uniffi::export]
pub fn start(
    paths: Paths,
    device_name: String,
    listener: Arc<dyn Listener>,
    picked: Arc<dyn PickedReader>,
    register: Arc<dyn FileRegister>,
    keys: Arc<dyn KeySealer>,
) -> Arc<Engine> {
    use std::sync::OnceLock;

    use wireferry::config::Config;
    use wireferry::{logging, platform, recv};

    static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();
    let storage = PathBuf::from(&paths.downloads);
    ENGINE
        .get_or_init(|| {
            platform::init(
                platform::Paths {
                    data: paths.data.into(),
                    logs: paths.logs.into(),
                    downloads: paths.downloads.into(),
                },
                device_name,
                Box::new(Sealer(keys)),
            );
            logging::init();
            logging::log_crashes("main", |_| {});
            log::info!("WireFerry {} starting on Android", wireferry::VERSION);
            let mut config = Config::load();
            // Set in a version that could save anywhere (All files access).
            let mut moved = false;
            if let Some(storage) = storage.parent()
                && !saves_in(storage, &config.download_dir)
            {
                config.download_dir = Config::default().download_dir;
                config.save();
                moved = true;
            }
            let _ = std::fs::create_dir_all(&config.download_dir);
            recv::clean_staging(&config.download_dir, recv::KEEP_PARTIALS);
            let shared = Shared::open(config);
            let _ = shared.picked.set(Arc::new(Reader(picked)));
            shared.receive_in_place.store(true, Ordering::Relaxed);
            let _ = shared.media_list.set(Arc::new(Register(register)));
            if moved {
                shared.warn(
                    "folder",
                    format!(
                        "Android no longer lets {} save in the folder you chose. Files are now saved in Download/WireFerry.",
                        wireferry::NAME
                    ),
                );
            }
            wireferry::history::init(&shared);
            wireferry::apply_ports(&shared);
            Engine::attach(shared, listener)
        })
        .clone()
}

/// Whether Android lets the app save files of any type in `dir`: only inside
/// Download and Documents. `storage` is the phone's shared storage.
#[uniffi::export]
pub fn can_save_in(storage: String, dir: String) -> bool {
    saves_in(Path::new(&storage), Path::new(&dir))
}

fn saves_in(storage: &Path, dir: &Path) -> bool {
    let within = |top: &str| dir.starts_with(storage.join(top));
    (within("Download") || within("Documents"))
        && !dir
            .components()
            .any(|c| c == std::path::Component::ParentDir)
}

/// Opening it with a tap is safe (documents and media).
#[uniffi::export]
pub fn opens_safely(path: String) -> bool {
    wireferry::util::opens_safely(Path::new(&path))
}

#[uniffi::export]
pub fn version() -> String {
    wireferry::VERSION.to_string()
}

/// The PC's accent colours, for Settings → Appearance.
#[uniffi::export]
pub fn accents() -> Vec<views::AccentView> {
    views::accents()
}

/// As the PC's Settings word it ("7 days").
#[uniffi::export]
pub fn keep_label(keep: views::Keep) -> String {
    wireferry::config::KeepHistory::from(keep)
        .label()
        .to_string()
}

impl Engine {
    fn on_network(&self) -> bool {
        let mut cached = lock(&self.on_network);
        match *cached {
            Some((at, on)) if at.elapsed() < Duration::from_secs(10) => on,
            _ => {
                let on = wireferry::discovery::on_local_network();
                *cached = Some((Instant::now(), on));
                on
            }
        }
    }

    /// Around an engine that is already running (`start` on the phone, tests
    /// on the PC).
    pub fn attach(shared: Arc<Shared>, listener: Arc<dyn Listener>) -> Arc<Engine> {
        events::watch(shared.clone(), listener.clone());
        Arc::new(Engine {
            shared,
            listener,
            loaded: Mutex::new(HashMap::new()),
            marker: Mutex::new(None),
            rates: Mutex::new(Rates::default()),
            on_network: Mutex::new(None),
        })
    }

    fn contact(&self, uuid: &str) -> Result<Contact, ActionError> {
        contacts(&self.shared, Some(uuid))
            .into_iter()
            .find(|c| c.uuid == uuid)
            .ok_or(ActionError::NotFound)
    }

    fn sendable(&self, uuid: &str) -> Result<Contact, ActionError> {
        let c = self.contact(uuid)?;
        match c.cannot_send() {
            None => Ok(c),
            Some(why) => Err(refused(why)),
        }
    }

    fn pairable(&self, uuid: &str) -> Result<Contact, ActionError> {
        let c = self.contact(uuid)?;
        match c.cannot_pair() {
            None => Ok(c),
            Some(why) => Err(refused(why)),
        }
    }

    /// For texts such as "Waiting for Ana…".
    fn peer_name(&self, uuid: &str) -> String {
        lock(&self.shared.peers)
            .get(uuid)
            .map(|p| p.name.clone())
            .unwrap_or_default()
    }

    fn find_transfer(&self, id: &str) -> Option<Arc<Transfer>> {
        lock(&self.shared.transfers)
            .iter()
            .find(|t| t.id == id)
            .cloned()
    }

    fn find_message(&self, id: &str) -> Option<Arc<Message>> {
        lock(&self.shared.messages)
            .iter()
            .find(|m| m.id == id)
            .cloned()
    }

    fn ensure_loaded(&self, uuid: &str) {
        if lock(&self.loaded).contains_key(uuid) {
            return;
        }
        let loaded = self
            .shared
            .history
            .get()
            .and_then(|h| h.load_page(&self.shared, uuid, None).ok())
            .map(|page| Loaded {
                oldest: page.oldest,
                more: page.more,
            })
            .unwrap_or_default();
        lock(&self.loaded).insert(uuid.to_string(), loaded);
    }
}

#[uniffi::export]
impl Engine {
    // Views: plain copies, read under the engine's locks and returned at once.

    pub fn home(&self) -> HomeView {
        let config = self.shared.config();
        let status = wireferry::view::status::status(
            self.shared.listen_port.load(Ordering::Relaxed),
            self.on_network(),
        );
        HomeView {
            status: status.into(),
            status_text: status.text().into(),
            appearance: config.appearance.into(),
            accent: config.accent.rgb(),
            name: config.name,
            warnings: lock(&self.shared.warnings).values().cloned().collect(),
            only_contacts: self.shared.only_contacts(),
            findable_seconds: self.shared.findable_for().map(|d| d.as_secs()),
            running_transfers: self.shared.running_transfers() as u32,
        }
    }

    /// The device list, in the desktop's order.
    pub fn devices(&self) -> Vec<DeviceView> {
        let open = lock(&self.marker).as_ref().map(|m| m.uuid.clone());
        let mut rates = lock(&self.rates);
        contacts(&self.shared, open.as_deref())
            .iter()
            .map(|c| views::device(c, &mut rates))
            .collect()
    }

    /// Loads its newest page of history the first time.
    pub fn conversation(&self, uuid: String) -> ConversationView {
        self.ensure_loaded(&uuid);
        let peer = self.peer_name(&uuid);
        let mut rates = lock(&self.rates);
        let items = timeline(&self.shared, &uuid)
            .iter()
            .map(|a| views::item(a, &peer, &mut rates))
            .collect();
        let more = lock(&self.loaded).get(&uuid).is_some_and(|l| l.more);
        let marker = lock(&self.marker);
        let marker = marker.as_ref().filter(|m| m.uuid == uuid);
        ConversationView {
            items,
            more,
            unread_from_ms: marker.and_then(|m| m.first).map(|t| t.timestamp_millis()),
            unread_count: marker.map_or(0, |m| m.count as u32),
            uuid,
        }
    }

    /// Cheap: for a running transfer's progress.
    pub fn transfer(&self, id: String) -> Option<TransferView> {
        let t = self.find_transfer(&id)?;
        let peer = self.peer_name(&t.peer_uuid);
        Some(views::transfer(&t, &peer, &mut lock(&self.rates)))
    }

    /// Not finished yet, waiting ones too, oldest first: for the service's
    /// notification.
    pub fn running(&self) -> Vec<TransferView> {
        let list: Vec<Arc<Transfer>> = lock(&self.shared.transfers)
            .iter()
            .filter(|t| !t.status().is_finished())
            .cloned()
            .collect();
        let peers: Vec<String> = list.iter().map(|t| self.peer_name(&t.peer_uuid)).collect();
        let mut rates = lock(&self.rates);
        list.iter()
            .zip(peers)
            .map(|(t, peer)| views::transfer(t, &peer, &mut rates))
            .collect()
    }

    /// Open or just failed: what the key dialog shows.
    pub fn pairings(&self) -> Vec<PairingView> {
        lock(&self.shared.pairings)
            .values()
            .filter_map(|p| views::pairing(p))
            .collect()
    }

    pub fn contact_requests(&self) -> Vec<ContactRequestView> {
        lock(&self.shared.contact_requests)
            .iter()
            .map(|(uuid, r)| views::contact_request(uuid, r))
            .collect()
    }

    /// Short notices from the engine, each returned once.
    pub fn take_toasts(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.shared.toasts))
    }

    pub fn settings(&self) -> SettingsView {
        views::settings(&self.shared.config())
    }

    // The conversation on screen.

    /// Notes what is unread for the divider, then marks it all read.
    pub fn open_conversation(&self, uuid: String) {
        self.ensure_loaded(&uuid);
        {
            let mut marker = lock(&self.marker);
            if marker.as_ref().map(|m| m.uuid.as_str()) != Some(uuid.as_str()) {
                *marker = Some(UnreadMarker::new(&self.shared, &uuid));
            }
        }
        self.shared.mark_conversation_seen(&uuid);
    }

    /// Leaving it: the divider is worked out again next time.
    pub fn close_conversation(&self) {
        *lock(&self.marker) = None;
    }

    /// What arrived while it is on screen.
    pub fn mark_seen(&self, uuid: String) {
        self.shared.mark_conversation_seen(&uuid);
    }

    pub fn show_earlier(&self, uuid: String) {
        self.ensure_loaded(&uuid);
        let oldest = lock(&self.loaded).get(&uuid).and_then(|l| l.oldest);
        if let Some(h) = self.shared.history.get()
            && let Ok(page) = h.load_page(&self.shared, &uuid, oldest)
            && let Some(l) = lock(&self.loaded).get_mut(&uuid)
        {
            l.oldest = page.oldest.or(l.oldest);
            l.more = page.more;
        }
        self.shared.notify();
    }

    /// Like the PC's search: this conversation, memory and history, the
    /// newest 100 results.
    pub fn search(&self, uuid: String, text: String) -> SearchView {
        let query = Query::new(&text);
        let (hits, more) = wireferry::search::search(&self.shared, &uuid, &query, SEARCH_LIMIT);
        SearchView {
            hits: hits.iter().map(|h| views::hit(h, &query)).collect(),
            more,
        }
    }

    /// Loads older pages until the item from `ms` is in the conversation:
    /// for showing a search result.
    pub fn load_until(&self, uuid: String, ms: i64) {
        self.ensure_loaded(&uuid);
        loop {
            let (more, before) = match lock(&self.loaded).get(&uuid) {
                Some(l) => (l.more, l.oldest),
                None => return,
            };
            if !more || before.is_none_or(|oldest| oldest.timestamp_millis() <= ms) {
                break;
            }
            self.show_earlier(uuid.clone());
            if lock(&self.loaded).get(&uuid).and_then(|l| l.oldest) == before {
                break; // nothing more could be loaded
            }
        }
    }

    /// Where this device's received files are, as the PC's "Open received
    /// files" picks it: its own folder if there is one, else the download folder.
    pub fn received_folder(&self, uuid: String) -> String {
        let name = self.peer_name(&uuid);
        let dir = Some(name)
            .filter(|n| !n.is_empty())
            .and_then(|n| self.shared.existing_chat_folder(&n))
            .unwrap_or_else(|| self.shared.config().download_dir);
        views::path_string(&dir)
    }

    /// Settings → About, as on the PC.
    pub fn about(&self) -> AboutView {
        AboutView {
            version: wireferry::VERSION.to_string(),
            protocol: wireferry::proto::PROTOCOL.to_string(),
            device_id: self.shared.config().uuid,
        }
    }

    /// For the Quit dialog's text.
    pub fn quit_text(&self) -> String {
        let offline = "Until you start it again, this phone can't receive files or messages.";
        match self.shared.running_transfers() {
            0 => offline.to_string(),
            1 => format!("A transfer is still running. It will be stopped. {offline}"),
            n => format!("{n} transfers are still running. They will be stopped. {offline}"),
        }
    }

    // Sending.

    pub fn send_files(&self, uuid: String, paths: Vec<String>) -> Result<(), ActionError> {
        let c = self.sendable(&uuid)?;
        if !paths.is_empty() {
            send::send(
                &self.shared,
                c.target(),
                paths.into_iter().map(PathBuf::from).collect(),
            );
        }
        Ok(())
    }

    pub fn send_text(&self, uuid: String, text: String) -> Result<(), ActionError> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        let c = self.sendable(&uuid)?;
        send::send_text(&self.shared, c.target(), limit(text));
        Ok(())
    }

    /// A message this phone sent.
    pub fn edit_message(&self, id: String, text: String) -> Result<(), ActionError> {
        let m = self.find_message(&id).ok_or(ActionError::NotFound)?;
        let text = limit(text.trim());
        if text.is_empty() || m.text() == text {
            return Ok(());
        }
        let c = self.sendable(&m.peer_uuid)?;
        send::change(&self.shared, c.target(), Change::EditMessage { id, text });
        Ok(())
    }

    /// A failed message or transfer: sends it again (a transfer continues
    /// where it stopped if the other device still has that).
    pub fn retry(&self, id: String) -> Result<(), ActionError> {
        if let Some(m) = self.find_message(&id) {
            let c = self.sendable(&m.peer_uuid)?;
            send::deliver(&self.shared, m, c.target());
            return Ok(());
        }
        let t = self.find_transfer(&id).ok_or(ActionError::NotFound)?;
        let c = self.sendable(&t.peer_uuid)?;
        if !t.sources.is_empty() {
            send::retry(&self.shared, c.target(), &t);
        }
        Ok(())
    }

    pub fn cancel(&self, id: String) {
        if let Some(t) = self.find_transfer(&id) {
            t.cancel();
        }
    }

    /// Accept or Decline an incoming transfer.
    pub fn decide(&self, id: String, accept: bool) {
        if let Some(t) = self.find_transfer(&id) {
            t.decide(accept);
        }
    }

    // Deleting.

    /// On this phone only. `delete_files` also deletes what a received
    /// transfer put in place.
    pub fn delete_for_me(&self, id: String, delete_files: bool) -> Result<(), ActionError> {
        if self.find_message(&id).is_some() {
            self.shared.delete_message_here(&id);
            return Ok(());
        }
        let t = self.find_transfer(&id).ok_or(ActionError::NotFound)?;
        let delete_files = delete_files && t.direction == Direction::Incoming;
        let placed: Vec<String> = if delete_files {
            t.placed().iter().map(|p| path_string(p)).collect()
        } else {
            Vec::new()
        };
        self.shared
            .delete_transfer_here(&id, delete_files)
            .map_err(refused)?;
        if !placed.is_empty() {
            self.listener.placed(placed);
        }
        Ok(())
    }

    /// Asks the other device too.
    pub fn delete_for_everyone(&self, id: String) -> Result<(), ActionError> {
        let (peer, change) = if let Some(m) = self.find_message(&id) {
            (m.peer_uuid.clone(), Change::DeleteMessage { id })
        } else if let Some(t) = self.find_transfer(&id) {
            (t.peer_uuid.clone(), Change::DeleteTransfer { id })
        } else {
            return Err(ActionError::NotFound);
        };
        let c = self.sendable(&peer)?;
        send::change(&self.shared, c.target(), change);
        Ok(())
    }

    /// What is left of something this phone sent goes at once; what is left
    /// of something received stays.
    pub fn remove_placeholder(&self, id: String) {
        if let Some(m) = self.find_message(&id) {
            if m.is_deleted() && m.direction == Direction::Outgoing {
                self.shared.forget_message(&id);
            }
        } else if let Some(t) = self.find_transfer(&id)
            && t.is_deleted()
            && t.direction == Direction::Outgoing
        {
            self.shared.forget_transfer(&id);
        }
    }

    pub fn clear_conversation(&self, uuid: String) {
        self.shared.clear_conversation(&uuid);
        lock(&self.loaded).insert(uuid, Loaded::default());
    }

    // Keys and contacts.

    /// Confirm a changed key with a number.
    pub fn confirm_key(&self, uuid: String) -> Result<(), ActionError> {
        let c = self.pairable(&uuid)?;
        send::pair(&self.shared, c.target());
        Ok(())
    }

    /// Checked once all six digits are there; `true` when it was sent.
    pub fn submit_number(&self, uuid: String, number: String) -> bool {
        let Some(number) = parse_number(&number) else {
            return false;
        };
        let Some(p) = lock(&self.shared.pairings).get(&uuid).cloned() else {
            return false;
        };
        p.submit(number);
        true
    }

    /// Also declines.
    pub fn close_pairing(&self, uuid: String) {
        if let Some(p) = lock(&self.shared.pairings).get(&uuid).cloned() {
            p.close();
        }
    }

    pub fn ask_contact(&self, uuid: String) -> Result<(), ActionError> {
        let c = self.pairable(&uuid)?;
        send::ask_contact(&self.shared, c.target());
        Ok(())
    }

    pub fn answer_contact(&self, uuid: String, accept: bool) -> Result<(), ActionError> {
        let c = self.contact(&uuid)?;
        send::answer_contact(&self.shared, c.target(), accept);
        Ok(())
    }

    pub fn withdraw_contact(&self, uuid: String) -> Result<(), ActionError> {
        let c = self.contact(&uuid)?;
        send::withdraw_contact(&self.shared, c.target());
        Ok(())
    }

    /// Silent: only this phone changes.
    pub fn remove_contact(&self, uuid: String) {
        self.shared.remove_contact(&uuid);
    }

    /// While "Only contacts" is on: visible to everyone for a while.
    pub fn let_people_find(&self) {
        self.shared.let_people_find();
    }

    pub fn stop_findable(&self) {
        self.shared.stop_findable();
    }

    // The rest.

    /// Takes effect at once; a port that can't be used shows a warning.
    pub fn save_settings(&self, settings: SettingsView) {
        let mut config = lock(&self.shared.config);
        views::apply_settings(&settings, &mut config);
        config.save();
        let _ = std::fs::create_dir_all(&config.download_dir);
        drop(config);
        wireferry::apply_ports(&self.shared);
        self.shared.notify();
    }

    /// Before the app ends its process: stores what changed last.
    pub fn quit(&self) {
        if let Some(history) = self.shared.history.get() {
            history.flush();
        }
        log::info!("quitting");
    }
}

fn limit(text: &str) -> String {
    text.chars().take(MAX_MESSAGE_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_saved_only_where_android_allows_it() {
        let ok = |dir: &str| can_save_in("/storage/emulated/0".into(), dir.into());
        assert!(ok("/storage/emulated/0/Download"));
        assert!(ok("/storage/emulated/0/Download/WireFerry"));
        assert!(ok("/storage/emulated/0/Documents/From the PC"));
        assert!(!ok("/storage/emulated/0"));
        assert!(!ok("/storage/emulated/0/Downloads2"));
        assert!(!ok("/storage/emulated/0/Pictures"));
        assert!(!ok("/storage/emulated/0/Download/../Pictures"));
        assert!(!ok("/storage/1A2B-3C4D/Download"));
    }
}
