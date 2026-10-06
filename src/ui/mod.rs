//! Chat-style UI: devices on the left, one bubble per transfer on the right.

mod chat;
mod composer;
mod contacts;
mod overlays;
mod settings;
mod sidebar;
mod style;
#[cfg(test)]
mod tests;
mod welcome;
mod widgets;
mod window_icon;

use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use egui::{self, Frame};
use lanshare::config::Appearance;
use lanshare::model::{Delivery, Direction, Message, Shared, Status, Transfer, lock};
use lanshare::send;
use lanshare::{autostart, discovery, taskbar, util};

use chat::{Conversation, Rate, UnreadMarker};
use contacts::Contact;
use overlays::drop_overlay;
use settings::{FirewallCheck, FirewallStatus, SettingsDraft, SettingsTab};
use style::setup_style;
pub use window_icon::window_icon;

/// The device list opens at its narrowest width; it can be dragged wider.
const SIDEBAR_MIN: f32 = 260.0;

enum Action {
    Select(String),
    OpenSettings,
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
}

pub struct App {
    shared: Arc<Shared>,
    selected: Option<String>,
    rates: HashMap<String, Rate>,
    settings: Option<SettingsDraft>,
    filter: String,
    toast: Option<(String, Instant)>,
    local_ips: Vec<Ipv4Addr>,
    local_ips_at: Instant,
    /// Light/dark choice currently pushed into egui.
    applied: Option<Appearance>,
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
    /// Items created before this are from history and never trigger alerts.
    started: DateTime<Local>,
    /// Where the "N unread messages" divider goes in the open conversation.
    unread_marker: Option<UnreadMarker>,
    firewall: Arc<Mutex<FirewallCheck>>,
}

impl App {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            selected: None,
            rates: HashMap::new(),
            settings: None,
            filter: String::new(),
            toast: None,
            local_ips: discovery::local_ips(),
            local_ips_at: Instant::now(),
            applied: None,
            alerted: HashSet::new(),
            styled: false,
            drafts: HashMap::new(),
            conversations: HashMap::new(),
            confirm_clear: None,
            started: Local::now(),
            unread_marker: None,
            firewall: Arc::default(),
        }
    }

    fn show_toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    fn send_to(&mut self, c: &Contact, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if !c.online {
            self.show_toast(format!("{} is offline", c.name));
            return;
        }
        send::send(&self.shared, c.target(), paths);
    }

    fn apply(&mut self, actions: Vec<Action>, contacts: &[Contact]) {
        let selected = self
            .selected
            .as_ref()
            .and_then(|id| contacts.iter().find(|c| &c.uuid == id))
            .cloned();
        for action in actions {
            match action {
                Action::Select(id) => self.selected = Some(id),
                Action::OpenSettings => {
                    let c = self.shared.config();
                    // Rules may have changed outside LANShare since the last look.
                    let mut fw = lock(&self.firewall);
                    if fw.status != FirewallStatus::Applying {
                        fw.ports = None;
                    }
                    drop(fw);
                    self.settings = Some(SettingsDraft {
                        tab: SettingsTab::General,
                        name: c.name,
                        dir: c.download_dir.display().to_string(),
                        appearance: c.appearance,
                        discovery_port: c.discovery_port,
                        transfer_port: c.transfer_port,
                        announce_interval: c.announce_interval,
                        offline_after: c.offline_after,
                        autostart: autostart::is_enabled(),
                        ask_before_receiving: c.ask_before_receiving,
                        overwrite: c.overwrite,
                        keep_history: c.keep_history,
                    });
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
                        self.send_to(&c.clone(), t.sources.clone());
                    }
                }
                Action::Open(p) => util::open(&p),
                Action::Reveal(p) => util::reveal(&p),
                Action::SendText(text) => match &selected {
                    Some(c) if c.online => {
                        send::send_text(&self.shared, c.target(), text);
                    }
                    Some(c) => self.show_toast(format!("{} is offline", c.name)),
                    None => {}
                },
                Action::RetryMessage(m) => match contacts.iter().find(|c| c.uuid == m.peer_uuid) {
                    Some(c) if c.online => send::deliver(&self.shared, m, c.target()),
                    Some(c) => self.show_toast(format!("{} is offline", c.name)),
                    None => {}
                },
                Action::ShowEarlier(uuid) => {
                    let oldest = self.conversations.get(&uuid).and_then(|c| c.oldest);
                    if let Some(h) = self.shared.history.get()
                        && let Ok(page) = h.load_page(&self.shared, &uuid, oldest)
                        && let Some(c) = self.conversations.get_mut(&uuid)
                    {
                        c.oldest = page.oldest.or(c.oldest);
                        c.more = page.more;
                    }
                }
                Action::AskClear(uuid, name) => self.confirm_clear = Some((uuid, name)),
            }
        }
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
            taskbar::flash();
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
                taskbar::flash();
            }
        }
    }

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

impl App {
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
        let appearance = match &self.settings {
            Some(d) => d.appearance,
            None => self.shared.config().appearance,
        };
        if self.applied != Some(appearance) {
            style::apply(&ctx, appearance);
            self.applied = Some(appearance);
        }
        let pal = style::palette(ui.visuals().dark_mode);
        let contacts = self.contacts();
        let mut actions = Vec::new();

        self.handle_dropped_files(&ctx, &contacts);
        self.alert_requests(&ctx);

        egui::Panel::left("contacts")
            .resizable(true)
            .default_size(SIDEBAR_MIN)
            .size_range(SIDEBAR_MIN..=480.0)
            .frame(Frame::new().fill(pal.side))
            .show_inside(ui, |ui| self.sidebar(ui, &pal, &contacts, &mut actions));
        egui::CentralPanel::default()
            .frame(Frame::new().fill(pal.chat))
            .show_inside(ui, |ui| self.chat(ui, &pal, &contacts, &mut actions));

        self.settings_modal(&ctx, &pal);
        let target = self
            .selected
            .as_ref()
            .and_then(|id| contacts.iter().find(|c| &c.uuid == id));
        drop_overlay(&ctx, &pal, target);
        let outcome = lock(&self.firewall).outcome.take();
        if let Some(text) = outcome {
            self.show_toast(text);
        }
        self.paint_toast(&ctx);
        self.apply(actions, &contacts);

        self.clear_modal(&ctx, &pal);
        let busy = lock(&self.shared.transfers)
            .iter()
            .any(|t| !t.status().is_finished())
            || lock(&self.shared.messages)
                .iter()
                .any(|m| m.delivery() == Delivery::Sending);
        ctx.request_repaint_after(Duration::from_millis(if busy { 100 } else { 1000 }));
    }
}
