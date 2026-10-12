//! The conversation as data: what is loaded, the unread divider, and how
//! transfers are described.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate};
use lanshare::model::{Direction, Shared, Snapshot, Transfer, lock};
use lanshare::util;
use slint::Color;

use super::contacts::Activity;
use super::icons::fill;
use super::palette::hex;

/// How much of a conversation's stored history is loaded.
#[derive(Default)]
pub struct Conversation {
    /// Creation time of the oldest loaded item from the database.
    pub oldest: Option<DateTime<Local>>,
    /// Older items remain in the database.
    pub more: bool,
}

/// Unread items when a conversation was opened (shown as a divider).
pub struct UnreadMarker {
    pub uuid: String,
    /// Creation time of the first unread item.
    pub first: Option<DateTime<Local>>,
    pub count: usize,
}

impl UnreadMarker {
    pub fn new(shared: &Shared, uuid: &str) -> Self {
        let unread: Vec<DateTime<Local>> = timeline(shared, uuid)
            .iter()
            .filter(|item| match item {
                Activity::Transfer(t) => t.direction == Direction::Incoming && !t.is_seen(),
                Activity::Message(m) => m.direction == Direction::Incoming && !m.is_seen(),
            })
            .map(Activity::created)
            .collect();
        Self {
            uuid: uuid.to_string(),
            first: unread.first().copied(),
            count: unread.len(),
        }
    }
}

/// Everything exchanged with a device that is in memory, oldest first.
pub fn timeline(shared: &Shared, uuid: &str) -> Vec<Activity> {
    let mut timeline: Vec<Activity> = lock(&shared.transfers)
        .iter()
        .filter(|t| t.peer_uuid == uuid)
        .map(|t| Activity::Transfer(t.clone()))
        .collect();
    timeline.extend(
        lock(&shared.messages)
            .iter()
            .filter(|m| m.peer_uuid == uuid)
            .map(|m| Activity::Message(m.clone())),
    );
    timeline.sort_by_key(Activity::created);
    timeline
}

pub fn day_label(day: NaiveDate) -> String {
    let today = Local::now().date_naive();
    if day == today {
        "Today".into()
    } else if today.pred_opt() == Some(day) {
        "Yesterday".into()
    } else {
        day.format("%-d %B %Y").to_string()
    }
}

/// The time in the device list: today's as hours, otherwise the date.
pub fn short_time(t: DateTime<Local>) -> String {
    if t.date_naive() == Local::now().date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%d/%m/%y").to_string()
    }
}

/// Recent transfer speeds, for the time-left estimate.
#[derive(Default)]
pub struct Rates(HashMap<String, Rate>);

/// Progress is bursty (whole chunks arrive at once), so the speed is taken
/// over the last few seconds and smoothed again, and the estimate only
/// changes about once a second.
struct Rate {
    /// (when, bytes done) over the last `WINDOW`.
    samples: VecDeque<(Instant, u64)>,
    bps: f64,
    shown: Option<(Instant, Duration)>,
}

const WINDOW: Duration = Duration::from_secs(10);
/// No estimate before this much has been seen.
const MIN_SPAN: Duration = Duration::from_secs(3);

impl Rates {
    /// The time left for a transfer with `total` bytes of which `done` are
    /// done; `None` while it is too early to say.
    pub fn eta(&mut self, id: &str, done: u64, total: u64) -> Option<Duration> {
        let now = Instant::now();
        let r = self.0.entry(id.to_string()).or_insert_with(|| Rate {
            samples: VecDeque::new(),
            bps: 0.0,
            shown: None,
        });
        if r.samples
            .back()
            .is_none_or(|(t, _)| now.duration_since(*t) >= Duration::from_millis(250))
        {
            r.samples.push_back((now, done));
            while r
                .samples
                .front()
                .is_some_and(|(t, _)| now.duration_since(*t) > WINDOW)
            {
                r.samples.pop_front();
            }
            let (t0, b0) = *r.samples.front()?;
            let span = now.duration_since(t0);
            if span >= MIN_SPAN {
                let instant = done.saturating_sub(b0) as f64 / span.as_secs_f64();
                r.bps = if r.bps == 0.0 {
                    instant
                } else {
                    r.bps * 0.8 + instant * 0.2
                };
            }
        }
        if r.bps <= 0.0 {
            return None;
        }
        // Keep showing the same estimate for a second, counting down.
        let fresh = Duration::from_secs_f64(total.saturating_sub(done) as f64 / r.bps);
        match r.shown {
            Some((at, shown)) if now.duration_since(at) < Duration::from_secs(1) => Some(shown),
            _ => {
                r.shown = Some((now, fresh));
                Some(fresh)
            }
        }
    }
}

/// What clicking a finished transfer does.
pub enum Click {
    Open(PathBuf),
    Reveal(PathBuf),
}

/// What clicking a finished transfer does: open a file of a kind that is safe
/// to open, otherwise show it in its folder (a folder is opened). `None` when
/// it isn't there any more. The text is for the tooltip.
pub fn click_action(t: &Transfer, s: &Snapshot) -> Option<(Click, &'static str)> {
    let path = match t.direction {
        Direction::Incoming => s.location.clone()?,
        Direction::Outgoing => match t.sources.as_slice() {
            [one] => one.clone(),
            _ => return None,
        },
    };
    if path.is_dir() {
        Some((Click::Open(path), "Click to open the folder"))
    } else if path.is_file() {
        if util::opens_safely(&path) {
            Some((Click::Open(path), "Click to open"))
        } else {
            Some((Click::Reveal(path), "Click to show in its folder"))
        }
    } else {
        None
    }
}

/// "PDF", "ISO", "96 files"…, for a document's detail line.
pub fn kind_label(title: &str, files: usize) -> String {
    if files > 1 {
        return format!("{files} files");
    }
    title
        .rsplit_once('.')
        .filter(|(stem, e)| !stem.is_empty() && (1..=5).contains(&e.len()))
        .map(|(_, e)| e.to_ascii_uppercase())
        .unwrap_or_else(|| "File".into())
}

/// Filled Phosphor icon and colour for a transfer's file type.
pub fn file_kind(title: &str, files: usize) -> (&'static str, Color) {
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

/// Plain-language version of an engine error (the full text stays in the tooltip).
pub fn friendly_error(msg: &str) -> String {
    let file_name = |path: &str| {
        std::path::Path::new(path.trim())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.trim().to_string())
    };
    if let Some(rest) = msg.strip_prefix("Couldn't connect to ") {
        return format!("Couldn't reach {}", rest.split(": ").next().unwrap_or(rest));
    }
    if msg.contains(lanshare::proto::VERSION_MISMATCH) {
        return "LANShare versions differ. Update it on both PCs.".into();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_errors_read_plainly() {
        assert_eq!(kind_label("report.pdf", 1), "PDF");
        assert_eq!(kind_label("photos", 96), "96 files");
        assert_eq!(kind_label(".bashrc", 1), "File");
        assert_eq!(
            friendly_error("Couldn't read C:\\dir\\file.txt: Access is denied."),
            "Couldn't read file.txt"
        );
        assert_eq!(
            friendly_error("Couldn't connect to Laptop: timed out"),
            "Couldn't reach Laptop"
        );
    }
}
