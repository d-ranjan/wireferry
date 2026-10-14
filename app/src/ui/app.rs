//! The window's state and everything the person can do. The window reports
//! each click or edit as `Store.act(kind, a, b)`; [`App::act`] carries it
//! out, then [`App::refresh`] (in `refresh.rs`) fills the window again.

use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use lanshare::config::{Accent, Appearance, KeepHistory, Visibility};
use lanshare::model::{Delivery, Direction, Message, Shared, Status, Transfer, lock};
use lanshare::proto::Change;
use lanshare::search::Hit;
use lanshare::secure::pairing::parse_number;
use lanshare::secure::{DeviceTrust, Pairing, PairingState};
use lanshare::{autostart, discovery, send, util, window};
use slint::{ComponentHandle, Model, VecModel};

use super::background::{FirewallCheck, SoundTest, Wake};
use super::chat::{Click, Conversation, Rates, UnreadMarker, click_action};
use super::contacts::{Contact, contacts};
use super::cowork::{AcceptDialog, CoworkUi};
use super::draft::SettingsDraft;
use super::many::{SendToMany, sending_text};
use super::palette::{Palette, system_is_dark};
use super::{
    AppWindow, ChatItem, FolderBanner, FolderChip, ManyFile, ManyRow, PanelRow, SearchHit,
    SideItem, Store,
};

/// Longest message the box accepts (characters; stays below the 64 KB wire limit).
pub const MAX_MESSAGE_CHARS: usize = 16_000;
/// Most search results listed.
pub const SEARCH_LIMIT: usize = 100;
/// How long a search result stays lit, then fades.
pub const HIGHLIGHT: Duration = Duration::from_millis(1000);

/// What the "Delete?" confirmation is about.
pub enum DeleteTarget {
    Message(Arc<Message>),
    Transfer(Arc<Transfer>),
}

pub struct DeleteRequest {
    pub target: DeleteTarget,
    /// "Delete for everyone": on both PCs. Otherwise "Delete for me".
    pub everyone: bool,
}

impl DeleteRequest {
    /// A file or folder that came from the other PC: Delete for me can take
    /// it off this PC too.
    pub fn received_file(&self) -> bool {
        matches!(&self.target, DeleteTarget::Transfer(t)
            if t.direction == Direction::Incoming && !t.placed().is_empty())
    }
}

/// The search panel's state for one conversation.
pub struct ChatSearch {
    pub uuid: String,
    pub text: String,
    /// What `hits` were found for (`None`: not searched yet).
    pub searched: Option<String>,
    pub hits: Vec<Hit>,
    pub more: bool,
}

/// A search result being shown: lit, then fading.
pub struct Jump {
    pub uuid: String,
    pub id: String,
    pub started: Instant,
}

/// The open Settings window: the values are in `Store.s-*`; this keeps
/// what isn't shown there.
pub struct SettingsWindow {
    pub draft: SettingsDraft,
    pub sound_test: SoundTest,
}

/// Something that needs one of Windows' own dialogs (a file or folder
/// picker). They run their own message loop, so they are shown after the
/// action, outside the borrow of the App ([`super::act`]).
pub enum Picker {
    /// Send files or a folder to this device.
    Send {
        uuid: String,
        name: String,
        folder: bool,
    },
    /// Add files or a folder to Send to many.
    Many { folder: bool },
    /// The download folder in Settings.
    DownloadDir { current: String },
    /// A folder to work on together with this device.
    Share { uuid: String, name: String },
    /// Where an accepted shared folder goes.
    AcceptPath { folder: String },
}

pub struct App {
    pub ui: AppWindow,
    pub shared: Arc<Shared>,
    /// Asks the window to refresh, from any thread.
    pub wake: Wake,
    pub selected: Option<String>,
    pub rates: Rates,
    pub toast: Option<(String, Instant)>,
    pub local_ips: Vec<Ipv4Addr>,
    pub local_ips_at: Instant,
    /// Windows' own light/dark setting, looked at every few seconds.
    pub system_dark: (Instant, bool),
    pub applied: Option<Palette>,
    /// Incoming requests the person has already been alerted about.
    pub alerted: HashSet<String>,
    /// Unsent text per conversation.
    pub drafts: HashMap<String, String>,
    /// Loaded part of each opened conversation.
    pub conversations: HashMap<String, Conversation>,
    pub confirm_clear: Option<(String, String)>,
    pub confirm_delete: Option<DeleteRequest>,
    pub confirm_remove: Option<(String, String)>,
    /// Quitting waits for a yes: this many transfers are running.
    pub confirm_quit: Option<usize>,
    /// Items created before this are from history and never trigger alerts.
    pub started: DateTime<Local>,
    pub unread_marker: Option<UnreadMarker>,
    pub firewall: FirewallCheck,
    pub search: Option<ChatSearch>,
    pub jump: Option<Jump>,
    pub cowork: CoworkUi,
    /// The message being edited (device id, message id) and its new text.
    pub editing: Option<(String, String)>,
    pub edit_text: String,
    pub many: Option<SendToMany>,
    pub settings: Option<SettingsWindow>,
    /// The window has the keyboard focus.
    pub focused: bool,
    /// The window was on screen at the last refresh (see [`App::refresh`]).
    pub on_screen: bool,
    /// Files are being dragged over the window.
    pub drag_hover: bool,
    /// Something moves (a transfer, a spinner): refresh often.
    pub busy: bool,

    pub side_items: Rc<VecModel<SideItem>>,
    pub items: Rc<VecModel<ChatItem>>,
    pub warnings: Rc<VecModel<slint::SharedString>>,
    pub folder_chips: Rc<VecModel<FolderChip>>,
    pub folder_banners: Rc<VecModel<FolderBanner>>,
    pub panel_rows: Rc<VecModel<PanelRow>>,
    pub hits: Rc<VecModel<SearchHit>>,
    pub many_rows: Rc<VecModel<ManyRow>>,
    pub many_files: Rc<VecModel<ManyFile>>,
}

impl App {
    pub fn new(ui: AppWindow, shared: Arc<Shared>, wake: Wake) -> Self {
        let app = Self {
            ui,
            shared,
            wake,
            selected: None,
            rates: Rates::default(),
            toast: None,
            local_ips: discovery::local_ips(),
            local_ips_at: Instant::now(),
            system_dark: (Instant::now(), system_is_dark()),
            applied: None,
            alerted: HashSet::new(),
            drafts: HashMap::new(),
            conversations: HashMap::new(),
            confirm_clear: None,
            confirm_delete: None,
            confirm_remove: None,
            confirm_quit: None,
            started: Local::now(),
            unread_marker: None,
            firewall: FirewallCheck::default(),
            search: None,
            jump: None,
            cowork: CoworkUi::default(),
            editing: None,
            edit_text: String::new(),
            many: None,
            settings: None,
            focused: true,
            on_screen: false,
            drag_hover: false,
            busy: false,
            side_items: Rc::new(VecModel::default()),
            items: Rc::new(VecModel::default()),
            warnings: Rc::new(VecModel::default()),
            folder_chips: Rc::new(VecModel::default()),
            folder_banners: Rc::new(VecModel::default()),
            panel_rows: Rc::new(VecModel::default()),
            hits: Rc::new(VecModel::default()),
            many_rows: Rc::new(VecModel::default()),
            many_files: Rc::new(VecModel::default()),
        };
        let s = app.ui.global::<Store>();
        s.set_side_items(app.side_items.clone().into());
        s.set_items(app.items.clone().into());
        s.set_warnings(app.warnings.clone().into());
        s.set_folder_chips(app.folder_chips.clone().into());
        s.set_folder_banners(app.folder_banners.clone().into());
        s.set_panel_rows(app.panel_rows.clone().into());
        s.set_hits(app.hits.clone().into());
        s.set_many_rows(app.many_rows.clone().into());
        s.set_many_files(app.many_files.clone().into());
        app.draw_logos();
        s.set_version(lanshare::VERSION.into());
        s.set_protocol(lanshare::proto::PROTOCOL.to_string().into());
        s.set_build(
            if cfg!(target_pointer_width = "64") {
                "64-bit"
            } else {
                "32-bit"
            }
            .into(),
        );
        let keep: Vec<slint::SharedString> =
            KeepHistory::ALL.iter().map(|k| k.label().into()).collect();
        s.set_s_keep_options(Rc::new(VecModel::from(keep)).into());
        let accents: Vec<super::AccentView> = Accent::ALL
            .iter()
            .map(|a| super::AccentView {
                tint: super::palette::hex(a.rgb()),
                label: a.label().into(),
            })
            .collect();
        s.set_accents(Rc::new(VecModel::from(accents)).into());
        app
    }

    pub fn store(&self) -> Store<'_> {
        self.ui.global::<Store>()
    }

    pub fn show_toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
        // Gone after three seconds, even when nothing else changes.
        let wake = self.wake.clone();
        slint::Timer::single_shot(Duration::from_millis(3050), move || wake());
    }

    fn contact(&self, uuid: &str) -> Option<Contact> {
        contacts(&self.shared).into_iter().find(|c| c.uuid == uuid)
    }

    fn selected_contact(&self) -> Option<Contact> {
        self.selected.as_deref().and_then(|id| self.contact(id))
    }

    fn transfer(&self, id: &str) -> Option<Arc<Transfer>> {
        lock(&self.shared.transfers)
            .iter()
            .find(|t| t.id == id)
            .cloned()
    }

    fn message(&self, id: &str) -> Option<Arc<Message>> {
        lock(&self.shared.messages)
            .iter()
            .find(|m| m.id == id)
            .cloned()
    }

    /// What the message box shows for the open conversation.
    fn composer_text(&self) -> String {
        let Some(uuid) = &self.selected else {
            return String::new();
        };
        if self.editing.as_ref().is_some_and(|(u, _)| u == uuid) {
            self.edit_text.clone()
        } else {
            self.drafts.get(uuid).cloned().unwrap_or_default()
        }
    }

    /// Open the conversation with `uuid`.
    pub fn select(&mut self, uuid: String) {
        if self.selected.as_deref() == Some(uuid.as_str()) {
            return;
        }
        // Search belongs to one conversation.
        if self.search.as_ref().is_some_and(|s| s.uuid != uuid) {
            self.search = None;
        }
        self.selected = Some(uuid);
        let s = self.store();
        s.set_draft(self.composer_text().into());
        s.set_scroll_end(s.get_scroll_end() + 1);
        s.set_focus_composer(s.get_focus_composer() + 1);
    }

    /// Carry out what the person did. A file or folder picker it needs is
    /// returned, to be shown by the caller.
    pub fn act(&mut self, kind: &str, a: &str, b: &str) -> Option<Picker> {
        match kind {
            "select" => self.select(a.to_string()),
            "filter" | "many-filter" | "many-text" | "search" | "preview" => {
                if kind == "many-filter"
                    && let Some(many) = &mut self.many
                {
                    many.filter = a.to_string();
                }
                if kind == "many-text"
                    && let Some(many) = &mut self.many
                {
                    many.text = a.to_string();
                }
                if kind == "search"
                    && let Some(search) = &mut self.search
                {
                    search.text = a.to_string();
                }
            }
            "draft" => self.edited_draft(a),
            "send" => self.send_text(a),
            "pick-files" | "pick-folder" => {
                let c = self.selected_contact()?;
                if let Some(why) = c.cannot_send() {
                    self.show_toast(why);
                    return None;
                }
                return Some(Picker::Send {
                    uuid: c.uuid,
                    name: c.name,
                    folder: kind == "pick-folder",
                });
            }
            "cancel" => {
                if let Some(t) = self.transfer(a) {
                    t.cancel();
                }
            }
            "accept-transfer" | "decline-transfer" => {
                if let Some(t) = self.transfer(a) {
                    t.decide(kind == "accept-transfer");
                }
            }
            "retry-transfer" => {
                if let Some(t) = self.transfer(a)
                    && let Some(c) = self.contact(&t.peer_uuid)
                {
                    // Continues where it stopped, if the other PC still has that.
                    match c.cannot_send() {
                        None if !t.sources.is_empty() => {
                            send::retry(&self.shared, c.target(), &t);
                        }
                        None => {}
                        Some(why) => self.show_toast(why),
                    }
                }
            }
            "click-transfer" => {
                if let Some(t) = self.transfer(a)
                    && let Some((click, _)) = click_action(&t, &t.snapshot())
                {
                    match click {
                        Click::Open(p) => util::open(&p),
                        Click::Reveal(p) => util::reveal(&p),
                    }
                }
            }
            "retry-message" => {
                if let Some(m) = self.message(a)
                    && let Some(c) = self.contact(&m.peer_uuid)
                {
                    match c.cannot_send() {
                        None => send::deliver(&self.shared, m, c.target()),
                        Some(why) => self.show_toast(why),
                    }
                }
            }
            "copy-message" => {
                if let Some(m) = self.message(a) {
                    super::clipboard::set_text(&m.text());
                }
            }
            "edit-message" => {
                if let Some(m) = self.message(a)
                    && let Some(c) = self.contact(&m.peer_uuid)
                {
                    match c.cannot_send() {
                        None => {
                            self.edit_text = m.text();
                            self.editing = Some((m.peer_uuid.clone(), m.id.clone()));
                            let s = self.store();
                            s.set_draft(self.edit_text.clone().into());
                            s.set_focus_composer(s.get_focus_composer() + 1);
                        }
                        Some(why) => self.show_toast(why),
                    }
                }
            }
            "cancel-edit" => self.cancel_edit(),
            "delete-message" => {
                if let Some(m) = self.message(a) {
                    self.ask_delete(DeleteTarget::Message(m), b == "everyone");
                }
            }
            "delete-transfer" => {
                if let Some(t) = self.transfer(a) {
                    self.ask_delete(DeleteTarget::Transfer(t), b == "everyone");
                }
            }
            // What is left of something this PC sent goes at once; what is
            // left of something received stays.
            "delete-placeholder" => {
                if let Some(m) = self.message(a) {
                    if m.is_deleted() && m.direction == Direction::Outgoing {
                        self.shared.forget_message(a);
                    }
                } else if let Some(t) = self.transfer(a)
                    && t.is_deleted()
                    && t.direction == Direction::Outgoing
                {
                    self.shared.forget_transfer(a);
                }
            }
            "confirm-delete" => self.confirm_delete(),
            "cancel-delete" => self.confirm_delete = None,
            "show-earlier" => {
                if let Some(uuid) = self.selected.clone() {
                    self.show_earlier(&uuid);
                }
            }
            "ask-clear" => {
                if let Some(c) = self.contact(a) {
                    self.confirm_clear = Some((c.uuid, c.name));
                }
            }
            "confirm-clear" => {
                if let Some((uuid, _)) = self.confirm_clear.take() {
                    self.shared.clear_conversation(&uuid);
                    self.conversations.insert(uuid, Conversation::default());
                }
            }
            "cancel-clear" => self.confirm_clear = None,
            "open-search" => self.open_search(),
            "close-search" => self.search = None,
            "jump" => self.jump_to(a),
            "open-chat-folder" => {
                if let Some(c) = self.contact(a) {
                    let dir = self
                        .shared
                        .existing_chat_folder(&c.name)
                        .unwrap_or_else(|| self.shared.config().download_dir);
                    util::open(&dir);
                }
            }
            "open-downloads" => util::open(&self.shared.config().download_dir),
            "reveal" => util::reveal(&PathBuf::from(a)),
            "pair" | "pair-again" => {
                let uuid = if kind == "pair-again" {
                    self.shown_pairing().map(|p| p.peer_uuid.clone())
                } else {
                    Some(a.to_string())
                };
                if let Some(c) = uuid.and_then(|u| self.contact(&u)) {
                    match c.cannot_pair() {
                        None => {
                            send::pair(&self.shared, c.target());
                        }
                        Some(why) => self.show_toast(why),
                    }
                }
            }
            "pairing-typed" => self.typed_number(a),
            "close-pairing" => {
                if let Some(p) = self.shown_pairing() {
                    p.close();
                }
            }
            "add-contact" => {
                if let Some(c) = self.contact(a) {
                    self.add_contact(&c);
                }
            }
            "answer-contact" => {
                if let Some(c) = self.contact(a) {
                    send::answer_contact(&self.shared, c.target(), b == "yes");
                }
            }
            "withdraw-contact" => {
                if let Some(c) = self.contact(a) {
                    send::withdraw_contact(&self.shared, c.target());
                }
            }
            "ask-remove-contact" => {
                if let Some(c) = self.contact(a) {
                    self.confirm_remove = Some((c.uuid, c.name));
                }
            }
            "confirm-remove-contact" => {
                if let Some((uuid, name)) = self.confirm_remove.take() {
                    self.shared.remove_contact(&uuid);
                    self.show_toast(format!("{name} was removed from contacts"));
                }
            }
            "cancel-remove-contact" => self.confirm_remove = None,
            // Always asked: quitting by mistake stops files arriving.
            "quit" => self.confirm_quit = Some(self.shared.running_transfers()),
            "confirm-quit" => {
                self.confirm_quit = None;
                window::quit();
            }
            "cancel-quit" => self.confirm_quit = None,
            "let-find" => self.shared.let_people_find(),
            "stop-find" => self.shared.stop_findable(),
            "open-many" => {
                self.many = Some(SendToMany::default());
                let s = self.store();
                s.set_many_filter("".into());
                s.set_many_text("".into());
            }
            "close-many" => self.many = None,
            "many-toggle" => {
                if let Some(many) = &mut self.many
                    && !many.picked.remove(a)
                {
                    many.picked.insert(a.to_string());
                }
            }
            "many-select-all" => self.many_select_all(),
            "many-fold" => {
                if let Some(many) = &mut self.many {
                    many.unfolded = !many.unfolded;
                }
            }
            "many-remove" => {
                if let Some(many) = &mut self.many
                    && let Ok(i) = a.parse::<usize>()
                    && i < many.paths.len()
                {
                    many.paths.remove(i);
                }
            }
            "many-files" | "many-folder" => {
                return Some(Picker::Many {
                    folder: kind == "many-folder",
                });
            }
            "send-many" => self.send_many(),
            "open-settings" => self.open_settings(),
            "close-settings" => {
                self.settings = None;
            }
            "save-settings" => self.save_settings(),
            "pick-download-dir" => {
                return Some(Picker::DownloadDir {
                    current: self.store().get_s_dir().to_string(),
                });
            }
            "test-sound" => {
                if let Some(w) = &self.settings {
                    w.sound_test.play(&self.wake);
                }
            }
            "allow-firewall" => {
                let s = self.store();
                let ports = (
                    s.get_s_discovery_port() as u16,
                    s.get_s_transfer_port() as u16,
                );
                self.firewall.allow(ports, &self.wake);
            }
            "open-logs" => {
                if let Some(dir) = lanshare::logging::dir() {
                    util::open(&dir);
                }
            }
            "open-settings-folder" => {
                if let Some(dir) = settings_folder() {
                    util::open(&dir);
                }
            }
            "escape" => self.escape(),
            "scale" => self.draw_logos(),
            _ => return self.act_cowork(kind, a, b),
        }
        None
    }

    /// Draws the logos at the pixel size they take on screen: the renderer
    /// scales images by dropping or repeating pixels, which made them choppy.
    fn draw_logos(&self) {
        let scale = self.ui.window().scale_factor();
        let px = |logical: f32| (logical * scale).round() as usize;
        let s = self.ui.global::<Store>();
        s.set_logo(super::logo(px(84.0)));
        s.set_about_logo(super::logo(px(64.0)));
    }

    /// Esc: closes what is on top.
    fn escape(&mut self) {
        if self.settings.take().is_some()
            || self.confirm_delete.take().is_some()
            || self.confirm_clear.take().is_some()
            || self.confirm_remove.take().is_some()
            || self.many.take().is_some()
            || self.confirm_quit.take().is_some()
            || self.cowork.accept.take().is_some()
            || self.cowork.stop.take().is_some()
        {
            return;
        }
        if let Some(p) = self.shown_pairing() {
            p.close();
        } else if self
            .editing
            .as_ref()
            .is_some_and(|(u, _)| Some(u) == self.selected.as_ref())
        {
            self.cancel_edit();
        } else {
            self.search = None;
        }
    }

    fn edited_draft(&mut self, text: &str) {
        let mut text = text.to_string();
        if text.chars().count() > MAX_MESSAGE_CHARS {
            text = text.chars().take(MAX_MESSAGE_CHARS).collect();
            self.store().set_draft(text.clone().into());
        }
        let Some(uuid) = self.selected.clone() else {
            return;
        };
        if self.editing.as_ref().is_some_and(|(u, _)| *u == uuid) {
            self.edit_text = text;
        } else {
            self.drafts.insert(uuid, text);
        }
    }

    fn send_text(&mut self, text: &str) {
        let text = text.trim().to_string();
        let Some(c) = self.selected_contact() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        if self.editing.as_ref().is_some_and(|(u, _)| *u == c.uuid) {
            let (_, id) = self.editing.take().expect("checked");
            let unchanged = lock(&self.shared.messages)
                .iter()
                .any(|m| m.id == id && m.text() == text);
            match c.cannot_send() {
                _ if unchanged => {}
                None => send::change(&self.shared, c.target(), Change::EditMessage { id, text }),
                Some(why) => self.show_toast(why),
            }
            self.store().set_draft(self.composer_text().into());
        } else {
            match c.cannot_send() {
                None => {
                    send::send_text(&self.shared, c.target(), text);
                    self.drafts.remove(&c.uuid);
                    let s = self.store();
                    s.set_draft("".into());
                    s.set_scroll_end(s.get_scroll_end() + 1);
                }
                Some(why) => self.show_toast(why),
            }
        }
        let s = self.store();
        s.set_focus_composer(s.get_focus_composer() + 1);
    }

    fn cancel_edit(&mut self) {
        self.editing = None;
        self.store().set_draft(self.composer_text().into());
    }

    fn ask_delete(&mut self, target: DeleteTarget, everyone: bool) {
        self.confirm_delete = Some(DeleteRequest { target, everyone });
        self.store().set_delete_file(false);
    }

    fn confirm_delete(&mut self) {
        let Some(request) = self.confirm_delete.take() else {
            return;
        };
        // Delete for me: this PC only, nothing to ask the other one.
        if !request.everyone {
            match &request.target {
                DeleteTarget::Message(m) => self.shared.delete_message_here(&m.id),
                DeleteTarget::Transfer(t) => {
                    let delete_file = request.received_file() && self.store().get_delete_file();
                    if let Err(why) = self.shared.delete_transfer_here(&t.id, delete_file) {
                        self.show_toast(why);
                    }
                }
            }
            return;
        }
        let (peer, change) = match request.target {
            DeleteTarget::Message(m) => (
                m.peer_uuid.clone(),
                Change::DeleteMessage { id: m.id.clone() },
            ),
            DeleteTarget::Transfer(t) => (
                t.peer_uuid.clone(),
                Change::DeleteTransfer { id: t.id.clone() },
            ),
        };
        if let Some(c) = self.contact(&peer) {
            match c.cannot_send() {
                None => send::change(&self.shared, c.target(), change),
                Some(why) => self.show_toast(why),
            }
        }
    }

    fn open_search(&mut self) {
        let Some(uuid) = self.selected.clone() else {
            return;
        };
        if self.search.as_ref().is_none_or(|s| s.uuid != uuid) {
            self.search = Some(ChatSearch {
                uuid,
                text: String::new(),
                searched: None,
                hits: Vec::new(),
                more: false,
            });
            self.store().set_search_text("".into());
        }
        // The search and folder panels share the right side.
        self.cowork.panel = None;
        let s = self.store();
        s.set_focus_search(s.get_focus_search() + 1);
    }

    /// Show a search result in its conversation.
    fn jump_to(&mut self, id: &str) {
        let Some(search) = &self.search else {
            return;
        };
        let Some(hit) = search.hits.iter().find(|h| h.id == id) else {
            return;
        };
        let (uuid, created) = (search.uuid.clone(), hit.created);
        self.load_until(&uuid, created);
        self.jump = Some(Jump {
            uuid,
            id: id.to_string(),
            started: Instant::now(),
        });
    }

    /// Send `c` a contact request, if it can get one now.
    pub fn add_contact(&mut self, c: &Contact) {
        match c.cannot_pair() {
            None => send::ask_contact(&self.shared, c.target()),
            Some(why) => self.show_toast(why),
        }
    }

    /// The trust request to show: the open conversation's first, then any
    /// other that is still going.
    pub fn shown_pairing(&self) -> Option<Arc<Pairing>> {
        let showable = |p: &Pairing| {
            let state = p.state();
            state.is_open() || matches!(state, PairingState::Failed(_))
        };
        let pairings = lock(&self.shared.pairings);
        self.selected
            .as_ref()
            .and_then(|uuid| pairings.get(uuid))
            .filter(|p| showable(p))
            .or_else(|| pairings.values().find(|p| showable(p)))
            .cloned()
    }

    /// The number typed in the trust dialog: digits and spaces only, checked
    /// as soon as all six digits are there.
    fn typed_number(&mut self, typed: &str) {
        let mut typed: String = typed
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == ' ')
            .take(7)
            .collect();
        if let Some(number) = parse_number(&typed)
            && let Some(p) = self.shown_pairing()
        {
            p.submit(number);
            typed.clear();
        }
        self.store().set_pairing_typed(typed.into());
    }

    fn many_select_all(&mut self) {
        let contacts = contacts(&self.shared);
        let Some(many) = &mut self.many else {
            return;
        };
        let list = super::many::choices(&contacts);
        let (rows, _) = super::many::shown(&list, &many.filter, many.unfolded);
        // Select all works on what is shown, so a search narrows it.
        let selectable: Vec<String> = rows
            .iter()
            .filter(|c| c.unavailable.is_none())
            .map(|c| c.contact.uuid.clone())
            .collect();
        let all = selectable.iter().all(|id| many.picked.contains(id));
        for id in selectable {
            if all {
                many.picked.remove(&id);
            } else {
                many.picked.insert(id);
            }
        }
    }

    /// Send what the Send to many dialog holds to each ticked device that can
    /// be reached, as ordinary messages and transfers, all at once.
    fn send_many(&mut self) {
        let contacts = contacts(&self.shared);
        let Some(many) = self.many.take_if(|m| m.can_send(&contacts)) else {
            return;
        };
        let text = many.text.trim();
        let targets = many.targets(&contacts);
        for c in &targets {
            if !text.is_empty() {
                send::send_text(&self.shared, c.target(), text.to_string());
            }
            if !many.paths.is_empty() {
                send::send(&self.shared, c.target(), many.paths.clone());
            }
        }
        self.show_toast(sending_text(targets.len()));
    }

    /// Files dropped on the window go to the selected device, or into the
    /// Send to many dialog while it is open.
    pub fn dropped(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if let Some(many) = &mut self.many {
            many.add_paths(paths);
            return;
        }
        match self.selected_contact() {
            Some(c) => self.send_to(&c, paths),
            None => self.show_toast("Pick a device on the left first"),
        }
    }

    fn send_to(&mut self, c: &Contact, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if let Some(why) = c.cannot_send() {
            self.show_toast(why);
            return;
        }
        send::send(&self.shared, c.target(), paths);
        let s = self.store();
        s.set_scroll_end(s.get_scroll_end() + 1);
    }

    /// What a file or folder picker returned.
    pub fn picked(&mut self, picker: Picker, paths: Option<Vec<PathBuf>>) {
        let Some(paths) = paths else {
            return;
        };
        match picker {
            Picker::Send { uuid, .. } => {
                if let Some(c) = self.contact(&uuid) {
                    self.send_to(&c, paths);
                }
            }
            Picker::Many { .. } => {
                if let Some(many) = &mut self.many {
                    many.add_paths(paths);
                }
            }
            Picker::DownloadDir { .. } => {
                if let Some(dir) = paths.into_iter().next() {
                    self.store().set_s_dir(dir.display().to_string().into());
                }
            }
            Picker::Share { uuid, .. } => {
                if let (Some(path), Some(engine)) =
                    (paths.into_iter().next(), self.shared.cowork.get())
                    && let Err(e) = engine.share(&uuid, &path)
                {
                    self.show_toast(e);
                }
            }
            Picker::AcceptPath { .. } => {
                if let (Some(path), Some(dialog)) =
                    (paths.into_iter().next(), &mut self.cowork.accept)
                {
                    dialog.path = path;
                }
            }
        }
    }

    /// Flash the taskbar for new incoming requests (and open that conversation
    /// if nothing else is open), and for new messages while LANShare is in
    /// the background.
    pub fn alert_requests(&mut self) {
        let pending: Vec<Arc<Transfer>> = lock(&self.shared.transfers)
            .iter()
            .filter(|t| t.status() == Status::Pending && !self.alerted.contains(&t.id))
            .cloned()
            .collect();
        for t in pending {
            self.alerted.insert(t.id.clone());
            window::flash();
            if self.selected.is_none() {
                self.select(t.peer_uuid.clone());
            }
        }
        let fresh: Vec<String> = lock(&self.shared.messages)
            .iter()
            .filter(|m| {
                m.direction == Direction::Incoming
                    && !m.is_seen()
                    && m.created >= self.started
                    && !self.alerted.contains(&m.id)
            })
            .map(|m| m.id.clone())
            .collect();
        if !fresh.is_empty() {
            self.alerted.extend(fresh);
            if !self.focused {
                window::flash();
            }
        }
        // Another PC asks to work on a folder together.
        let requests = self
            .shared
            .cowork
            .get()
            .map(|e| e.all_requests())
            .unwrap_or_default();
        for (peer, request) in requests {
            if self.alerted.insert(request.id.clone()) {
                window::flash();
                self.select(peer);
            }
        }
        // Another PC asks to be a contact.
        let asking: Vec<(String, String)> = lock(&self.shared.contact_requests)
            .iter()
            .filter(|(_, r)| r.incoming && !self.alerted.contains(&r.id))
            .map(|(uuid, r)| (uuid.clone(), r.id.clone()))
            .collect();
        for (uuid, id) in asking {
            self.alerted.insert(id);
            window::flash();
            if self.selected.is_none() {
                self.select(uuid);
            }
        }
        // Another PC asks to confirm its key: its dialog opens over its conversation.
        let asking: Vec<Arc<Pairing>> = lock(&self.shared.pairings)
            .values()
            .filter(|p| p.incoming && p.state().is_open() && !self.alerted.contains(&p.id))
            .cloned()
            .collect();
        for p in asking {
            self.alerted.insert(p.id.clone());
            window::flash();
            self.select(p.peer_uuid.clone());
        }
        // A key was confirmed: its dialog has closed, so say so once.
        let confirmed: Vec<Arc<Pairing>> = lock(&self.shared.pairings)
            .values()
            .filter(|p| p.state() == PairingState::Confirmed)
            .cloned()
            .collect();
        for p in confirmed {
            if self.alerted.insert(format!("{}:confirmed", p.id)) {
                self.show_toast(format!("{} is confirmed", p.peer_name));
            }
        }
    }

    /// Bookkeeping for the open conversation: load its newest history the
    /// first time, note what is unread for the divider (once per opening),
    /// then mark everything as read if `seen` (someone can see it).
    pub fn open_conversation(&mut self, uuid: &str, seen: bool) {
        self.ensure_loaded(uuid);
        if self.unread_marker.as_ref().map(|u| u.uuid.as_str()) != Some(uuid) {
            self.unread_marker = Some(UnreadMarker::new(&self.shared, uuid));
        }
        if seen {
            self.shared.mark_conversation_seen(uuid);
        }
    }

    /// Load the newest page of a conversation from history the first time it's opened.
    fn ensure_loaded(&mut self, uuid: &str) {
        if self.conversations.contains_key(uuid) {
            return;
        }
        let conversation = self
            .shared
            .history
            .get()
            .and_then(|h| h.load_page(&self.shared, uuid, None).ok())
            .map(|page| Conversation {
                oldest: page.oldest,
                more: page.more,
            })
            .unwrap_or_default();
        self.conversations.insert(uuid.to_string(), conversation);
    }

    /// Load history back to `created`, so an item from then is in the timeline.
    fn load_until(&mut self, uuid: &str, created: DateTime<Local>) {
        self.ensure_loaded(uuid);
        while let Some(c) = self.conversations.get(uuid) {
            if !c.more || c.oldest.is_none_or(|oldest| oldest <= created) {
                break;
            }
            let before = c.oldest;
            self.show_earlier(uuid);
            if self.conversations.get(uuid).and_then(|c| c.oldest) == before {
                break; // nothing more could be loaded
            }
        }
    }

    /// Load the page of history before the oldest item shown.
    fn show_earlier(&mut self, uuid: &str) {
        let oldest = self.conversations.get(uuid).and_then(|c| c.oldest);
        if let Some(h) = self.shared.history.get()
            && let Ok(page) = h.load_page(&self.shared, uuid, oldest)
            && let Some(c) = self.conversations.get_mut(uuid)
        {
            c.oldest = page.oldest.or(c.oldest);
            c.more = page.more;
        }
    }

    /// Open Settings on its first page with the current values.
    fn open_settings(&mut self) {
        // Firewall rules may have changed outside LANShare since the last look.
        self.firewall.refresh();
        let draft = SettingsDraft::from_config(&self.shared.config(), autostart::is_enabled());
        let s = self.store();
        s.set_settings_tab(0);
        s.set_s_name(draft.name.clone().into());
        s.set_s_dir(draft.dir.clone().into());
        s.set_s_keep(
            KeepHistory::ALL
                .iter()
                .position(|k| *k == draft.keep_history)
                .unwrap_or(0) as i32,
        );
        s.set_s_autostart(draft.autostart);
        s.set_s_ask(draft.ask_before_receiving);
        s.set_s_ask_unverified(draft.ask_unverified);
        s.set_s_sound(draft.sound);
        s.set_s_overwrite(draft.overwrite);
        s.set_s_visible(match draft.visible_to {
            Visibility::Everyone => 0,
            Visibility::Contacts => 1,
        });
        s.set_s_discovery_port(draft.discovery_port as i32);
        s.set_s_transfer_port(draft.transfer_port as i32);
        s.set_s_announce(draft.announce_interval as i32);
        s.set_s_offline(draft.offline_after as i32);
        s.set_s_appearance(appearance_index(draft.appearance));
        s.set_s_accent(
            Accent::ALL
                .iter()
                .position(|a| *a == draft.accent)
                .unwrap_or(0) as i32,
        );
        s.set_device_id(lock(&self.shared.config).uuid.clone().into());
        s.set_has_settings_folder(settings_folder().is_some());
        s.set_has_logs(lanshare::logging::dir().is_some());
        self.settings = Some(SettingsWindow {
            draft,
            sound_test: SoundTest::default(),
        });
    }

    /// The draft as edited in the window.
    pub fn settings_draft(&self) -> Option<SettingsDraft> {
        let window = self.settings.as_ref()?;
        let s = self.store();
        let d = &window.draft;
        Some(SettingsDraft {
            name: s.get_s_name().to_string(),
            dir: s.get_s_dir().to_string(),
            appearance: appearance_of(s.get_s_appearance()),
            accent: Accent::ALL
                .get(s.get_s_accent() as usize)
                .copied()
                .unwrap_or(d.accent),
            discovery_port: s.get_s_discovery_port().clamp(1024, 65535) as u16,
            transfer_port: s.get_s_transfer_port().clamp(1024, 65535) as u16,
            announce_interval: s.get_s_announce().clamp(1, 60) as u64,
            offline_after: s.get_s_offline().clamp(2, 600) as u64,
            autostart: s.get_s_autostart(),
            ask_before_receiving: s.get_s_ask(),
            ask_unverified: s.get_s_ask_unverified(),
            visible_to: if s.get_s_visible() == 1 {
                Visibility::Contacts
            } else {
                Visibility::Everyone
            },
            sound: s.get_s_sound(),
            overwrite: s.get_s_overwrite(),
            keep_history: KeepHistory::ALL
                .get(s.get_s_keep() as usize)
                .copied()
                .unwrap_or(d.keep_history),
        })
    }

    /// Store the edited values and close Settings. Everything takes effect
    /// immediately; a port that can't be used shows a warning.
    fn save_settings(&mut self) {
        let Some(draft) = self.settings_draft() else {
            return;
        };
        self.settings = None;
        let mut config = lock(&self.shared.config);
        draft.apply_to(&mut config);
        config.save();
        let _ = std::fs::create_dir_all(&config.download_dir);
        drop(config);
        lanshare::apply_ports(&self.shared);
        if draft.autostart != autostart::is_enabled() && autostart::set(draft.autostart).is_err() {
            self.show_toast("Couldn't change “Start when I sign in”");
        }
    }

    /// Shared folders.
    fn act_cowork(&mut self, kind: &str, a: &str, b: &str) -> Option<Picker> {
        let engine = self.shared.cowork.get().cloned()?;
        match kind {
            "share-folder" => {
                let c = self.contact(a)?;
                if let Some(why) = c.cannot_pair() {
                    self.show_toast(why);
                    return None;
                }
                if c.trust != DeviceTrust::Contact {
                    // Folders are only shared with contacts.
                    let name = c.name.clone();
                    if c.trust == DeviceTrust::Changed {
                        self.show_toast(format!("Confirm {name} again first"));
                    } else if c.request.is_some() {
                        self.show_toast(format!(
                            "Waiting for {name} to accept your contact request"
                        ));
                    } else {
                        self.add_contact(&c);
                        self.show_toast(format!(
                            "Sent {name} a contact request. Share the folder once it's accepted."
                        ));
                    }
                    return None;
                }
                return Some(Picker::Share {
                    uuid: c.uuid,
                    name: c.name,
                });
            }
            "open-panel" => {
                self.search = None;
                self.cowork.refresh();
                self.cowork.panel = Some(a.to_string());
            }
            "close-panel" => self.cowork.panel = None,
            "accept-folder" => {
                let found = engine.all_requests().into_iter().find(|(_, r)| r.id == a);
                if let Some((peer, request)) = found {
                    self.cowork.accept = Some(AcceptDialog {
                        path: engine.default_path(&request.name),
                        folder: request.name,
                        from: engine.peer_name(&peer),
                        id: a.to_string(),
                    });
                }
            }
            "pick-accept-path" => {
                let folder = self.cowork.accept.as_ref()?.folder.clone();
                return Some(Picker::AcceptPath { folder });
            }
            "confirm-accept" => {
                if let Some(dialog) = self.cowork.accept.take()
                    && let Err(e) = engine.accept(&dialog.id, &dialog.path)
                {
                    self.show_toast(e);
                }
            }
            "cancel-accept" => self.cowork.accept = None,
            "decline-folder" | "cancel-offer" => engine.stop(a),
            "ask-stop" => {
                if let Some(f) = engine.folder(a) {
                    self.cowork.stop = Some((f.id.clone(), f.name.clone()));
                }
            }
            "confirm-stop" => {
                if let Some((id, _)) = self.cowork.stop.take() {
                    engine.stop(&id);
                    if self.cowork.panel.as_deref() == Some(id.as_str()) {
                        self.cowork.panel = None;
                    }
                }
            }
            "cancel-stop" => self.cowork.stop = None,
            "unlock" => {
                if let Some(f) = engine.folder(a) {
                    f.unlock();
                }
            }
            "approve-deletes" => {
                if let Some(f) = engine.folder(a) {
                    f.approve_deletes();
                }
            }
            "keep-files" => {
                if let Some(f) = engine.folder(a) {
                    f.decline_deletes();
                }
            }
            "restore" => {
                if let (Some(f), Ok(v)) = (engine.folder(a), b.parse::<i64>()) {
                    f.restore(v);
                    self.cowork.refresh();
                }
            }
            "open-version" => {
                if let Ok(v) = b.parse::<i64>()
                    && let Some(path) = engine.folder(a).and_then(|f| f.version_path(v))
                {
                    util::open(&path);
                }
            }
            "open-panel-folder" => {
                if let Some(f) = engine.folder(a) {
                    util::open(&f.path);
                }
            }
            // A file or folder clicked in the panel's list: `b` is its path
            // inside the shared folder, checked like any path from the other PC.
            "open-panel-file" => {
                if let Some(f) = engine.folder(a)
                    && let Ok(path) = lanshare::cowork::paths::resolve(&f.path, b)
                    && path.exists()
                {
                    util::open(&path);
                }
            }
            _ => log::warn!("unknown UI action {kind}"),
        }
        None
    }

    /// Short messages from the engine (a request was declined...) as toasts.
    pub fn take_notices(&mut self) {
        let toasts = std::mem::take(&mut *lock(&self.shared.toasts));
        if !toasts.is_empty() {
            self.show_toast(toasts.join("\n"));
        }
        if let Some(engine) = self.shared.cowork.get().cloned() {
            let notices = engine.take_notices();
            if !notices.is_empty() {
                self.show_toast(notices.join("\n"));
            }
        }
        if let Some(text) = self.firewall.take_outcome() {
            self.show_toast(text);
        }
    }

    /// Something visible is moving: a transfer, a message on its way, a
    /// spinner or a fading highlight.
    pub fn is_busy(&self) -> bool {
        lock(&self.shared.transfers)
            .iter()
            .any(|t| !t.status().is_finished())
            || lock(&self.shared.messages)
                .iter()
                .any(|m| m.delivery() == Delivery::Sending)
            || self.jump.is_some()
    }

    /// The model rows of Send to many's attachment list.
    pub fn many_files_rows(&self) -> Vec<ManyFile> {
        let Some(many) = &self.many else {
            return Vec::new();
        };
        many.paths
            .iter()
            .map(|path| ManyFile {
                icon: if path.is_dir() {
                    super::icons::FOLDER
                } else {
                    super::icons::FILE
                }
                .into(),
                name: path
                    .file_name()
                    .map_or_else(
                        || path.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    )
                    .into(),
            })
            .collect()
    }
}

/// The folder with LANShare's settings, if it is known.
fn settings_folder() -> Option<PathBuf> {
    lanshare::config::data_file("config", "json").and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

pub fn appearance_index(a: Appearance) -> i32 {
    match a {
        Appearance::System => 0,
        Appearance::Light => 1,
        Appearance::Dark => 2,
    }
}

pub fn appearance_of(i: i32) -> Appearance {
    match i {
        1 => Appearance::Light,
        2 => Appearance::Dark,
        _ => Appearance::System,
    }
}

/// Make `model` hold `rows`, changing only the rows that differ, so the
/// window redraws only what changed.
pub fn sync<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let old = model.row_count();
    for (i, row) in rows.iter().enumerate() {
        if i < old {
            if model.row_data(i).as_ref() != Some(row) {
                model.set_row_data(i, row.clone());
            }
        } else {
            model.push(row.clone());
        }
    }
    for i in (rows.len()..old).rev() {
        model.remove(i);
    }
}
