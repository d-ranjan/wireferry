//! Chat-style UI: devices on the left, one bubble per transfer on the right.

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate};
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Galley, Id, Layout,
    Margin, RichText, ScrollArea, Sense, Shadow, Stroke, StrokeKind, TextEdit, Vec2, pos2, vec2,
};
use egui_phosphor::{fill, regular as icon};

use lanshare::config::{Appearance, KeepHistory};
use lanshare::model::{Delivery, Direction, Message, Shared, Snapshot, Status, Transfer, lock};
use lanshare::send::{self, Target};
use lanshare::{autostart, discovery, util};

use crate::theme::{self, Palette, hex};

/// The device list opens at its narrowest width; it can be dragged wider.
const SIDEBAR_MIN: f32 = 260.0;
const ONLINE: Color32 = hex(0x25d366);
const OFFLINE: Color32 = hex(0xe5534b);
const READ_TICKS: Color32 = hex(0x53bdeb);
const AVATAR_COLORS: [Color32; 8] = [
    hex(0x00a884),
    hex(0x53bdeb),
    hex(0xa5b337),
    hex(0xff7f66),
    hex(0x7f66ff),
    hex(0xffbc38),
    hex(0xe26ab6),
    hex(0x2a9d8f),
];
/// Font family of the filled Phosphor icons (file-type tiles, logo).
const FILL_FAMILY: &str = "phosphor-fill";

/// Global look: fonts (with the Phosphor icon font), text sizes and spacing.
/// New fonts only take effect from the next frame (see [`App::show`]).
fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Regular icons become part of the normal text font, so they can be used inline.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts.font_data.insert(
        FILL_FAMILY.into(),
        Arc::new(egui_phosphor::Variant::Fill.font_data()),
    );
    fonts.families.insert(
        FontFamily::Name(FILL_FAMILY.into()),
        vec![FILL_FAMILY.into(), "Ubuntu-Light".into()],
    );
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        use egui::TextStyle;
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.5));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.5));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(12.0));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(21.0));
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        style.visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.active.corner_radius = CornerRadius::same(8);
    });
}

fn fill_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FILL_FAMILY.into()))
}

/// A row in the device list: a discovered peer and its latest activity.
#[derive(Clone)]
struct Contact {
    uuid: String,
    name: String,
    online: bool,
    addrs: Vec<SocketAddr>,
    last: Option<Activity>,
    unread: usize,
}

impl Contact {
    fn target(&self) -> Target {
        Target {
            uuid: self.uuid.clone(),
            name: self.name.clone(),
            addrs: self.addrs.clone(),
        }
    }
}

/// One entry of a conversation: a transfer or a text message.
#[derive(Clone)]
enum Activity {
    Transfer(Arc<Transfer>),
    Message(Arc<Message>),
}

impl Activity {
    fn created(&self) -> DateTime<Local> {
        match self {
            Activity::Transfer(t) => t.created,
            Activity::Message(m) => m.created,
        }
    }
}

/// How much of a conversation's stored history is loaded.
struct Conversation {
    /// Creation time of the oldest loaded item from the database.
    oldest: Option<DateTime<Local>>,
    /// Older items remain in the database.
    more: bool,
}

/// Longest message the box accepts (characters; stays below the 64 KB wire limit).
const MAX_MESSAGE_CHARS: usize = 16_000;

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

struct Rate {
    at: Instant,
    bytes: u64,
    bps: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Receiving,
    Network,
    Appearance,
}

impl SettingsTab {
    const ALL: [SettingsTab; 4] = [
        Self::General,
        Self::Receiving,
        Self::Network,
        Self::Appearance,
    ];

    fn icon(self) -> &'static str {
        match self {
            Self::General => icon::SLIDERS_HORIZONTAL,
            Self::Receiving => icon::TRAY_ARROW_DOWN,
            Self::Network => icon::NETWORK,
            Self::Appearance => icon::PALETTE,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Receiving => "Receiving",
            Self::Network => "Network",
            Self::Appearance => "Appearance",
        }
    }

    fn blurb(self) -> &'static str {
        match self {
            Self::General => "Your device and where received files go.",
            Self::Receiving => "What happens when someone sends you files.",
            Self::Network => "How LANShare finds devices and receives files.",
            Self::Appearance => "Choose how LANShare looks.",
        }
    }
}

struct SettingsDraft {
    tab: SettingsTab,
    name: String,
    dir: String,
    appearance: Appearance,
    discovery_port: u16,
    transfer_port: u16,
    announce_interval: u64,
    offline_after: u64,
    autostart: bool,
    ask_before_receiving: bool,
    overwrite: bool,
    keep_history: KeepHistory,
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
        }
    }

    fn contacts(&self) -> Vec<Contact> {
        let timeout = self.shared.offline_after();
        let mut map: HashMap<String, Contact> = lock(&self.shared.peers)
            .values()
            .map(|p| {
                (
                    p.uuid.clone(),
                    Contact {
                        uuid: p.uuid.clone(),
                        name: p.name.clone(),
                        online: p.is_online(timeout),
                        addrs: p.addrs.clone(),
                        last: None,
                        unread: 0,
                    },
                )
            })
            .collect();
        let mut note = |uuid: &str, activity: Activity, unread: bool| {
            if let Some(c) = map.get_mut(uuid) {
                if c.last
                    .as_ref()
                    .is_none_or(|l| l.created() <= activity.created())
                {
                    c.last = Some(activity);
                }
                c.unread += unread as usize;
            }
        };
        for t in lock(&self.shared.transfers).iter() {
            note(&t.peer_uuid, Activity::Transfer(t.clone()), !t.is_seen());
        }
        for m in lock(&self.shared.messages).iter() {
            note(&m.peer_uuid, Activity::Message(m.clone()), !m.is_seen());
        }
        // Unread items still only in the history database.
        for (uuid, n) in lock(&self.shared.unread_stored).iter() {
            if let Some(c) = map.get_mut(uuid) {
                c.unread += n;
            }
        }
        // Like a chat app: most recent activity first, then everyone else online.
        let mut list: Vec<Contact> = map
            .into_values()
            .filter(|c| c.online || c.last.is_some())
            .collect();
        list.sort_by(|a, b| {
            let ta = a.last.as_ref().map(|t| t.created());
            let tb = b.last.as_ref().map(|t| t.created());
            tb.cmp(&ta)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        list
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

    /// Load the newest page of a conversation from history the first time it's opened.
    fn ensure_loaded(&mut self, uuid: &str) {
        if self.conversations.contains_key(uuid) {
            return;
        }
        let conversation = match self.shared.history.get() {
            Some(h) => match h.load_page(&self.shared, uuid, None) {
                Ok(page) => Conversation {
                    oldest: page.oldest,
                    more: page.more,
                },
                Err(_) => Conversation {
                    oldest: None,
                    more: false,
                },
            },
            None => Conversation {
                oldest: None,
                more: false,
            },
        };
        self.conversations.insert(uuid.to_string(), conversation);
    }

    /// Exponentially smoothed transfer rate in bytes/second.
    fn rate(&mut self, id: &str, done: u64) -> f64 {
        let now = Instant::now();
        let r = self.rates.entry(id.to_string()).or_insert(Rate {
            at: now,
            bytes: done,
            bps: 0.0,
        });
        let dt = now.duration_since(r.at).as_secs_f64();
        if dt >= 0.4 {
            let instant = done.saturating_sub(r.bytes) as f64 / dt;
            r.bps = if r.bps == 0.0 {
                instant
            } else {
                r.bps * 0.6 + instant * 0.4
            };
            r.at = now;
            r.bytes = done;
        }
        r.bps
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
            flash_taskbar();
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
                flash_taskbar();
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

    // ---------------------------------------------------------------- sidebar

    fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        contacts: &[Contact],
        actions: &mut Vec<Action>,
    ) {
        let config = self.shared.config();
        if self.local_ips_at.elapsed() > Duration::from_secs(10) {
            self.local_ips = discovery::local_ips();
            self.local_ips_at = Instant::now();
        }
        let port = self.shared.listen_port.load(Ordering::Relaxed);
        let (status_icon, status, status_color) = match (self.local_ips.is_empty(), port) {
            (_, 0) => (icon::WARNING_CIRCLE, "Can't receive files", pal.danger),
            (true, _) => (icon::WIFI_SLASH, "Not connected to a network", pal.danger),
            (false, _) => (icon::WIFI_HIGH, "Ready to share", pal.accent),
        };

        Frame::new()
            .fill(pal.header)
            .inner_margin(Margin {
                left: 14,
                right: 10,
                top: 12,
                bottom: 12,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    avatar(ui, 21.0, &config.name, &config.uuid, None, pal.header);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&config.name)
                                    .strong()
                                    .size(15.5)
                                    .color(pal.text),
                            )
                            .truncate(),
                        );
                        ui.label(
                            RichText::new(format!("{status_icon} {status}"))
                                .size(12.5)
                                .color(status_color),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::GEAR_SIX, "Settings", pal).clicked() {
                            actions.push(Action::OpenSettings);
                        }
                    });
                });
            });

        for warning in lock(&self.shared.warnings).values() {
            Frame::new()
                .fill(pal.danger.gamma_multiply(0.14))
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(icon::WARNING).size(15.0).color(pal.danger));
                        ui.add(
                            egui::Label::new(RichText::new(warning).size(12.5).color(pal.danger))
                                .wrap(),
                        );
                    });
                });
        }

        // Search field: a rounded pill with a magnifier.
        Frame::new()
            .inner_margin(Margin {
                left: 12,
                right: 12,
                top: 10,
                bottom: 6,
            })
            .show(ui, |ui| {
                Frame::new()
                    .fill(pal.header)
                    .corner_radius(18)
                    .inner_margin(Margin::symmetric(12, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(icon::MAGNIFYING_GLASS)
                                    .size(16.0)
                                    .color(pal.sub),
                            );
                            ui.add(
                                TextEdit::singleline(&mut self.filter)
                                    .hint_text("Search devices")
                                    .frame(Frame::NONE)
                                    .desired_width(f32::INFINITY),
                            );
                        });
                    });
            });

        let online = contacts.iter().filter(|c| c.online).count();
        Frame::new()
            .inner_margin(Margin {
                left: 16,
                right: 16,
                top: 6,
                bottom: 4,
            })
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!("DEVICES · {online} ONLINE"))
                        .size(11.0)
                        .color(pal.sub),
                );
            });

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let filter = self.filter.to_lowercase();
                let visible: Vec<&Contact> = contacts
                    .iter()
                    .filter(|c| filter.is_empty() || c.name.to_lowercase().contains(&filter))
                    .collect();
                for c in &visible {
                    let selected = self.selected.as_deref() == Some(c.uuid.as_str());
                    if contact_row(ui, c, selected, pal).clicked() {
                        actions.push(Action::Select(c.uuid.clone()));
                    }
                }
                if contacts.is_empty() {
                    ui.add_space(36.0);
                    // No spinner: devices appear on their own as they announce themselves.
                    empty_state(
                        ui,
                        icon::BROADCAST,
                        "No devices nearby",
                        "Open LANShare on another PC on the same network.",
                        pal,
                    );
                } else if visible.is_empty() {
                    ui.add_space(24.0);
                    empty_state(ui, icon::MAGNIFYING_GLASS, "No matching devices", "", pal);
                }
            });
    }

    // ------------------------------------------------------------------- chat

    fn chat(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        contacts: &[Contact],
        actions: &mut Vec<Action>,
    ) {
        let Some(c) = self
            .selected
            .as_ref()
            .and_then(|id| contacts.iter().find(|c| &c.uuid == id))
            .cloned()
        else {
            self.welcome(ui, pal, actions);
            return;
        };
        let download_dir = self.shared.config().download_dir;

        egui::Panel::top("chat_header")
            .frame(Frame::new().fill(pal.header).inner_margin(Margin {
                left: 16,
                right: 10,
                top: 12,
                bottom: 12,
            }))
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    avatar(ui, 21.0, &c.name, &c.uuid, Some(c.online), pal.header);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&c.name).strong().size(15.5).color(pal.text));
                        // The avatar's dot already shows the state in colour.
                        let status = if c.online { "online" } else { "offline" };
                        ui.label(RichText::new(status).size(12.5).color(pal.sub));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::TRASH, "Clear conversation", pal).clicked() {
                            actions.push(Action::AskClear(c.uuid.clone(), c.name.clone()));
                        }
                        if icon_button(ui, icon::FOLDER_OPEN, "Open received files", pal).clicked()
                        {
                            actions.push(Action::Open(download_dir.clone()));
                        }
                    });
                });
            });

        egui::Panel::bottom("composer")
            .frame(
                Frame::new()
                    .fill(pal.header)
                    .inner_margin(Margin::symmetric(16, 12)),
            )
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                let draft = self.drafts.entry(c.uuid.clone()).or_default();
                composer(ui, &c, draft, pal, actions);
            });

        self.ensure_loaded(&c.uuid);
        // Opening a conversation reads it (also what's only stored on disk).
        self.shared.mark_conversation_seen(&c.uuid);
        let mut timeline: Vec<Activity> = lock(&self.shared.transfers)
            .iter()
            .filter(|t| t.peer_uuid == c.uuid)
            .map(|t| Activity::Transfer(t.clone()))
            .collect();
        timeline.extend(
            lock(&self.shared.messages)
                .iter()
                .filter(|m| m.peer_uuid == c.uuid)
                .map(|m| Activity::Message(m.clone())),
        );
        timeline.sort_by_key(Activity::created);
        let more = self
            .conversations
            .get(&c.uuid)
            .is_some_and(|conv| conv.more);

        ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(16.0);
                if more {
                    ui.vertical_centered(|ui| {
                        if ui
                            .add(chip_button(
                                icon::CLOCK_COUNTER_CLOCKWISE,
                                "Show earlier messages",
                                pal.accent,
                            ))
                            .clicked()
                        {
                            actions.push(Action::ShowEarlier(c.uuid.clone()));
                        }
                    });
                    ui.add_space(12.0);
                }
                if timeline.is_empty() {
                    ui.add_space(40.0);
                    empty_state(
                        ui,
                        icon::PAPER_PLANE_TILT,
                        &format!("Say hello to {}", c.name),
                        "Type a message below, or drop files and folders anywhere in this window.",
                        pal,
                    );
                }
                let mut last_day: Option<NaiveDate> = None;
                for item in &timeline {
                    let day = item.created().date_naive();
                    if last_day != Some(day) {
                        chip(ui, &day_label(day), pal);
                        last_day = Some(day);
                    }
                    match item {
                        Activity::Transfer(t) => self.bubble(ui, t, &c, pal, actions),
                        Activity::Message(m) => message_bubble(ui, m, &c, pal, actions),
                    }
                }
                ui.add_space(16.0);
            });
    }

    fn welcome(&self, ui: &mut egui::Ui, pal: &Palette, actions: &mut Vec<Action>) {
        let config = self.shared.config();
        let steps = [
            (
                icon::CURSOR_CLICK,
                "Pick a device",
                "Nearby PCs running LANShare appear on the left.",
            ),
            (
                icon::UPLOAD_SIMPLE,
                "Drop your files",
                "Drag files or folders into the window, or use Send.",
            ),
            (
                icon::CHECK_CIRCLE,
                "That's it",
                "Files arrive in the other PC's LANShare folder.",
            ),
        ];
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() / 2.0 - 220.0).max(24.0));
            // Logo tile
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(84.0), Sense::hover());
            ui.painter().rect_filled(rect, 24.0, pal.accent);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                fill::LIGHTNING,
                fill_font(46.0),
                pal.on_accent,
            );
            ui.add_space(16.0);
            ui.label(
                RichText::new("LANShare")
                    .size(30.0)
                    .strong()
                    .color(pal.text),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Fast file sharing on your local network")
                    .size(15.0)
                    .color(pal.sub),
            );
            ui.add_space(28.0);

            let card_w = 196.0;
            let gap = 14.0;
            let row_w = card_w * 3.0 + gap * 2.0;
            if ui.available_width() >= row_w + 32.0 {
                ui.allocate_ui_with_layout(
                    vec2(row_w, 150.0),
                    Layout::left_to_right(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (i, (ic, title, text)) in steps.iter().enumerate() {
                            step_card(ui, i + 1, ic, title, text, card_w, pal);
                        }
                    },
                );
            } else {
                for (i, (ic, title, text)) in steps.iter().enumerate() {
                    step_card(ui, i + 1, ic, title, text, card_w + 60.0, pal);
                    ui.add_space(gap);
                }
            }

            ui.add_space(24.0);
            ui.horizontal(|ui| {
                let label = format!(
                    "{}  Received files are saved to {}",
                    icon::FOLDER_SIMPLE,
                    config.download_dir.display()
                );
                let galley_w = ui
                    .painter()
                    .layout_no_wrap(label.clone(), FontId::proportional(13.0), pal.sub)
                    .size()
                    .x
                    + 120.0;
                ui.add_space(((ui.available_width() - galley_w) / 2.0).max(0.0));
                ui.label(RichText::new(label).size(13.0).color(pal.sub));
                if ui
                    .add(chip_button(icon::ARROW_SQUARE_OUT, "Open", pal.accent))
                    .clicked()
                {
                    actions.push(Action::Open(config.download_dir.clone()));
                }
            });
        });
    }

    fn bubble(
        &mut self,
        ui: &mut egui::Ui,
        t: &Arc<Transfer>,
        c: &Contact,
        pal: &Palette,
        actions: &mut Vec<Action>,
    ) {
        let s = t.snapshot();
        let out = t.direction == Direction::Outgoing;
        let width = (ui.available_width() * 0.6).clamp(300.0, 460.0);
        let layout = if out {
            Layout::right_to_left(Align::Min)
        } else {
            Layout::left_to_right(Align::Min)
        };
        ui.with_layout(layout, |ui| {
            ui.add_space(20.0);
            // The corner nearest the sender is squared off, like a speech tail.
            let corner = if out {
                CornerRadius {
                    nw: 14,
                    ne: 3,
                    sw: 14,
                    se: 14,
                }
            } else {
                CornerRadius {
                    nw: 3,
                    ne: 14,
                    sw: 14,
                    se: 14,
                }
            };
            Frame::new()
                .fill(if out { pal.out_bubble } else { pal.in_bubble })
                .corner_radius(corner)
                .inner_margin(Margin::same(10))
                .shadow(Shadow {
                    offset: [0, 1],
                    blur: 3,
                    spread: 0,
                    color: Color32::from_black_alpha(30),
                })
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        self.bubble_body(ui, t, &s, c, pal, actions);
                    });
                });
        });
        ui.add_space(8.0);
    }

    fn bubble_body(
        &mut self,
        ui: &mut egui::Ui,
        t: &Arc<Transfer>,
        s: &Snapshot,
        c: &Contact,
        pal: &Palette,
        actions: &mut Vec<Action>,
    ) {
        let out = t.direction == Direction::Outgoing;
        let accent = if out { pal.out_accent } else { pal.accent };

        // File card
        Frame::new()
            .fill(pal.tile)
            .corner_radius(10)
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (glyph, color) = file_kind(&s.title, s.files);
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 10.0, color.gamma_multiply(0.18));
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        glyph,
                        fill_font(26.0),
                        color,
                    );
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&s.title).strong().size(15.0).color(pal.text),
                            )
                            .truncate(),
                        );
                        let meta = match s.status {
                            Status::Preparing => "Scanning files…".to_string(),
                            _ => {
                                let files = if s.files == 1 {
                                    "1 file".into()
                                } else {
                                    format!("{} files", s.files)
                                };
                                format!("{files}  ·  {}", util::format_bytes(s.total))
                            }
                        };
                        ui.label(RichText::new(meta).size(12.5).color(pal.sub));
                    });
                });
            });
        ui.add_space(6.0);

        // The last row of every state ends with the time and ticks (and the
        // cancel button while it can still be stopped), like a chat app.
        match &s.status {
            Status::Pending => {
                status_line(
                    ui,
                    icon::TRAY_ARROW_DOWN,
                    &format!("{} wants to send you this", c.name),
                    pal.text,
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.add(pill(icon::CHECK, "Accept", pal)).clicked() {
                        actions.push(Action::Decide(t.clone(), true));
                    }
                    let decline = egui::Button::new(
                        RichText::new(format!("{}  Decline", icon::X)).color(pal.text),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, pal.sub.gamma_multiply(0.5)))
                    .corner_radius(17)
                    .min_size(vec2(0.0, 34.0));
                    if ui.add(decline).clicked() {
                        actions.push(Action::Decide(t.clone(), false));
                    }
                    bubble_meta(ui, t, &s.status, false, pal, actions);
                });
            }
            Status::Declined => {
                ui.horizontal(|ui| {
                    status_line(ui, icon::PROHIBIT, "Declined", pal.sub);
                    bubble_meta(ui, t, &s.status, false, pal, actions);
                });
            }
            Status::Preparing | Status::Connecting => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(pal.sub));
                    let text = match (&s.status, out) {
                        (Status::Preparing, _) => "Preparing…".to_string(),
                        (_, true) => format!("Waiting for {}…", c.name),
                        (_, false) => "Starting…".to_string(),
                    };
                    ui.label(RichText::new(text).size(13.0).color(pal.sub));
                    bubble_meta(ui, t, &s.status, true, pal, actions);
                });
            }
            Status::Running => {
                let frac = if s.total == 0 {
                    1.0
                } else {
                    s.done as f32 / s.total as f32
                };
                let bps = self.rate(&t.id, s.done);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .desired_height(6.0)
                        .fill(accent)
                        .corner_radius(3),
                );
                ui.horizontal(|ui| {
                    let arrow = if out {
                        icon::ARROW_UP
                    } else {
                        icon::ARROW_DOWN
                    };
                    let mut line = format!(
                        "{arrow} {:.0}%  ·  {} of {}",
                        frac * 100.0,
                        util::format_bytes(s.done),
                        util::format_bytes(s.total)
                    );
                    if bps > 0.0 {
                        let eta =
                            Duration::from_secs_f64(s.total.saturating_sub(s.done) as f64 / bps);
                        line += &format!("  ·  {} left", util::format_duration(eta));
                    }
                    ui.label(RichText::new(line).size(12.5).color(pal.sub));
                    bubble_meta(ui, t, &s.status, true, pal, actions);
                });
            }
            Status::Done => {
                let verb = if out { "Sent" } else { "Received" };
                let text = if s.elapsed.as_secs_f64() >= 1.0 {
                    format!("{verb} in {}", util::format_duration(s.elapsed))
                } else {
                    verb.to_string()
                };
                let location = s.location.clone().filter(|_| !out);
                ui.horizontal(|ui| {
                    status_line(ui, icon::CHECK_CIRCLE, &text, accent);
                    if location.is_none() {
                        bubble_meta(ui, t, &s.status, false, pal, actions);
                    }
                });
                if let Some(loc) = location {
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        if s.files == 1
                            && loc.is_file()
                            && ui
                                .add(chip_button(icon::ARROW_SQUARE_OUT, "Open", accent))
                                .clicked()
                        {
                            actions.push(Action::Open(loc.clone()));
                        }
                        if ui
                            .add(chip_button(icon::FOLDER_OPEN, "Show in folder", accent))
                            .clicked()
                        {
                            actions.push(Action::Reveal(loc.clone()));
                        }
                        bubble_meta(ui, t, &s.status, false, pal, actions);
                    });
                }
            }
            Status::Failed(msg) => {
                let retry = out && c.online;
                ui.horizontal_top(|ui| {
                    ui.label(
                        RichText::new(icon::WARNING_CIRCLE)
                            .size(15.0)
                            .color(pal.danger),
                    );
                    // Leave room for the time when it shares this row.
                    let width = ui.available_width() - if retry { 0.0 } else { 70.0 };
                    ui.allocate_ui(vec2(width.max(80.0), 0.0), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(friendly_error(msg))
                                    .size(13.0)
                                    .color(pal.danger),
                            )
                            .wrap(),
                        )
                        .on_hover_text(msg);
                    });
                    if !retry {
                        bubble_meta(ui, t, &s.status, false, pal, actions);
                    }
                });
                if retry {
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(chip_button(icon::ARROW_CLOCKWISE, "Retry", accent))
                            .clicked()
                        {
                            actions.push(Action::Retry(t.clone()));
                        }
                        bubble_meta(ui, t, &s.status, false, pal, actions);
                    });
                }
            }
            Status::Cancelled => {
                ui.horizontal(|ui| {
                    status_line(ui, icon::X_CIRCLE, "Cancelled", pal.sub);
                    if out
                        && c.online
                        && ui
                            .add(chip_button(icon::ARROW_CLOCKWISE, "Send again", accent))
                            .clicked()
                    {
                        actions.push(Action::Retry(t.clone()));
                    }
                    bubble_meta(ui, t, &s.status, false, pal, actions);
                });
            }
        }
    }

    // ---------------------------------------------------------------- overlays

    fn settings_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(draft) = self.settings.as_mut() else {
            return;
        };
        let (mut save, mut close) = (false, false);
        let screen = ctx.content_rect();
        let size = vec2(
            680.0_f32.min(screen.width() - 32.0),
            470.0_f32.min(screen.height() - 32.0),
        );
        const NAV_W: f32 = 190.0;

        let frame = Frame::new()
            .fill(pal.card)
            .corner_radius(16)
            .shadow(Shadow {
                offset: [0, 10],
                blur: 32,
                spread: 0,
                color: Color32::from_black_alpha(90),
            });
        let response = egui::Modal::new(Id::new("settings")).frame(frame).show(ctx, |ui| {
            ui.set_min_size(size);
            ui.set_max_size(size);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.horizontal_top(|ui| {
                // Navigation
                Frame::new()
                    .fill(pal.header)
                    .corner_radius(CornerRadius { nw: 16, sw: 16, ne: 0, se: 0 })
                    .inner_margin(Margin { left: 12, right: 12, top: 22, bottom: 16 })
                    .show(ui, |ui| {
                        ui.set_width(NAV_W - 24.0);
                        ui.set_min_height(size.y - 38.0);
                        ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(RichText::new(icon::GEAR_SIX).size(20.0).color(pal.accent));
                            ui.add_space(6.0);
                            ui.label(RichText::new("Settings").size(18.0).strong().color(pal.text));
                        });
                        ui.add_space(18.0);
                        for tab in SettingsTab::ALL {
                            if nav_item(ui, tab.icon(), tab.title(), draft.tab == tab, pal).clicked() {
                                draft.tab = tab;
                            }
                        }
                        });
                    });

                // Page
                Frame::new().inner_margin(Margin { left: 30, right: 28, top: 24, bottom: 20 }).show(ui, |ui| {
                    let width = size.x - NAV_W - 58.0;
                    ui.set_width(width);
                    ui.set_min_height(size.y - 44.0);
                    ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    ui.label(RichText::new(draft.tab.title()).size(21.0).strong().color(pal.text));
                    ui.label(RichText::new(draft.tab.blurb()).size(13.0).color(pal.sub));
                    ui.add_space(22.0);

                    match draft.tab {
                        SettingsTab::General => settings_rows(ui, "general", |ui| {
                            setting_label(ui, "Device name", "How other devices see this PC.", pal);
                            ui.add(
                                TextEdit::singleline(&mut draft.name)
                                    .desired_width(176.0)
                                    .background_color(pal.header)
                                    .margin(Margin::symmetric(10, 7)),
                            );
                            ui.end_row();

                            setting_label(ui, "Save files to", &draft.dir, pal);
                            if ui.add(chip_button(icon::FOLDER_OPEN, "Change…", pal.accent)).clicked()
                                && let Some(dir) = rfd::FileDialog::new().set_directory(&draft.dir).pick_folder()
                            {
                                draft.dir = dir.display().to_string();
                            }
                            ui.end_row();

                            setting_label(ui, "Keep history", "Applies from the next start.", pal);
                            egui::ComboBox::from_id_salt("keep_history")
                                .selected_text(draft.keep_history.label())
                                .width(140.0)
                                .show_ui(ui, |ui| {
                                    for option in KeepHistory::ALL {
                                        ui.selectable_value(&mut draft.keep_history, option, option.label());
                                    }
                                });
                            ui.end_row();

                            setting_label(ui, "Start when I sign in", "Opens minimized in the background.", pal);
                            toggle(ui, &mut draft.autostart, pal);
                            ui.end_row();
                        }),
                        SettingsTab::Receiving => settings_rows(ui, "receiving", |ui| {
                            setting_label(ui, "Ask before receiving", "Accept or decline each incoming transfer.", pal);
                            toggle(ui, &mut draft.ask_before_receiving, pal);
                            ui.end_row();

                            setting_label(
                                ui,
                                "Replace files with the same name",
                                "Otherwise saved as “name (1)”.",
                                pal,
                            );
                            toggle(ui, &mut draft.overwrite, pal);
                            ui.end_row();
                        }),
                        SettingsTab::Network => {
                            settings_rows(ui, "network", |ui| {
                                setting_label(ui, "Discovery port", "UDP. The same on every device.", pal);
                                number(ui, &mut draft.discovery_port, 1024..=65535, "");
                                ui.end_row();

                                setting_label(ui, "Transfer port", "TCP. Files are received on this port.", pal);
                                number(ui, &mut draft.transfer_port, 1024..=65535, "");
                                ui.end_row();

                                setting_label(ui, "Announce every", "How often this PC says it's here.", pal);
                                number(ui, &mut draft.announce_interval, 1..=60, " s");
                                ui.end_row();

                                setting_label(ui, "Show offline after", "Silence before a device is marked offline.", pal);
                                number(ui, &mut draft.offline_after, 2..=600, " s");
                                ui.end_row();
                            });
                            ui.add_space(18.0);
                            callout(
                                ui,
                                icon::SHIELD_CHECK,
                                "Allow both ports through Windows Firewall on every PC.",
                                pal,
                            );
                        }
                        SettingsTab::Appearance => {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                for (value, ic, label) in [
                                    (Appearance::System, icon::MONITOR, "System"),
                                    (Appearance::Light, icon::SUN, "Light"),
                                    (Appearance::Dark, icon::MOON, "Dark"),
                                ] {
                                    if mode_tile(ui, ic, label, draft.appearance == value, pal).clicked() {
                                        draft.appearance = value;
                                    }
                                }
                            });
                            ui.add_space(14.0);
                            ui.label(
                                RichText::new("System follows the Windows light/dark setting.").size(12.5).color(pal.sub),
                            );
                        }
                    }

                    // Footer, pinned to the bottom of the page.
                    ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                        ui.allocate_ui_with_layout(vec2(width, 36.0), Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            if ui.add(pill(icon::CHECK, "Save", pal)).clicked() {
                                save = true;
                            }
                            let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text))
                                .fill(Color32::TRANSPARENT)
                                .corner_radius(17)
                                .min_size(vec2(0.0, 34.0));
                            if ui.add(cancel).clicked() {
                                close = true;
                            }
                        });
                    });
                    });
                });
            });
        });
        if save {
            let mut config = lock(&self.shared.config);
            let name = draft.name.trim();
            if !name.is_empty() {
                config.name = name.to_string();
            }
            let dir = draft.dir.trim();
            if !dir.is_empty() {
                config.download_dir = PathBuf::from(dir);
            }
            config.appearance = draft.appearance;
            config.discovery_port = draft.discovery_port;
            config.transfer_port = draft.transfer_port;
            config.announce_interval = draft.announce_interval;
            // A device that announces every N s must not look offline in between.
            config.offline_after = draft.offline_after.max(draft.announce_interval * 2);
            config.ask_before_receiving = draft.ask_before_receiving;
            config.overwrite = draft.overwrite;
            config.keep_history = draft.keep_history;
            config.save();
            let _ = std::fs::create_dir_all(&config.download_dir);
            drop(config);
            // Takes effect immediately; a port that can't be used shows a warning.
            lanshare::apply_ports(&self.shared);
            if draft.autostart != autostart::is_enabled()
                && autostart::set(draft.autostart).is_err()
            {
                self.toast = Some((
                    "Couldn't change “Start when I sign in”".into(),
                    Instant::now(),
                ));
            }
        }
        if save || close || response.should_close() {
            self.settings = None;
        }
    }

    /// "Clear conversation?" confirmation.
    fn clear_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some((uuid, name)) = self.confirm_clear.clone() else {
            return;
        };
        let (mut clear, mut close) = (false, false);
        let frame = Frame::new()
            .fill(pal.card)
            .corner_radius(16)
            .inner_margin(Margin::same(24))
            .shadow(Shadow {
                offset: [0, 10],
                blur: 32,
                spread: 0,
                color: Color32::from_black_alpha(90),
            });
        let response = egui::Modal::new(Id::new("clear_conversation")).frame(frame).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 20.0, pal.danger.gamma_multiply(0.14));
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon::TRASH, FontId::proportional(20.0), pal.danger);
                ui.add_space(6.0);
                ui.label(RichText::new(format!("Clear conversation with {name}?")).size(17.0).strong().color(pal.text));
            });
            ui.add_space(12.0);
            ui.add(
                egui::Label::new(
                    RichText::new("Messages and the list of transfers are removed. Files you received stay in your download folder.")
                        .size(13.0)
                        .color(pal.sub),
                )
                .wrap(),
            );
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let button = egui::Button::new(RichText::new(format!("{}  Clear", icon::TRASH)).color(Color32::WHITE))
                    .fill(pal.danger)
                    .corner_radius(17)
                    .min_size(vec2(0.0, 34.0));
                if ui.add(button).clicked() {
                    clear = true;
                }
                let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text))
                    .fill(Color32::TRANSPARENT)
                    .corner_radius(17)
                    .min_size(vec2(0.0, 34.0));
                if ui.add(cancel).clicked() {
                    close = true;
                }
            });
        });
        if clear {
            self.shared.clear_conversation(&uuid);
            self.conversations.insert(
                uuid,
                Conversation {
                    oldest: None,
                    more: false,
                },
            );
        }
        if clear || close || response.should_close() {
            self.confirm_clear = None;
        }
    }

    fn paint_toast(&mut self, ctx: &egui::Context) {
        let Some((text, at)) = &self.toast else {
            return;
        };
        if at.elapsed() > Duration::from_secs(3) {
            self.toast = None;
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("toast")));
        let screen = ctx.content_rect();
        let galley = painter.layout_no_wrap(
            format!("{}   {text}", icon::INFO),
            FontId::proportional(14.0),
            Color32::WHITE,
        );
        let size = galley.size() + vec2(36.0, 20.0);
        let rect =
            egui::Rect::from_center_size(pos2(screen.center().x, screen.bottom() - 96.0), size);
        painter.rect_filled(rect, 20.0, Color32::from_black_alpha(225));
        painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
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
            theme::apply(&ctx, appearance);
            self.applied = Some(appearance);
        }
        let pal = theme::palette(ui.visuals().dark_mode);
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

/// Flash LANShare's taskbar button until the window is focused.
fn flash_taskbar() {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
        GetWindowThreadProcessId, IsWindowVisible,
    };

    // Our own top-level window (matching by title could hit e.g. an Explorer
    // window showing a folder that is also called "LANShare").
    unsafe extern "system" fn own_window(hwnd: HWND, found: LPARAM) -> BOOL {
        let mut pid = 0;
        // SAFETY: plain Win32 queries on a window handle supplied by EnumWindows.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == GetCurrentProcessId() && IsWindowVisible(hwnd) != 0 {
                *(found as *mut HWND) = hwnd;
                return 0; // stop enumerating
            }
        }
        1
    }

    let mut hwnd: HWND = 0;
    // SAFETY: the callback only writes through the pointer to `hwnd`, which outlives the call.
    unsafe {
        EnumWindows(Some(own_window), &mut hwnd as *mut HWND as LPARAM);
        if hwnd != 0 {
            let info = FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd,
                dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
                uCount: 0,
                dwTimeout: 0,
            };
            FlashWindowEx(&info);
        }
    }
}

// --------------------------------------------------------------------- widgets

/// The bottom bar: attach buttons, the message box and the send button.
/// Enter sends; Alt+Enter (or Shift+Enter) starts a new line.
fn composer(
    ui: &mut egui::Ui,
    c: &Contact,
    draft: &mut String,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    use egui::{Event, Key, KeyboardShortcut, Modifiers};

    let edit_id = Id::new(("composer", &c.uuid));
    let mut send_now = false;
    if ui.memory(|m| m.has_focus(edit_id)) {
        ui.input_mut(|i| {
            // The text box knows one "new line" shortcut; map Shift+Enter onto it.
            for event in &mut i.events {
                if let Event::Key {
                    key: Key::Enter,
                    modifiers,
                    ..
                } = event
                    && modifiers.shift
                    && !modifiers.alt
                {
                    modifiers.shift = false;
                    modifiers.alt = true;
                }
            }
            // Plain Enter only: `consume_key` would also match Alt/Shift+Enter.
            let before = i.events.len();
            i.events.retain(|e| {
                !matches!(e, Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none())
            });
            send_now = i.events.len() != before;
        });
    }

    ui.horizontal(|ui| {
        ui.add_enabled_ui(c.online, |ui| {
            if icon_button(ui, icon::PAPERCLIP, "Send files", pal).clicked() {
                actions.push(Action::PickFiles);
            }
            if icon_button(ui, icon::FOLDER_SIMPLE, "Send folder", pal).clicked() {
                actions.push(Action::PickFolder);
            }
        });
        ui.add_space(4.0);
        let field_w = (ui.available_width() - 52.0).max(120.0);
        Frame::new()
            .fill(pal.field)
            .corner_radius(20)
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.set_width(field_w - 28.0);
                let hint = if c.online {
                    "Type a message  (Alt+Enter for a new line)".to_string()
                } else {
                    format!("{} is offline", c.name)
                };
                ScrollArea::vertical()
                    .max_height(120.0)
                    .min_scrolled_height(0.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.add(
                            TextEdit::multiline(draft)
                                .id(edit_id)
                                .hint_text(hint)
                                .frame(Frame::NONE)
                                .desired_rows(1)
                                .desired_width(f32::INFINITY)
                                .return_key(KeyboardShortcut::new(Modifiers::ALT, Key::Enter))
                                .char_limit(MAX_MESSAGE_CHARS),
                        );
                    });
            });
        let can_send = c.online && !draft.trim().is_empty();
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
        // Disabled: neutral grey, so it never looks clickable.
        let (fill, glyph_color) = if can_send {
            (pal.accent, pal.on_accent)
        } else {
            (pal.button_hover, pal.sub)
        };
        ui.painter().circle_filled(rect.center(), 20.0, fill);
        ui.painter().text(
            rect.center() + vec2(1.0, 0.0),
            Align2::CENTER_CENTER,
            fill::PAPER_PLANE_RIGHT,
            fill_font(19.0),
            glyph_color,
        );
        let resp = resp.on_hover_text("Send (Enter)");
        if can_send {
            resp.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        if can_send && (send_now || resp.clicked()) {
            actions.push(Action::SendText(draft.trim().to_string()));
            draft.clear();
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
    });
}

/// A text message bubble, sized to its text.
fn message_bubble(
    ui: &mut egui::Ui,
    m: &Arc<Message>,
    c: &Contact,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let out = m.direction == Direction::Outgoing;
    let delivery = m.delivery();
    let failed = matches!(delivery, Delivery::Failed(_)) && out;
    let max_w = (ui.available_width() * 0.6).clamp(220.0, 520.0);
    let text_w = ui
        .painter()
        .layout(m.text.clone(), FontId::proportional(14.5), pal.text, max_w)
        .size()
        .x;
    let width = text_w
        .max(if failed { 250.0 } else { 70.0 })
        .min(max_w.max(250.0));
    let layout = if out {
        Layout::right_to_left(Align::Min)
    } else {
        Layout::left_to_right(Align::Min)
    };
    ui.with_layout(layout, |ui| {
        ui.add_space(20.0);
        let corner = if out {
            CornerRadius {
                nw: 14,
                ne: 3,
                sw: 14,
                se: 14,
            }
        } else {
            CornerRadius {
                nw: 3,
                ne: 14,
                sw: 14,
                se: 14,
            }
        };
        Frame::new()
            .fill(if out { pal.out_bubble } else { pal.in_bubble })
            .corner_radius(corner)
            .inner_margin(Margin {
                left: 12,
                right: 12,
                top: 8,
                bottom: 6,
            })
            .shadow(Shadow {
                offset: [0, 1],
                blur: 3,
                spread: 0,
                color: Color32::from_black_alpha(30),
            })
            .show(ui, |ui| {
                ui.set_width(width);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&m.text).size(14.5).color(pal.text))
                            .wrap()
                            .selectable(true),
                    );
                    // Time and ticks, at the right end of the last row.
                    let meta = |ui: &mut egui::Ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if out {
                            let (glyph, color) = match delivery {
                                Delivery::Sending => (icon::CLOCK, pal.sub),
                                Delivery::Delivered => (icon::CHECKS, READ_TICKS),
                                Delivery::Failed(_) => (icon::WARNING_CIRCLE, pal.danger),
                            };
                            ui.label(RichText::new(glyph).size(13.0).color(color));
                        }
                        ui.label(
                            RichText::new(m.created.format("%H:%M").to_string())
                                .size(11.0)
                                .color(pal.sub),
                        );
                    };
                    if let (true, Delivery::Failed(reason)) = (failed, &delivery) {
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(icon::WARNING_CIRCLE)
                                    .size(14.0)
                                    .color(pal.danger),
                            );
                            ui.label(RichText::new("Not delivered").size(12.5).color(pal.danger))
                                .on_hover_text(reason);
                            if c.online
                                && ui
                                    .add(chip_button(
                                        icon::ARROW_CLOCKWISE,
                                        "Retry",
                                        pal.out_accent,
                                    ))
                                    .clicked()
                            {
                                actions.push(Action::RetryMessage(m.clone()));
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), meta);
                        });
                    } else {
                        ui.allocate_ui_with_layout(
                            vec2(width, 16.0),
                            Layout::right_to_left(Align::Center),
                            meta,
                        );
                    }
                });
            });
    });
    ui.add_space(6.0);
}

fn contact_row(ui: &mut egui::Ui, c: &Contact, selected: bool, pal: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter_at(rect);
    let bg = if selected {
        pal.selected
    } else if resp.hovered() {
        pal.hover
    } else {
        pal.side
    };
    p.rect_filled(rect, 0.0, bg);
    if selected {
        // Accent bar on the selected row.
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, vec2(3.0, rect.height())),
            0.0,
            pal.accent,
        );
    }
    paint_avatar(
        &p,
        pos2(rect.left() + 38.0, rect.center().y),
        24.0,
        &c.name,
        &c.uuid,
        Some(c.online),
        bg,
    );

    let x = rect.left() + 76.0;
    let right = rect.right() - 14.0;
    let time = c
        .last
        .as_ref()
        .map(|t| short_time(t.created()))
        .unwrap_or_default();
    let time_color = if c.unread > 0 { pal.accent } else { pal.sub };
    let time_g = p.layout_no_wrap(time, FontId::proportional(12.0), time_color);
    let time_w = time_g.size().x;
    p.galley(pos2(right - time_w, rect.top() + 17.0), time_g, time_color);

    let name_g = truncated(
        &p,
        &c.name,
        FontId::proportional(16.0),
        pal.text,
        right - x - time_w - 8.0,
    );
    p.galley(pos2(x, rect.top() + 14.0), name_g, pal.text);

    let (sub, sub_color) = contact_subtitle(c, pal);
    let badge_w = if c.unread > 0 { 30.0 } else { 0.0 };
    let sub_g = truncated(
        &p,
        &sub,
        FontId::proportional(13.5),
        sub_color,
        right - x - badge_w,
    );
    p.galley(pos2(x, rect.top() + 40.0), sub_g, sub_color);

    if c.unread > 0 {
        let center = pos2(right - 10.0, rect.top() + 49.0);
        p.circle_filled(center, 10.0, pal.accent);
        p.text(
            center,
            Align2::CENTER_CENTER,
            c.unread.min(99).to_string(),
            FontId::proportional(11.5),
            pal.on_accent,
        );
    }
    p.hline(
        x..=rect.right(),
        rect.bottom() - 0.5,
        Stroke::new(1.0_f32, pal.line),
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn contact_subtitle(c: &Contact, pal: &Palette) -> (String, Color32) {
    if let Some(Activity::Message(m)) = &c.last {
        let first_line = m.text.lines().next().unwrap_or_default();
        return match (m.direction, m.delivery()) {
            (Direction::Incoming, _) => (first_line.to_string(), pal.sub),
            (_, Delivery::Sending) => (format!("{} {first_line}", icon::CLOCK), pal.sub),
            (_, Delivery::Delivered) => (format!("{} {first_line}", icon::CHECKS), pal.sub),
            (_, Delivery::Failed(_)) => {
                (format!("{} {first_line}", icon::WARNING_CIRCLE), pal.danger)
            }
        };
    }
    let Some(Activity::Transfer(t)) = &c.last else {
        return if c.online {
            (format!("{} online", icon::DESKTOP), pal.sub)
        } else {
            (format!("{} offline", icon::WIFI_SLASH), pal.sub)
        };
    };
    let s = t.snapshot();
    let arrow = if t.direction == Direction::Outgoing {
        icon::ARROW_UP
    } else {
        icon::ARROW_DOWN
    };
    match s.status {
        Status::Running => {
            let pct = (s.done.saturating_mul(100))
                .checked_div(s.total)
                .unwrap_or(100);
            (format!("{arrow} {} · {pct}%", s.title), pal.accent)
        }
        Status::Done => (format!("{} {}", icon::CHECK, s.title), pal.sub),
        Status::Failed(_) => (
            format!("{} {} failed", icon::WARNING_CIRCLE, s.title),
            pal.danger,
        ),
        Status::Cancelled => (format!("{} {}", icon::X_CIRCLE, s.title), pal.sub),
        Status::Declined => (format!("{} {}", icon::PROHIBIT, s.title), pal.sub),
        Status::Pending => (
            format!("{} {} · wants to send", icon::TRAY_ARROW_DOWN, s.title),
            pal.accent,
        ),
        Status::Preparing | Status::Connecting => {
            (format!("{} {} · waiting", icon::CLOCK, s.title), pal.sub)
        }
    }
}

fn avatar(
    ui: &mut egui::Ui,
    radius: f32,
    name: &str,
    seed: &str,
    online: Option<bool>,
    bg: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(radius * 2.0), Sense::hover());
    paint_avatar(ui.painter(), rect.center(), radius, name, seed, online, bg);
}

fn paint_avatar(
    p: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    name: &str,
    seed: &str,
    online: Option<bool>,
    bg: Color32,
) {
    let hash = seed.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    });
    p.circle_filled(
        center,
        radius,
        AVATAR_COLORS[(hash % AVATAR_COLORS.len() as u64) as usize],
    );
    p.text(
        center,
        Align2::CENTER_CENTER,
        initials(name),
        FontId::proportional(radius * 0.78),
        Color32::WHITE,
    );
    if let Some(online) = online {
        let dot = center + Vec2::splat(radius * 0.72);
        p.circle_filled(dot, radius * 0.24 + 2.0, bg);
        p.circle_filled(dot, radius * 0.24, if online { ONLINE } else { OFFLINE });
    }
}

fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|w| !w.is_empty())
        .collect();
    let letters: String = match words.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(1).collect(),
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

fn truncated(
    p: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
    job.wrap = TextWrapping::truncate_at_width(width.max(10.0));
    p.layout_job(job)
}

/// Primary rounded button with an icon.
fn pill(glyph: &str, text: &str, pal: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(format!("{glyph}  {text}")).color(pal.on_accent))
        .fill(pal.accent)
        .corner_radius(17)
        .min_size(vec2(0.0, 34.0))
}

/// Small outlined button with an icon, used inside bubbles.
fn chip_button(glyph: &str, text: &str, color: Color32) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(format!("{glyph}  {text}"))
            .size(13.0)
            .color(color),
    )
    .fill(Color32::TRANSPARENT)
    .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.55)))
    .corner_radius(14)
    .min_size(vec2(0.0, 28.0))
}

/// Round icon-only button with a hover background.
fn icon_button(ui: &mut egui::Ui, glyph: &str, tooltip: &str, pal: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .circle_filled(rect.center(), 18.0, pal.button_hover);
    }
    let color = if resp.hovered() { pal.text } else { pal.sub };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(20.0),
        color,
    );
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// An icon followed by text, on one line.
fn status_line(ui: &mut egui::Ui, glyph: &str, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(glyph).size(15.0).color(color));
        ui.label(RichText::new(text).size(13.0).color(color));
    });
}

/// A centered icon, title and explanation for empty views.
fn empty_state(ui: &mut egui::Ui, glyph: &str, title: &str, text: &str, pal: &Palette) {
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 32.0, pal.accent.gamma_multiply(0.14));
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(30.0),
            pal.accent,
        );
        ui.add_space(12.0);
        ui.label(RichText::new(title).size(15.0).strong().color(pal.text));
        if !text.is_empty() {
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.sub)).wrap());
        }
    });
}

/// One step on the welcome screen.
fn step_card(
    ui: &mut egui::Ui,
    n: usize,
    glyph: &str,
    title: &str,
    text: &str,
    width: f32,
    pal: &Palette,
) {
    Frame::new()
        .fill(pal.card)
        .corner_radius(14)
        .inner_margin(Margin::same(16))
        .shadow(Shadow {
            offset: [0, 1],
            blur: 3,
            spread: 0,
            color: Color32::from_black_alpha(22),
        })
        .show(ui, |ui| {
            ui.set_width(width - 32.0);
            ui.set_min_height(112.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                    ui.painter().circle_filled(
                        rect.center(),
                        18.0,
                        pal.accent.gamma_multiply(0.16),
                    );
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        glyph,
                        FontId::proportional(19.0),
                        pal.accent,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(n.to_string()).size(12.0).color(pal.sub));
                    });
                });
                ui.add_space(10.0);
                ui.label(RichText::new(title).size(14.5).strong().color(pal.text));
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.sub)).wrap());
            });
        });
}

/// A navigation entry in the settings sidebar.
fn nav_item(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    selected: bool,
    pal: &Palette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let bg = if selected {
        pal.accent.gamma_multiply(0.16)
    } else if resp.hovered() {
        pal.button_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 10.0, bg);
    let color = if selected { pal.accent } else { pal.text };
    let y = rect.center().y;
    ui.painter().text(
        pos2(rect.left() + 14.0, y),
        Align2::LEFT_CENTER,
        glyph,
        FontId::proportional(18.0),
        color,
    );
    ui.painter().text(
        pos2(rect.left() + 44.0, y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.5),
        color,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A two-column grid of settings: description on the left, control on the right.
fn settings_rows(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([24.0, 24.0])
        .show(ui, add);
}

/// Width of the description column on settings pages.
const SETTING_LABEL_W: f32 = 220.0;

fn setting_label(ui: &mut egui::Ui, title: &str, hint: &str, pal: &Palette) {
    ui.vertical(|ui| {
        ui.set_width(SETTING_LABEL_W);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(title).size(14.5).color(pal.text));
        if !hint.is_empty() {
            ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(pal.sub)).truncate());
        }
    });
}

fn number<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    suffix: &str,
) {
    ui.add_sized(
        vec2(96.0, 32.0),
        egui::DragValue::new(value)
            .range(range)
            .suffix(suffix)
            .speed(0.2),
    );
}

/// iOS-style on/off switch.
fn toggle(ui: &mut egui::Ui, on: &mut bool, pal: &Palette) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let off_color = if ui.visuals().dark_mode {
        hex(0x3b4a54)
    } else {
        hex(0xc5ccd3)
    };
    let track = lerp_color(off_color, pal.accent, t);
    ui.painter().rect_filled(rect, 12.0, track);
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), 9.0, Color32::WHITE);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// A selectable card with a big icon (appearance modes).
fn mode_tile(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    selected: bool,
    pal: &Palette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(124.0, 96.0), Sense::click());
    let bg = if resp.hovered() && !selected {
        pal.button_hover
    } else {
        pal.header
    };
    ui.painter().rect_filled(rect, 12.0, bg);
    let stroke = if selected {
        Stroke::new(2.0_f32, pal.accent)
    } else {
        Stroke::new(1.0_f32, pal.line)
    };
    ui.painter()
        .rect_stroke(rect, 12.0, stroke, StrokeKind::Inside);
    let color = if selected { pal.accent } else { pal.text };
    ui.painter().text(
        rect.center() - vec2(0.0, 12.0),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(30.0),
        color,
    );
    ui.painter().text(
        rect.center() + vec2(0.0, 24.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(14.0),
        color,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A tinted information box with an icon.
fn callout(ui: &mut egui::Ui, glyph: &str, text: &str, pal: &Palette) {
    Frame::new()
        .fill(pal.accent.gamma_multiply(0.10))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(glyph).size(17.0).color(pal.accent));
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.text)).wrap());
            });
        });
}

/// Plain-language version of an engine error (the full text stays in the tooltip).
fn friendly_error(msg: &str) -> String {
    let file_name = |path: &str| {
        std::path::Path::new(path.trim())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.trim().to_string())
    };
    if let Some(rest) = msg.strip_prefix("Couldn't connect to ") {
        return format!("Couldn't reach {}", rest.split(": ").next().unwrap_or(rest));
    }
    if msg.contains("Not enough space") {
        return "Not enough disk space".into();
    }
    if let Some((who, _)) = msg.split_once(" refused the transfer") {
        return format!("{who} couldn't accept these files");
    }
    if let Some(at) = msg.find("Couldn't ") {
        // "Couldn't read C:\dir\file.txt: <OS error>" -> "Couldn't read file.txt"
        let rest = &msg[at + "Couldn't ".len()..];
        if let Some((verb, target)) = rest.split_once(' ') {
            let target = target.rsplit_once(": ").map_or(target, |(t, _)| t);
            return format!("Couldn't {verb} {}", file_name(target));
        }
    }
    if let Some(path) = msg.strip_suffix(" changed while sending") {
        return format!("{} changed while sending", file_name(path));
    }
    if msg.contains("Network error") || msg.contains("stalled") {
        return "Connection lost".into();
    }
    if msg.contains("Protocol error")
        || msg.contains("incomplete")
        || msg.contains("internal error")
    {
        return "Something went wrong. Try again.".into();
    }
    msg.to_string()
}

/// Right end of a transfer bubble's last row: cancel button (while it can
/// still be stopped), then ticks for outgoing transfers and the time.
fn bubble_meta(
    ui: &mut egui::Ui,
    t: &Arc<Transfer>,
    status: &Status,
    cancellable: bool,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if cancellable {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
            if resp.hovered() {
                ui.painter()
                    .circle_filled(rect.center(), 12.0, pal.danger.gamma_multiply(0.15));
            }
            let color = if resp.hovered() { pal.danger } else { pal.sub };
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                icon::X,
                FontId::proportional(14.0),
                color,
            );
            if resp
                .on_hover_text("Cancel")
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                actions.push(Action::Cancel(t.clone()));
            }
            ui.add_space(6.0);
        }
        if t.direction == Direction::Outgoing {
            let (glyph, color) = match status {
                Status::Preparing | Status::Connecting | Status::Pending => (icon::CLOCK, pal.sub),
                Status::Running => (icon::CHECK, pal.sub),
                Status::Done => (icon::CHECKS, READ_TICKS),
                Status::Failed(_) | Status::Cancelled | Status::Declined => {
                    (icon::WARNING_CIRCLE, pal.danger)
                }
            };
            ui.label(RichText::new(glyph).size(14.0).color(color));
        }
        ui.label(
            RichText::new(t.created.format("%H:%M").to_string())
                .size(11.5)
                .color(pal.sub),
        );
    });
}

/// A centered rounded label in the chat stream (dates).
fn chip(ui: &mut egui::Ui, text: &str, pal: &Palette) {
    // Painted by hand: a Frame in a centred layout stretches to the full width.
    let wrap = (ui.available_width() * 0.8).max(120.0);
    let galley = ui
        .painter()
        .layout(text.to_owned(), FontId::proportional(12.5), pal.sub, wrap);
    let size = galley.size() + vec2(26.0, 12.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), size.y), Sense::hover());
    let rect = egui::Rect::from_center_size(row.center(), size);
    ui.painter().rect_filled(rect, 9.0, pal.header);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, pal.sub);
    ui.add_space(10.0);
}

fn drop_overlay(ctx: &egui::Context, pal: &Palette, target: Option<&Contact>) {
    if ctx.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        Id::new("drop_overlay"),
    ));
    let screen = ctx.content_rect();
    painter.rect_filled(screen, 0.0, Color32::from_black_alpha(170));
    painter.rect_stroke(
        screen.shrink(24.0),
        20.0,
        Stroke::new(2.0_f32, pal.accent),
        StrokeKind::Inside,
    );
    let (glyph, text) = match target {
        Some(c) if c.online => (icon::UPLOAD_SIMPLE, format!("Drop to send to {}", c.name)),
        Some(c) => (icon::WIFI_SLASH, format!("{} is offline", c.name)),
        None => (
            icon::CURSOR_CLICK,
            "Pick a device on the left first".to_string(),
        ),
    };
    let center = screen.center() - vec2(0.0, 30.0);
    painter.circle_filled(center, 44.0, pal.accent);
    painter.text(
        center,
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(40.0),
        pal.on_accent,
    );
    painter.text(
        screen.center() + vec2(0.0, 42.0),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(22.0),
        Color32::WHITE,
    );
}

/// Filled Phosphor icon and colour for a transfer's file type.
fn file_kind(title: &str, files: usize) -> (&'static str, Color32) {
    if files > 1 {
        return (fill::FOLDER, hex(0xf0a030));
    }
    let ext = title
        .rsplit_once('.')
        .filter(|(stem, e)| !stem.is_empty() && (1..=4).contains(&e.len()))
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => (fill::FILE_PDF, hex(0xe5534b)),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "svg" => {
            (fill::FILE_IMAGE, hex(0x3fa3e0))
        }
        "mp4" | "mkv" | "mov" | "avi" | "webm" => (fill::FILE_VIDEO, hex(0x9b59d0)),
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => (fill::FILE_AUDIO, hex(0xe8890c)),
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" => (fill::FILE_ZIP, hex(0xb5835a)),
        "doc" | "docx" | "odt" | "rtf" => (fill::FILE_DOC, hex(0x4a7fe0)),
        "txt" | "md" | "log" => (fill::FILE_TEXT, hex(0x6b7c8a)),
        "xls" | "xlsx" | "ods" | "csv" => (fill::FILE_XLS, hex(0x2e9d5b)),
        "rs" | "py" | "js" | "ts" | "c" | "cpp" | "h" | "java" | "go" | "html" | "css" | "json" => {
            (fill::FILE_CODE, hex(0x0aa5b8))
        }
        "iso" | "img" | "dmg" => (fill::DISC, hex(0x7f8c8d)),
        _ => (fill::FILE, hex(0x00a884)),
    }
}

fn day_label(day: NaiveDate) -> String {
    let today = Local::now().date_naive();
    if day == today {
        "Today".into()
    } else if today.pred_opt() == Some(day) {
        "Yesterday".into()
    } else {
        day.format("%-d %B %Y").to_string()
    }
}

fn short_time(t: DateTime<Local>) -> String {
    if t.date_naive() == Local::now().date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%d/%m/%y").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_software_backend::{ColorFieldOrder, EguiSoftwareRender};
    use lanshare::config::Config;

    /// A populated state: several peers and transfers in every status.
    fn demo(appearance: Appearance) -> Arc<Shared> {
        let shared = Shared::new(Config {
            uuid: "me".into(),
            name: "Dipu's Laptop".into(),
            download_dir: PathBuf::from("C:/Users/DR/Downloads/LANShare"),
            streams: 4,
            appearance,
            ..Config::default()
        });
        shared.listen_port.store(41818, Ordering::Relaxed);
        let addr = |n: u8| vec![SocketAddr::from(([192, 168, 1, n], 41818))];
        shared.upsert_peer("office", "Office Desktop", "windows", addr(20));
        shared.upsert_peer("pixel", "Pixel Studio", "windows", addr(31));
        shared.upsert_peer("mac", "Reception PC", "windows", addr(42));
        shared.upsert_peer("media", "Media Server", "windows", addr(5));
        shared.upsert_peer("design", "Design Laptop", "windows", addr(77));
        if let Some(p) = lock(&shared.peers).get_mut("media") {
            p.last_seen = Some(Instant::now() - Duration::from_secs(120));
        }

        let add = |peer: &str,
                   dir: Direction,
                   title: &str,
                   files: usize,
                   total: u64,
                   done: u64,
                   status: Status| {
            let t = Transfer::new(
                format!("{peer}-{title}"),
                peer.into(),
                dir,
                title.into(),
                vec![],
            );
            t.set_title(title.into(), files);
            t.total.store(total, Ordering::Relaxed);
            t.add_done(done);
            if status != Status::Connecting {
                t.set_status(Status::Running);
            }
            if status != Status::Running {
                t.set_status(status);
            }
            if dir == Direction::Incoming && done == total {
                t.mark_seen();
            }
            shared.add_transfer(t);
        };
        let say = |peer: &str, dir: Direction, text: &str, delivery: Delivery| {
            let m = Message::new(format!("{peer}-{text}"), peer.into(), dir, text.into());
            if dir == Direction::Outgoing {
                m.set_delivery(delivery);
            } else {
                m.mark_seen();
            }
            shared.add_message(m);
        };
        const MB: u64 = 1 << 20;
        say(
            "office",
            Direction::Incoming,
            "Hi! Could you send me the Q3 report?",
            Delivery::Delivered,
        );
        add(
            "office",
            Direction::Outgoing,
            "Q3-report.pdf",
            1,
            4 * MB,
            4 * MB,
            Status::Done,
        );
        say(
            "office",
            Direction::Incoming,
            "Got it, thanks!
Can you also send the build artifacts and the Ubuntu image?",
            Delivery::Delivered,
        );
        say(
            "office",
            Direction::Outgoing,
            "Sure, sending them now.",
            Delivery::Delivered,
        );
        add(
            "office",
            Direction::Outgoing,
            "build-artifacts",
            96,
            512 * MB,
            130 * MB,
            Status::Failed("Office Desktop stopped the transfer".into()),
        );
        add(
            "office",
            Direction::Outgoing,
            "ubuntu-24.04-desktop-amd64.iso",
            1,
            5900 * MB,
            3660 * MB,
            Status::Running,
        );
        add(
            "office",
            Direction::Incoming,
            "invoices-2026",
            14,
            22 * MB,
            0,
            Status::Pending,
        );
        add(
            "pixel",
            Direction::Incoming,
            "song.flac",
            1,
            38 * MB,
            0,
            Status::Connecting,
        );
        add(
            "media",
            Direction::Outgoing,
            "movies",
            12,
            41000 * MB,
            41000 * MB,
            Status::Done,
        );
        say(
            "design",
            Direction::Incoming,
            "Morning! Are the mockups ready?",
            Delivery::Delivered,
        );
        say(
            "design",
            Direction::Outgoing,
            "Almost, give me ten minutes.",
            Delivery::Delivered,
        );
        say(
            "design",
            Direction::Incoming,
            "Great, thanks.
Could you also share the font files?",
            Delivery::Delivered,
        );
        add(
            "design",
            Direction::Outgoing,
            "mockups-v3.zip",
            1,
            86 * MB,
            86 * MB,
            Status::Done,
        );
        say(
            "design",
            Direction::Outgoing,
            "Here you go. The fonts are licensed for internal use only, so please don't put them on the website build. I'll ask about a web licence this afternoon.",
            Delivery::Delivered,
        );
        say("design", Direction::Outgoing, "Ok?", Delivery::Sending);
        say(
            "media",
            Direction::Outgoing,
            "Are you there?",
            Delivery::Failed("Couldn't connect to Media Server".into()),
        );
        shared
    }

    /// Enter sends; Alt+Enter and Shift+Enter start a new line instead.
    #[test]
    fn composer_enter_sends_and_alt_or_shift_enter_adds_a_line() {
        use egui::{Event, Key, Modifiers};
        let shared = demo(Appearance::Light);
        let mut app = App::new(shared.clone());
        app.selected = Some("mac".into()); // online, nothing exchanged yet
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(1100.0, 720.0))
            .build_ui(|ui| app.show(ui));
        harness.run_steps(3);
        harness
            .ctx
            .memory_mut(|m| m.request_focus(Id::new(("composer", "mac"))));
        harness.run_steps(2);

        let sent = || -> Vec<String> {
            lock(&shared.messages)
                .iter()
                .filter(|m| m.peer_uuid == "mac")
                .map(|m| m.text.clone())
                .collect()
        };
        harness.event(Event::Text("one".into()));
        harness.run_steps(1);
        harness.key_press_modifiers(Modifiers::ALT, Key::Enter);
        harness.run_steps(1);
        harness.event(Event::Text("two".into()));
        harness.run_steps(1);
        harness.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
        harness.run_steps(1);
        harness.event(Event::Text("three".into()));
        harness.run_steps(1);
        assert!(sent().is_empty(), "new-line keys must not send");

        harness.key_press(Key::Enter);
        harness.run_steps(2);
        assert_eq!(
            sent(),
            ["one
two
three"]
        );
    }

    /// Renders the UI offscreen to PNGs with the app's own CPU renderer.
    /// `cargo test --bin lanshare screenshots -- --ignored`
    #[test]
    #[ignore = "writes PNGs; run on demand"]
    fn screenshots() {
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let cases = [
            ("light-chat", Appearance::Light, Some("office"), None),
            ("dark-chat", Appearance::Dark, Some("office"), None),
            (
                "light-settings-general",
                Appearance::Light,
                Some("office"),
                Some(SettingsTab::General),
            ),
            (
                "dark-settings-network",
                Appearance::Dark,
                Some("office"),
                Some(SettingsTab::Network),
            ),
            (
                "light-settings-appearance",
                Appearance::Light,
                Some("office"),
                Some(SettingsTab::Appearance),
            ),
            (
                "dark-settings-receiving",
                Appearance::Dark,
                Some("office"),
                Some(SettingsTab::Receiving),
            ),
            ("light-welcome", Appearance::Light, None, None),
            ("dark-welcome", Appearance::Dark, None, None),
            // A lone bubble must not stretch to fill the view.
            ("dark-single-bubble", Appearance::Dark, Some("media"), None),
            ("light-empty-chat", Appearance::Light, Some("mac"), None),
            ("light-messages", Appearance::Light, Some("design"), None),
            ("dark-messages", Appearance::Dark, Some("design"), None),
            // Not a settings tab: the "Clear conversation?" confirmation.
            ("dark-clear-confirm", Appearance::Dark, Some("office"), None),
        ];
        for (file, appearance, selected, settings) in cases {
            let shared = demo(appearance);
            let egui_theme = if appearance == Appearance::Dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            };
            let mut app = App::new(shared.clone());
            app.selected = selected.map(String::from);
            if selected.is_none() {
                // Otherwise the pending request would open its conversation.
                app.alerted
                    .extend(lock(&shared.transfers).iter().map(|t| t.id.clone()));
            }
            if file == "dark-clear-confirm" {
                app.confirm_clear = Some(("office".into(), "Office Desktop".into()));
            }
            if let Some(tab) = settings {
                app.apply(vec![Action::OpenSettings], &[]);
                app.settings.as_mut().unwrap().tab = tab;
            }
            let mut harness = egui_kittest::Harness::builder()
                .with_size(vec2(1100.0, 720.0))
                .with_theme(egui_theme)
                .renderer(EguiSoftwareRender::new(ColorFieldOrder::Rgba))
                .build_ui(|ui| app.show(ui));
            // Long renders can exceed the peer timeout; mark everyone fresh.
            for p in lock(&shared.peers)
                .values_mut()
                .filter(|p| p.uuid != "media")
            {
                p.last_seen = Some(Instant::now());
            }
            harness.run_steps(6);
            harness
                .render()
                .unwrap()
                .save(out.join(format!("{file}.png")))
                .unwrap();
        }
    }
}
