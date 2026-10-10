//! Chat-style UI: devices on the left, the conversation with one of them on
//! the right.
//!
//! Each part of the window lives in its own module and only draws: it reads
//! the shared state and reports what the user did as [`Action`]s. After the
//! frame is drawn, [`App::apply`] carries them out. Widget state (text being
//! typed, the Settings draft, caches) is the only thing changed while drawing.

mod chat;
mod composer;
mod contacts;
mod cowork;
mod everyone;
mod overlays;
mod pairing;
mod settings;
mod sidebar;
mod style;
#[cfg(test)]
mod tests;
mod update;
mod welcome;
mod widgets;

use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use egui::{self, Frame};
use lanshare::config::{Accent, Appearance};
use lanshare::model::{Delivery, Direction, Message, Shared, Status, Transfer, lock};
use lanshare::secure::{Pairing, PairingState};
use lanshare::send;
use lanshare::{discovery, util, window};

use chat::{ChatSearch, Conversation, Jump, Rates, UnreadMarker};
use contacts::{Contact, contacts};
use cowork::{CoworkAction, CoworkUi, accept_modal, stop_modal};
use overlays::{DeleteRequest, DeleteTarget, clear_modal, delete_modal, drop_overlay, quit_modal};
use pairing::{pairing_modal, remove_contact_modal};
use settings::{FirewallCheck, SettingsWindow};
use style::setup_style;

/// The device list opens at its narrowest width; it can be dragged wider.
const SIDEBAR_MIN: f32 = 260.0;

/// Something the user did while a frame was drawn; [`App::apply`] carries it out.
enum Action {
    Select(String),
    PickFiles,
    PickFolder,
    Cancel(Arc<Transfer>),
    Retry(Arc<Transfer>),
    /// Answer to an incoming request.
    Decide(Arc<Transfer>, bool),
    Open(PathBuf),
    Reveal(PathBuf),
    SendText(String),
    RetryMessage(Arc<Message>),
    ShowEarlier(String),
    /// Ask before clearing a conversation (device id, name).
    AskClear(String, String),
    /// Search the open conversation.
    OpenSearch,
    CloseSearch,
    /// Show a search result in its conversation.
    JumpTo {
        uuid: String,
        id: String,
        created: DateTime<Local>,
    },
    ClearConversation(String),
    CancelClear,
    OpenSettings,
    SaveSettings,
    CloseSettings,
    /// Replace the firewall rules for these (discovery, transfer) ports.
    AllowFirewall((u16, u16)),
    /// Play the sound for new items now (Settings).
    TestSound,
    /// Choose an installer and publish it (Settings → Updates).
    PublishUpdate,
    /// Install the update that is ready (the update screen).
    InstallUpdate,
    /// Send to everyone (update master only): open or close its dialog,
    /// send its message, or pick files or a folder for it.
    OpenEveryone,
    CloseEveryone,
    EveryoneText(String),
    EveryoneFiles,
    EveryoneFolder,
    /// Confirm a device's changed key with a number.
    Pair(String),
    /// Send a device a contact request.
    AddContact(String),
    /// Accept or decline a device's contact request.
    AnswerContact(String, bool),
    /// Take back the contact request sent to a device.
    WithdrawContact(String),
    /// Ask before removing a contact (device id, name).
    AskRemoveContact(String, String),
    ConfirmRemoveContact,
    CancelRemoveContact,
    /// Quit LANShare (asks first while transfers run).
    Quit,
    ConfirmQuit,
    CancelQuit,
    /// Let everyone find this hidden PC for a while, or stop that.
    LetPeopleFind,
    StopFindable,
    /// The person here typed the number the other PC shows.
    SubmitNumber(Arc<Pairing>, u32),
    /// Close the trust dialog (on the PC asked: decline).
    ClosePairing(Arc<Pairing>),
    /// Something about the shared folders.
    Cowork(CoworkAction),
    /// Change the text of a message already sent.
    EditMessage(Arc<Message>),
    /// Send the edited text.
    SaveEdit(String),
    CancelEdit,
    /// Ask before deleting a message or file: on both PCs ("for
    /// everyone", `true`) or on this one only ("for me").
    DeleteMessage(Arc<Message>, bool),
    DeleteTransfer(Arc<Transfer>, bool),
    ConfirmDelete,
    CancelDelete,
}

pub struct App {
    shared: Arc<Shared>,
    selected: Option<String>,
    rates: Rates,
    settings: Option<SettingsWindow>,
    filter: String,
    toast: Option<(String, Instant)>,
    local_ips: Vec<Ipv4Addr>,
    local_ips_at: Instant,
    /// Light/dark choice and accent currently pushed into egui.
    applied: Option<(Appearance, Accent)>,
    /// Windows' own light/dark setting, looked at every few seconds.
    system_dark: (Instant, bool),
    /// Incoming requests the user has already been alerted about.
    alerted: HashSet<String>,
    /// Fonts and style are installed (they apply from the following frame).
    styled: bool,
    /// Unsent text per conversation.
    drafts: HashMap<String, String>,
    /// Loaded part of each opened conversation.
    conversations: HashMap<String, Conversation>,
    /// Conversation waiting for "Clear" to be confirmed (device id, name).
    confirm_clear: Option<(String, String)>,
    /// What is waiting for "Delete" to be confirmed.
    confirm_delete: Option<DeleteRequest>,
    /// Contact waiting for "Remove" to be confirmed (device id, name).
    confirm_remove: Option<(String, String)>,
    /// Quitting waits for a yes: this many transfers are running.
    confirm_quit: Option<usize>,
    /// Items created before this are from history and never trigger alerts.
    started: DateTime<Local>,
    /// Where the "N unread messages" divider goes in the open conversation.
    unread_marker: Option<UnreadMarker>,
    firewall: FirewallCheck,
    /// The search panel, while open.
    search: Option<ChatSearch>,
    /// A search result being scrolled to and highlighted.
    jump: Option<Jump>,
    /// Shared folders: the open panel and their dialogs.
    cowork: CoworkUi,
    /// The message being edited (device id, message id) and its new text.
    editing: Option<(String, String)>,
    edit_text: String,
    /// The Send to everyone dialog, while open, with the message typed in it.
    everyone: Option<String>,
}

impl App {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            selected: None,
            rates: Rates::default(),
            settings: None,
            filter: String::new(),
            toast: None,
            local_ips: discovery::local_ips(),
            local_ips_at: Instant::now(),
            applied: None,
            system_dark: (Instant::now(), style::system_is_dark()),
            alerted: HashSet::new(),
            styled: false,
            drafts: HashMap::new(),
            conversations: HashMap::new(),
            confirm_clear: None,
            confirm_remove: None,
            confirm_quit: None,
            confirm_delete: None,
            started: Local::now(),
            unread_marker: None,
            firewall: FirewallCheck::default(),
            search: None,
            jump: None,
            cowork: CoworkUi::default(),
            editing: None,
            edit_text: String::new(),
            everyone: None,
        }
    }

    /// Draw one frame of the whole window.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if !self.styled {
            // The icon fonts aren't usable until the next frame; draw nothing this once.
            setup_style(&ctx);
            self.styled = true;
            ctx.request_repaint();
            return;
        }
        // While Settings is open its draft is previewed live.
        let (appearance, accent) = match &self.settings {
            Some(window) => (window.draft.appearance, window.draft.accent),
            None => {
                let config = lock(&self.shared.config);
                (config.appearance, config.accent)
            }
        };
        // "System" follows Windows, which is looked at now and then.
        let appearance = if appearance == Appearance::System {
            if self.system_dark.0.elapsed() > Duration::from_secs(3) {
                self.system_dark = (Instant::now(), style::system_is_dark());
            }
            if self.system_dark.1 {
                Appearance::Dark
            } else {
                Appearance::Light
            }
        } else {
            appearance
        };
        if self.applied != Some((appearance, accent)) {
            style::apply(&ctx, appearance, accent);
            self.applied = Some((appearance, accent));
        }
        let pal = style::palette(ui.visuals().dark_mode, accent);

        // An update waiting to be installed takes the whole window.
        if let Some(package) = self.shared.updater.ready() {
            let install = self.shared.updater.install_state();
            let mut actions = Vec::new();
            egui::CentralPanel::default()
                .frame(Frame::new().fill(pal.chat))
                .show_inside(ui, |ui| {
                    update::update_screen(
                        ui,
                        &package.release.version,
                        &install,
                        &pal,
                        &mut actions,
                    )
                });
            if !actions.is_empty() {
                self.apply(actions, &[], &ctx);
                ctx.request_repaint();
            }
            return;
        }

        // A clicked notification asks for its conversation.
        if let Some(uuid) = lock(&self.shared.open_conversation).take() {
            self.selected = Some(uuid);
        }
        self.alert_requests(&ctx);
        if let Some(uuid) = self.selected.clone() {
            self.open_conversation(&uuid);
        }
        let contacts = contacts(&self.shared);
        self.handle_dropped_files(&ctx, &contacts);

        let mut actions = Vec::new();
        egui::Panel::left("contacts")
            .resizable(true)
            .default_size(SIDEBAR_MIN)
            .size_range(SIDEBAR_MIN..=480.0)
            .frame(Frame::new().fill(pal.side))
            .show_inside(ui, |ui| self.sidebar(ui, &pal, &contacts, &mut actions));
        egui::CentralPanel::default()
            .frame(Frame::new().fill(pal.chat))
            .show_inside(ui, |ui| self.chat(ui, &pal, &contacts, &mut actions));

        self.settings_modal(&ctx, &pal, &mut actions);
        if let Some(text) = &mut self.everyone {
            let devices = lanshare::send::everyone(&self.shared);
            let offline = devices.iter().filter(|(_, ready)| !ready).count();
            everyone::everyone_modal(&ctx, text, devices.len(), offline, &pal, &mut actions);
        }
        if let Some(request) = &mut self.confirm_delete {
            let peer = match &request.target {
                DeleteTarget::Message(m) => &m.peer_uuid,
                DeleteTarget::Transfer(t) => &t.peer_uuid,
            };
            let name = contacts
                .iter()
                .find(|c| &c.uuid == peer)
                .map_or("the other PC", |c| c.name.as_str());
            delete_modal(&ctx, request, name, &pal, &mut actions);
        }
        if let Some((uuid, name)) = &self.confirm_clear {
            clear_modal(&ctx, uuid, name, &pal, &mut actions);
        }
        if let Some((uuid, name)) = &self.confirm_remove {
            let folders = self
                .cowork_engine()
                .map_or(0, |e| e.folders_with(uuid).len());
            remove_contact_modal(&ctx, name, folders, &pal, &mut actions);
        }
        if let Some(p) = self.shown_pairing() {
            pairing_modal(&ctx, &p, &pal, &mut actions);
        }
        if let Some(running) = self.confirm_quit {
            quit_modal(&ctx, running, &pal, &mut actions);
        }
        if let Some(dialog) = &self.cowork.accept {
            accept_modal(&ctx, dialog, &pal, &mut actions);
        }
        if let Some((id, name)) = &self.cowork.stop {
            stop_modal(&ctx, id, name, &pal, &mut actions);
        }
        self.show_cowork_notices();
        let target = self
            .selected
            .as_ref()
            .and_then(|id| contacts.iter().find(|c| &c.uuid == id));
        drop_overlay(&ctx, &pal, target);
        if let Some(text) = self.firewall.take_outcome() {
            self.show_toast(text);
        }
        self.paint_toast(&ctx);

        if !actions.is_empty() {
            self.apply(actions, &contacts, &ctx);
            // Show the result now, not at the next timed repaint.
            ctx.request_repaint();
        }
        let busy = lock(&self.shared.transfers).iter().any(|t| {
            let status = t.status();
            !status.is_finished() && status != Status::Waiting
        }) || lock(&self.shared.messages)
            .iter()
            .any(|m| m.delivery() == Delivery::Sending);
        ctx.request_repaint_after(Duration::from_millis(if busy { 100 } else { 1000 }));
    }

    fn apply(&mut self, actions: Vec<Action>, contacts: &[Contact], ctx: &egui::Context) {
        let selected = self
            .selected
            .as_ref()
            .and_then(|id| contacts.iter().find(|c| &c.uuid == id))
            .cloned();
        for action in actions {
            match action {
                Action::Select(id) => {
                    // Search belongs to one conversation.
                    if self.search.as_ref().is_some_and(|s| s.uuid != id) {
                        self.search = None;
                    }
                    self.selected = Some(id);
                }
                Action::PickFiles | Action::PickFolder => {
                    let Some(c) = &selected else { continue };
                    let dialog = rfd::FileDialog::new().set_title(format!("Send to {}", c.name));
                    let picked = match action {
                        Action::PickFiles => dialog.pick_files(),
                        _ => dialog.pick_folders(),
                    };
                    if let Some(paths) = picked {
                        self.send_to(c, paths);
                    }
                }
                Action::Cancel(t) => t.cancel(),
                Action::Decide(t, accept) => t.decide(accept),
                Action::Retry(t) => {
                    if let Some(c) = contacts.iter().find(|c| c.uuid == t.peer_uuid) {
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
                Action::Open(p) => util::open(&p),
                Action::Reveal(p) => util::reveal(&p),
                Action::SendText(text) => {
                    if let Some(c) = &selected {
                        match c.cannot_send() {
                            None => {
                                send::send_text(&self.shared, c.target(), text);
                            }
                            Some(why) => self.show_toast(why),
                        }
                    }
                }
                Action::RetryMessage(m) => {
                    if let Some(c) = contacts.iter().find(|c| c.uuid == m.peer_uuid) {
                        match c.cannot_send() {
                            None => send::deliver(&self.shared, m, c.target()),
                            Some(why) => self.show_toast(why),
                        }
                    }
                }
                Action::ShowEarlier(uuid) => self.show_earlier(&uuid),
                Action::AskClear(uuid, name) => self.confirm_clear = Some((uuid, name)),
                Action::OpenSearch => match (&mut self.search, &self.selected) {
                    (Some(search), Some(uuid)) if &search.uuid == uuid => search.focus(),
                    (_, Some(uuid)) => self.search = Some(ChatSearch::new(uuid.clone())),
                    _ => {}
                },
                Action::CloseSearch => self.search = None,
                Action::Cowork(action) => self.apply_cowork(action, contacts),
                Action::EditMessage(m) => {
                    if let Some(c) = contacts.iter().find(|c| c.uuid == m.peer_uuid) {
                        match c.cannot_send() {
                            None => {
                                self.edit_text = m.text();
                                self.editing = Some((m.peer_uuid.clone(), m.id.clone()));
                            }
                            Some(why) => self.show_toast(why),
                        }
                    }
                }
                Action::CancelEdit => self.editing = None,
                Action::SaveEdit(text) => {
                    if let Some((uuid, id)) = self.editing.take()
                        && let Some(c) = contacts.iter().find(|c| c.uuid == uuid)
                    {
                        let unchanged = lock(&self.shared.messages)
                            .iter()
                            .any(|m| m.id == id && m.text() == text);
                        match c.cannot_send() {
                            _ if unchanged => {}
                            None => send::change(
                                &self.shared,
                                c.target(),
                                lanshare::proto::Change::EditMessage { id, text },
                            ),
                            Some(why) => self.show_toast(why),
                        }
                    }
                }
                Action::DeleteMessage(m, everyone) => {
                    self.confirm_delete =
                        Some(DeleteRequest::new(DeleteTarget::Message(m), everyone))
                }
                Action::DeleteTransfer(t, everyone) => {
                    self.confirm_delete =
                        Some(DeleteRequest::new(DeleteTarget::Transfer(t), everyone))
                }
                Action::CancelDelete => self.confirm_delete = None,
                Action::ConfirmDelete => {
                    let Some(request) = self.confirm_delete.take() else {
                        continue;
                    };
                    // Delete for me: this PC only, nothing to ask the other one.
                    if !request.everyone {
                        match &request.target {
                            DeleteTarget::Message(m) => self.shared.forget_message(&m.id),
                            DeleteTarget::Transfer(t) => {
                                let deleted =
                                    self.shared.forget_transfer(&t.id, request.delete_file);
                                if let Err(why) = deleted {
                                    self.show_toast(why);
                                }
                            }
                        }
                        continue;
                    }
                    let (peer, change) = match request.target {
                        DeleteTarget::Message(m) => (
                            m.peer_uuid.clone(),
                            lanshare::proto::Change::DeleteMessage { id: m.id.clone() },
                        ),
                        DeleteTarget::Transfer(t) => (
                            t.peer_uuid.clone(),
                            lanshare::proto::Change::DeleteTransfer { id: t.id.clone() },
                        ),
                    };
                    if let Some(c) = contacts.iter().find(|c| c.uuid == peer) {
                        match c.cannot_send() {
                            None => send::change(&self.shared, c.target(), change),
                            Some(why) => self.show_toast(why),
                        }
                    }
                }
                Action::JumpTo { uuid, id, created } => {
                    self.load_until(&uuid, created);
                    self.jump = Some(Jump::new(uuid, id));
                }
                Action::ClearConversation(uuid) => {
                    self.shared.clear_conversation(&uuid);
                    self.conversations.insert(uuid, Conversation::default());
                    self.confirm_clear = None;
                }
                Action::CancelClear => self.confirm_clear = None,
                Action::OpenSettings => self.open_settings(),
                Action::SaveSettings => self.save_settings(),
                Action::CloseSettings => self.settings = None,
                Action::AllowFirewall(ports) => self.firewall.allow(ports, ctx),
                Action::PublishUpdate => self.publish_update(ctx),
                Action::InstallUpdate => lanshare::update::install(&self.shared),
                Action::OpenEveryone => self.everyone = Some(String::new()),
                Action::CloseEveryone => self.everyone = None,
                Action::EveryoneText(text) => {
                    self.everyone = None;
                    let sent = lanshare::send::text_to_everyone(&self.shared, text);
                    self.show_toast(everyone::sent_text(sent.sending, sent.waiting));
                }
                Action::EveryoneFiles | Action::EveryoneFolder => {
                    let dialog = rfd::FileDialog::new().set_title("Send to everyone");
                    let picked = match action {
                        Action::EveryoneFiles => dialog.pick_files(),
                        _ => dialog.pick_folders(),
                    };
                    if let Some(paths) = picked {
                        self.everyone = None;
                        let sent = lanshare::send::send_to_everyone(&self.shared, paths);
                        self.show_toast(everyone::sent_text(sent.sending, sent.waiting));
                    }
                }
                Action::TestSound => {
                    if let Some(window) = &self.settings {
                        window.sound_test.play(ctx);
                    }
                }
                Action::Pair(uuid) => {
                    let Some(c) = contacts.iter().find(|c| c.uuid == uuid) else {
                        continue;
                    };
                    match c.cannot_pair() {
                        None => {
                            send::pair(&self.shared, c.target());
                        }
                        Some(why) => self.show_toast(why),
                    }
                }
                Action::SubmitNumber(p, number) => p.submit(number),
                Action::ClosePairing(p) => p.close(),
                Action::AddContact(uuid) => {
                    if let Some(c) = contacts.iter().find(|c| c.uuid == uuid) {
                        self.add_contact(c);
                    }
                }
                Action::AnswerContact(uuid, accept) => {
                    if let Some(c) = contacts.iter().find(|c| c.uuid == uuid) {
                        send::answer_contact(&self.shared, c.target(), accept);
                    }
                }
                Action::WithdrawContact(uuid) => {
                    if let Some(c) = contacts.iter().find(|c| c.uuid == uuid) {
                        send::withdraw_contact(&self.shared, c.target());
                    }
                }
                Action::AskRemoveContact(uuid, name) => self.confirm_remove = Some((uuid, name)),
                Action::ConfirmRemoveContact => {
                    if let Some((uuid, name)) = self.confirm_remove.take() {
                        self.shared.remove_contact(&uuid);
                        self.show_toast(format!("{name} was removed from contacts"));
                    }
                }
                Action::CancelRemoveContact => self.confirm_remove = None,
                // Always asked: quitting by mistake stops files arriving.
                Action::Quit => self.confirm_quit = Some(self.shared.running_transfers()),
                Action::ConfirmQuit => {
                    self.confirm_quit = None;
                    window::quit();
                }
                Action::CancelQuit => self.confirm_quit = None,
                Action::LetPeopleFind => self.shared.let_people_find(),
                Action::StopFindable => self.shared.stop_findable(),
            }
        }
    }

    /// Send `c` a contact request, if it can get one now.
    pub(super) fn add_contact(&mut self, c: &Contact) {
        match c.cannot_pair() {
            None => send::ask_contact(&self.shared, c.target()),
            Some(why) => self.show_toast(why),
        }
    }

    fn show_toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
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
    }

    /// Flash the taskbar for new incoming requests (and open that conversation
    /// if nothing else is open), and for new messages while LANShare is in
    /// the background.
    fn alert_requests(&mut self, ctx: &egui::Context) {
        let pending: Vec<Arc<Transfer>> = lock(&self.shared.transfers)
            .iter()
            .filter(|t| t.status() == Status::Pending && !self.alerted.contains(&t.id))
            .cloned()
            .collect();
        for t in pending {
            self.alerted.insert(t.id.clone());
            window::flash();
            if self.selected.is_none() {
                self.selected = Some(t.peer_uuid.clone());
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
            if !ctx.input(|i| i.focused) {
                window::flash();
            }
        }
        // Another PC asks to work on a folder together.
        let requests = self
            .cowork_engine()
            .map(|e| e.all_requests())
            .unwrap_or_default();
        for (peer, request) in requests {
            if self.alerted.insert(request.id.clone()) {
                window::flash();
                self.selected = Some(peer);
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
                self.selected = Some(uuid);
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
            self.selected = Some(p.peer_uuid.clone());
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

    /// Files dropped on the window go to the selected device.
    fn handle_dropped_files(&mut self, ctx: &egui::Context, contacts: &[Contact]) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        match self
            .selected
            .as_ref()
            .and_then(|id| contacts.iter().find(|c| &c.uuid == id))
            .cloned()
        {
            Some(c) => self.send_to(&c, dropped),
            None => self.show_toast("Pick a device on the left first"),
        }
    }
}

impl egui_software_backend::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _backend: &mut egui_software_backend::SoftwareBackend) {
        self.show(ui);
    }
}
