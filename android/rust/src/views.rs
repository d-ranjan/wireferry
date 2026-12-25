//! Plain copies of the engine's state, safe for Kotlin to keep. Turning model
//! types into records is all this does; the rules are in `wireferry::view`.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Local};
use wireferry::config::{Accent, Appearance, Config, KeepHistory, Visibility};
use wireferry::model::{Compat, Delivery, Direction, Message, PendingContact, Status, Transfer};
use wireferry::search::{Hit, Query};
use wireferry::secure::pairing::format_number;
use wireferry::secure::{DeviceTrust, Pairing, PairingState};
use wireferry::util;
use wireferry::view::contacts::{Activity, Contact};
use wireferry::view::links::links;
use wireferry::view::search::snippet;
use wireferry::view::timeline::{
    FileType, Rates, day_label, file_color, file_type, friendly_error, kind_label, short_time,
    transfer_detail,
};

/// Where the app keeps its files; see `wireferry::platform::Paths`.
#[derive(uniffi::Record)]
pub struct Paths {
    /// `Context.filesDir`.
    pub data: String,
    pub logs: String,
    /// Shared storage's `Download` folder.
    pub downloads: String,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Unknown,
    Remembered,
    Contact,
    /// It showed another key: confirm it before anything is exchanged.
    Changed,
}

impl From<DeviceTrust> for Trust {
    fn from(t: DeviceTrust) -> Self {
        match t {
            DeviceTrust::Unknown => Trust::Unknown,
            DeviceTrust::Remembered => Trust::Remembered,
            DeviceTrust::Contact => Trust::Contact,
            DeviceTrust::Changed => Trust::Changed,
        }
    }
}

/// Its WireFerry compared with this one.
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Same,
    Older,
    Newer,
}

#[derive(uniffi::Record)]
pub struct DeviceView {
    pub uuid: String,
    pub name: String,
    pub online: bool,
    pub version: Version,
    pub trust: Trust,
    /// Even while its key is changed.
    pub in_contacts: bool,
    pub request: Option<ContactRequestView>,
    /// The latest message or transfer, for the row's second line.
    pub last: Option<ItemView>,
    /// Today's as hours, otherwise the date.
    pub last_time: Option<String>,
    pub unread: u32,
    /// Why sending is refused, e.g. "Ana is offline".
    pub cannot_send: Option<String>,
    /// Why asking to be a contact or confirming its key is refused.
    pub cannot_pair: Option<String>,
}

pub fn device(c: &Contact, rates: &mut Rates) -> DeviceView {
    DeviceView {
        uuid: c.uuid.clone(),
        name: c.name.clone(),
        online: c.online,
        version: match c.compat {
            Compat::Same => Version::Same,
            Compat::Older => Version::Older,
            Compat::Newer => Version::Newer,
        },
        trust: c.trust.into(),
        in_contacts: c.in_contacts,
        request: c.request.as_ref().map(|r| contact_request(&c.uuid, r)),
        last: c.last.as_ref().map(|a| item(a, &c.name, rates)),
        last_time: c.last.as_ref().map(|a| short_time(a.created())),
        unread: c.unread.min(u32::MAX as usize) as u32,
        cannot_send: c.cannot_send(),
        cannot_pair: c.cannot_pair(),
    }
}

#[derive(uniffi::Record)]
pub struct ContactRequestView {
    pub uuid: String,
    pub name: String,
    /// The other device asked.
    pub incoming: bool,
}

pub fn contact_request(uuid: &str, r: &PendingContact) -> ContactRequestView {
    ContactRequestView {
        uuid: uuid.to_string(),
        name: r.name.clone(),
        incoming: r.incoming,
    }
}

#[derive(uniffi::Record)]
pub struct ConversationView {
    pub uuid: String,
    /// Oldest first.
    pub items: Vec<ItemView>,
    /// Older items remain in history: offer Show earlier.
    pub more: bool,
    /// The unread divider goes before the first item created at or after
    /// this (milliseconds since 1970); unread when the conversation opened.
    pub unread_from_ms: Option<i64>,
    pub unread_count: u32,
}

#[derive(uniffi::Enum)]
pub enum ItemView {
    Message(MessageView),
    Transfer(TransferView),
}

/// `peer`: the other device's name.
pub fn item(a: &Activity, peer: &str, rates: &mut Rates) -> ItemView {
    match a {
        Activity::Message(m) => ItemView::Message(message(m)),
        Activity::Transfer(t) => ItemView::Transfer(transfer(t, peer, rates)),
    }
}

/// When, as the conversation shows it.
#[derive(uniffi::Record)]
pub struct When {
    /// Milliseconds since 1970.
    pub ms: i64,
    /// "14:05".
    pub time: String,
    /// "Today", "Yesterday", "3 March 2026": a day label goes above the
    /// first item of each day.
    pub day: String,
}

fn when(t: DateTime<Local>) -> When {
    When {
        ms: t.timestamp_millis(),
        time: t.format("%H:%M").to_string(),
        day: day_label(t.date_naive()),
    }
}

#[derive(uniffi::Enum, Debug, PartialEq, Eq)]
pub enum DeliveryView {
    Sending,
    /// Outgoing: the other device has it. Incoming: received.
    Delivered,
    /// `reason` reads plainly; `detail` is the full text.
    Failed {
        reason: String,
        detail: String,
    },
}

#[derive(uniffi::Record)]
pub struct MessageView {
    pub id: String,
    pub incoming: bool,
    /// Empty once deleted.
    pub text: String,
    /// The web addresses in `text`.
    pub links: Vec<LinkView>,
    pub when: When,
    pub edited: bool,
    /// Shown as "This message was deleted".
    pub deleted: bool,
    pub delivery: DeliveryView,
    pub seen: bool,
}

/// Opens `url` in the browser when tapped (`view::links`).
#[derive(uniffi::Record, Debug, PartialEq, Eq)]
pub struct LinkView {
    pub span: Span,
    pub url: String,
}

fn link_views(text: &str) -> Vec<LinkView> {
    links(text)
        .into_iter()
        .map(|l| LinkView {
            span: span(text, &l.range),
            url: l.url,
        })
        .collect()
}

pub fn message(m: &Message) -> MessageView {
    let deleted = m.is_deleted();
    let text = if deleted { String::new() } else { m.text() };
    MessageView {
        id: m.id.clone(),
        incoming: m.direction == Direction::Incoming,
        links: link_views(&text),
        text,
        when: when(m.created),
        edited: m.is_edited(),
        deleted,
        delivery: match m.delivery() {
            Delivery::Sending => DeliveryView::Sending,
            Delivery::Delivered => DeliveryView::Delivered,
            Delivery::Failed(e) => DeliveryView::Failed {
                reason: friendly_error(&e),
                detail: e,
            },
        },
        seen: m.is_seen(),
    }
}

#[derive(uniffi::Enum, Debug, PartialEq, Eq)]
pub enum TransferStatus {
    /// Scanning the files to send.
    Preparing,
    Connecting,
    /// Waiting for Accept or Decline.
    Waiting,
    Running,
    Done,
    Failed {
        reason: String,
        detail: String,
    },
    Cancelled,
    Declined,
}

/// `view::timeline::FileType`.
#[derive(uniffi::Enum, Debug, PartialEq, Eq)]
pub enum FileKind {
    Folder,
    Pdf,
    Image,
    Video,
    Audio,
    Archive,
    Document,
    Text,
    Spreadsheet,
    Code,
    Disc,
    Other,
}

impl From<FileType> for FileKind {
    fn from(t: FileType) -> Self {
        match t {
            FileType::Folder => FileKind::Folder,
            FileType::Pdf => FileKind::Pdf,
            FileType::Image => FileKind::Image,
            FileType::Video => FileKind::Video,
            FileType::Audio => FileKind::Audio,
            FileType::Archive => FileKind::Archive,
            FileType::Document => FileKind::Document,
            FileType::Text => FileKind::Text,
            FileType::Spreadsheet => FileKind::Spreadsheet,
            FileType::Code => FileKind::Code,
            FileType::Disc => FileKind::Disc,
            FileType::Other => FileKind::Other,
        }
    }
}

#[derive(uniffi::Record)]
pub struct TransferView {
    pub id: String,
    pub peer_uuid: String,
    pub incoming: bool,
    /// The file's or folder's name.
    pub title: String,
    /// "PDF", "96 files".
    pub kind: String,
    /// For its icon and colour.
    pub file_type: FileKind,
    /// Its colour, as on the PC (RGB).
    pub file_color: u32,
    /// The line under the name, as on the PC: "Waiting for Ana…",
    /// "12 MB of 40 MB  ·  9s left", "PDF  ·  40 MB  ·  4.2s".
    pub detail: String,
    pub files: u64,
    pub status: TransferStatus,
    pub done: u64,
    pub total: u64,
    /// Bytes per second over the whole transfer, once done.
    pub speed: Option<f64>,
    /// While running, once there is enough to estimate.
    pub seconds_left: Option<u64>,
    /// Where a received transfer was put.
    pub location: Option<String>,
    /// Opening it with a tap is safe (documents and media); anything else,
    /// APKs included, is only shown in its folder.
    pub opens_safely: bool,
    /// Shown as "This message was deleted".
    pub deleted: bool,
    pub seen: bool,
    pub when: When,
}

pub fn transfer(t: &Transfer, peer: &str, rates: &mut Rates) -> TransferView {
    let s = t.snapshot();
    let seconds_left = (s.status == Status::Running)
        .then(|| rates.eta(&t.id, s.done, s.total))
        .flatten()
        .map(|d| d.as_secs());
    let speed = (s.status == Status::Done).then(|| s.speed()).flatten();
    let location = s.location.as_deref().map(path_string);
    let opens_safely = s.location.as_deref().is_some_and(util::opens_safely);
    let incoming = t.direction == Direction::Incoming;
    TransferView {
        id: t.id.clone(),
        peer_uuid: t.peer_uuid.clone(),
        incoming,
        file_type: file_type(&s.title, s.files).into(),
        file_color: file_color(file_type(&s.title, s.files)),
        detail: transfer_detail(&s, !incoming, peer, seconds_left.map(Duration::from_secs)),
        kind: kind_label(&s.title, s.files),
        title: s.title,
        files: s.files as u64,
        status: match s.status {
            Status::Preparing => TransferStatus::Preparing,
            Status::Connecting => TransferStatus::Connecting,
            Status::Pending => TransferStatus::Waiting,
            Status::Running => TransferStatus::Running,
            Status::Done => TransferStatus::Done,
            Status::Failed(e) => TransferStatus::Failed {
                reason: friendly_error(&e),
                detail: e,
            },
            Status::Cancelled => TransferStatus::Cancelled,
            Status::Declined => TransferStatus::Declined,
        },
        done: s.done,
        total: s.total,
        speed,
        seconds_left,
        location,
        opens_safely,
        deleted: t.is_deleted(),
        seen: t.is_seen(),
        when: when(t.created),
    }
}

#[derive(uniffi::Enum, Debug, PartialEq, Eq)]
pub enum PairingStep {
    Connecting,
    /// The other device asked: show this number until they type it.
    Showing {
        number: String,
    },
    /// The other device shows a number: type it here.
    Typing {
        tries_left: u8,
        wrong: bool,
    },
    Checking,
    Confirmed,
    Failed {
        reason: String,
    },
}

#[derive(uniffi::Record)]
pub struct PairingView {
    pub uuid: String,
    pub name: String,
    /// The other device asked (this one shows the number).
    pub incoming: bool,
    pub step: PairingStep,
}

/// `None` once closed.
pub fn pairing(p: &Pairing) -> Option<PairingView> {
    let step = match p.state() {
        PairingState::Connecting => PairingStep::Connecting,
        PairingState::Showing(n) => PairingStep::Showing {
            number: format_number(n),
        },
        PairingState::Typing { tries_left, wrong } => PairingStep::Typing { tries_left, wrong },
        PairingState::Checking => PairingStep::Checking,
        PairingState::Confirmed => PairingStep::Confirmed,
        PairingState::Failed(reason) => PairingStep::Failed { reason },
        PairingState::Dismissed => return None,
    };
    Some(PairingView {
        uuid: p.peer_uuid.clone(),
        name: p.peer_name.clone(),
        incoming: p.incoming,
        step,
    })
}

/// The devices screen's top: this phone, warnings, being found.
#[derive(uniffi::Record)]
pub struct HomeView {
    pub name: String,
    /// E.g. a port that couldn't be used.
    pub warnings: Vec<String>,
    /// Only contacts can see this phone (Settings).
    pub only_contacts: bool,
    /// While "Let people find me" runs: seconds left.
    pub findable_seconds: Option<u64>,
    /// Transfers not finished yet (waiting ones included): the app keeps
    /// running, and Wi-Fi awake, while there are any.
    pub running_transfers: u32,
    /// Settings → Appearance, for the app's colours.
    pub appearance: AppearanceView,
    /// The accent colour, 0xRRGGBB.
    pub accent: u32,
    /// The line under this phone's name, as on the PC ("Ready to share").
    pub status: StatusView,
    pub status_text: String,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusView {
    CantReceive,
    NoNetwork,
    Ready,
}

impl From<wireferry::view::status::Status> for StatusView {
    fn from(s: wireferry::view::status::Status) -> Self {
        use wireferry::view::status::Status;
        match s {
            Status::CantReceive => StatusView::CantReceive,
            Status::NoNetwork => StatusView::NoNetwork,
            Status::Ready => StatusView::Ready,
        }
    }
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearanceView {
    /// As the phone is set.
    System,
    Light,
    Dark,
}

impl From<Appearance> for AppearanceView {
    fn from(a: Appearance) -> Self {
        match a {
            Appearance::System => Self::System,
            Appearance::Light => Self::Light,
            Appearance::Dark => Self::Dark,
        }
    }
}

impl From<AppearanceView> for Appearance {
    fn from(a: AppearanceView) -> Self {
        match a {
            AppearanceView::System => Self::System,
            AppearanceView::Light => Self::Light,
            AppearanceView::Dark => Self::Dark,
        }
    }
}

/// One of the PC's accent colours.
#[derive(uniffi::Record)]
pub struct AccentView {
    /// "Cyan", also what `SettingsView::accent` holds.
    pub label: String,
    /// 0xRRGGBB.
    pub rgb: u32,
}

pub fn accents() -> Vec<AccentView> {
    Accent::ALL
        .iter()
        .map(|a| AccentView {
            label: a.label().to_string(),
            rgb: a.rgb(),
        })
        .collect()
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    No,
    Day,
    Week,
    Month,
    Quarter,
    Year,
    Forever,
}

impl From<KeepHistory> for Keep {
    fn from(k: KeepHistory) -> Self {
        match k {
            KeepHistory::No => Keep::No,
            KeepHistory::Day => Keep::Day,
            KeepHistory::Week => Keep::Week,
            KeepHistory::Month => Keep::Month,
            KeepHistory::Quarter => Keep::Quarter,
            KeepHistory::Year => Keep::Year,
            KeepHistory::Forever => Keep::Forever,
        }
    }
}

impl From<Keep> for KeepHistory {
    fn from(k: Keep) -> Self {
        match k {
            Keep::No => KeepHistory::No,
            Keep::Day => KeepHistory::Day,
            Keep::Week => KeepHistory::Week,
            Keep::Month => KeepHistory::Month,
            Keep::Quarter => KeepHistory::Quarter,
            Keep::Year => KeepHistory::Year,
            Keep::Forever => KeepHistory::Forever,
        }
    }
}

#[derive(uniffi::Record)]
pub struct AboutView {
    pub version: String,
    pub protocol: String,
    /// This phone's ID, as other devices know it.
    pub device_id: String,
}

/// Part of a text, in UTF-16 units (Kotlin's string indices).
#[derive(uniffi::Record, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

/// `range`: bytes of `text`.
fn span(text: &str, range: &std::ops::Range<usize>) -> Span {
    let units = |byte: usize| text[..byte].encode_utf16().count() as u32;
    Span {
        start: units(range.start),
        end: units(range.end),
    }
}

#[derive(uniffi::Record)]
pub struct HitView {
    pub id: String,
    pub when: When,
    /// "You: lunch at one?", "File: menu.pdf" (`view::search::snippet`).
    pub line: String,
    /// The search words in `line`.
    pub marks: Vec<Span>,
}

#[derive(uniffi::Record)]
pub struct SearchView {
    /// Newest first.
    pub hits: Vec<HitView>,
    /// Only the newest `hits.len()` are listed.
    pub more: bool,
}

pub fn hit(h: &Hit, query: &Query) -> HitView {
    let (line, ranges) = snippet(h, query);
    HitView {
        id: h.id.clone(),
        when: when(h.created),
        marks: ranges.iter().map(|r| span(&line, r)).collect(),
        line,
    }
}

/// The settings the phone shows; the others keep their values.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SettingsView {
    pub name: String,
    pub download_dir: String,
    pub ask_before_receiving: bool,
    /// Ask before receiving from a device that isn't a contact.
    pub ask_unverified: bool,
    pub only_contacts: bool,
    /// Replace files with the same name instead of numbering the new one.
    pub overwrite: bool,
    pub keep_history: Keep,
    pub discovery_port: u16,
    pub transfer_port: u16,
    /// For new messages and incoming files.
    pub sound: bool,
    /// Seconds between announcements, 1 to 60.
    pub announce_seconds: u32,
    /// Seconds of silence before a device shows offline, 2 to 600.
    pub offline_seconds: u32,
    pub appearance: AppearanceView,
    /// An `AccentView::label`.
    pub accent: String,
}

pub fn settings(c: &Config) -> SettingsView {
    SettingsView {
        name: c.name.clone(),
        download_dir: path_string(&c.download_dir),
        ask_before_receiving: c.ask_before_receiving,
        ask_unverified: c.ask_unverified,
        only_contacts: c.visible_to == Visibility::Contacts,
        overwrite: c.overwrite,
        keep_history: c.keep_history.into(),
        discovery_port: c.discovery_port,
        transfer_port: c.transfer_port,
        sound: c.sound,
        announce_seconds: c.announce_interval.min(u32::MAX as u64) as u32,
        offline_seconds: c.offline_after.min(u32::MAX as u64) as u32,
        appearance: c.appearance.into(),
        accent: c.accent.label().to_string(),
    }
}

/// A blank name or folder keeps the current one; ports below 1024 aren't used.
pub fn apply_settings(s: &SettingsView, c: &mut Config) {
    let name = s.name.trim();
    if !name.is_empty() {
        c.name = name.to_string();
    }
    let dir = s.download_dir.trim();
    if !dir.is_empty() {
        c.download_dir = dir.into();
    }
    c.ask_before_receiving = s.ask_before_receiving;
    c.ask_unverified = s.ask_unverified;
    c.visible_to = if s.only_contacts {
        Visibility::Contacts
    } else {
        Visibility::Everyone
    };
    c.overwrite = s.overwrite;
    c.keep_history = s.keep_history.into();
    c.discovery_port = s.discovery_port.max(1024);
    c.transfer_port = s.transfer_port.max(1024);
    c.sound = s.sound;
    // The PC's limits.
    c.announce_interval = s.announce_seconds.clamp(1, 60).into();
    c.offline_after = s.offline_seconds.clamp(2, 600).into();
    c.appearance = s.appearance.into();
    if let Some(a) = Accent::ALL.iter().find(|a| a.label() == s.accent) {
        c.accent = *a;
    }
}

/// Something new, for a notification while the app isn't in front.
#[derive(uniffi::Enum, Debug, PartialEq, Eq)]
pub enum Arrival {
    Message {
        uuid: String,
        name: String,
        id: String,
        text: String,
    },
    /// Files coming in; `waiting` for Accept or Decline.
    Transfer {
        uuid: String,
        name: String,
        id: String,
        title: String,
        waiting: bool,
    },
    ContactRequest {
        uuid: String,
        name: String,
    },
    /// The other device asks to confirm its key: show the number.
    Pairing {
        uuid: String,
        name: String,
    },
    /// A key was confirmed.
    Confirmed {
        uuid: String,
        name: String,
    },
}

pub fn path_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_placed_in_utf16_units() {
        let found = link_views("😀é www.a.org.");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].span, Span { start: 4, end: 13 });
        assert_eq!(found[0].url, "https://www.a.org");
    }

    #[test]
    fn settings_come_back_as_saved_within_the_pcs_limits() {
        let mut c = Config::default();
        let mut s = settings(&c);
        s.sound = false;
        s.announce_seconds = 500;
        s.offline_seconds = 0;
        s.appearance = AppearanceView::Dark;
        s.accent = "Purple".into();
        apply_settings(&s, &mut c);
        let back = settings(&c);
        assert!(!back.sound);
        assert_eq!((back.announce_seconds, back.offline_seconds), (60, 2));
        assert_eq!(back.appearance, AppearanceView::Dark);
        assert_eq!(back.accent, "Purple");
        // An unknown colour keeps the current one.
        s.accent = "Teal".into();
        apply_settings(&s, &mut c);
        assert_eq!(c.accent, Accent::Purple);
    }
}
