//! What a conversation shows: its items in order, the unread divider, the
//! time left of a transfer, and the plain texts for dates, kinds and errors.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate};

use super::contacts::Activity;
use crate::model::{Direction, Shared, Snapshot, Status, lock};
use crate::util;

/// Unread items when a conversation was opened (shown as a divider).
pub struct UnreadMarker {
    pub uuid: String,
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

/// What is in memory, oldest first.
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
    /// The time left; `None` while it is too early to say.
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

/// The full text stays in the tooltip.
pub fn friendly_error(msg: &str) -> String {
    // The path may come from a PC with the other kind of slashes.
    let file_name = |path: &str| {
        let path = path.trim().trim_end_matches(['/', '\\']);
        path.rsplit(['/', '\\'])
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or(path)
            .to_string()
    };
    if let Some(rest) = msg.strip_prefix("Couldn't connect to ") {
        return format!("Couldn't reach {}", rest.split(": ").next().unwrap_or(rest));
    }
    if msg.contains(crate::proto::VERSION_MISMATCH) {
        return format!("{} versions differ. Update it on both PCs.", crate::NAME);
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

/// What a transfer holds, for its icon and colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileType {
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

/// By the name's extension; several files are a folder.
pub fn file_type(title: &str, files: usize) -> FileType {
    if files > 1 {
        return FileType::Folder;
    }
    let ext = title
        .rsplit_once('.')
        .filter(|(stem, e)| !stem.is_empty() && (1..=4).contains(&e.len()))
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => FileType::Pdf,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "svg" => FileType::Image,
        "mp4" | "mkv" | "mov" | "avi" | "webm" => FileType::Video,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => FileType::Audio,
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" => FileType::Archive,
        "doc" | "docx" | "odt" | "rtf" => FileType::Document,
        "txt" | "md" | "log" => FileType::Text,
        "xls" | "xlsx" | "ods" | "csv" => FileType::Spreadsheet,
        "rs" | "py" | "js" | "ts" | "c" | "cpp" | "h" | "java" | "go" | "html" | "css" | "json" => {
            FileType::Code
        }
        "iso" | "img" | "dmg" => FileType::Disc,
        _ => FileType::Other,
    }
}

/// Its colour in both apps (RGB).
pub fn file_color(t: FileType) -> u32 {
    match t {
        FileType::Folder => 0xf0a030,
        FileType::Pdf => 0xe5534b,
        FileType::Image => 0x3fa3e0,
        FileType::Video => 0x9b59d0,
        FileType::Audio => 0xe8890c,
        FileType::Archive => 0xb5835a,
        FileType::Document => 0x4a7fe0,
        FileType::Text => 0x6b7c8a,
        FileType::Spreadsheet => 0x2e9d5b,
        FileType::Code => 0x0aa5b8,
        FileType::Disc => 0x7f8c8d,
        FileType::Other => 0x00a884,
    }
}

/// The line under a transfer's name: what it is doing, its progress while
/// it runs, otherwise its kind, size and (once done) how long it took.
/// `peer` is the other device's name.
pub fn transfer_detail(s: &Snapshot, out: bool, peer: &str, eta: Option<Duration>) -> String {
    match &s.status {
        Status::Preparing => "Preparing…".to_string(),
        Status::Connecting if out => format!("Waiting for {peer}…"),
        Status::Connecting => "Starting…".to_string(),
        Status::Running => {
            let mut line = format!(
                "{} of {}",
                util::format_bytes(s.done),
                util::format_bytes(s.total)
            );
            if let Some(eta) = eta {
                line += &format!("  ·  {} left", util::format_duration(eta));
            }
            line
        }
        _ => {
            let mut line = format!(
                "{}  ·  {}",
                kind_label(&s.title, s.files),
                util::format_bytes(s.total)
            );
            if s.status == Status::Done && !s.elapsed.is_zero() {
                // Not "0.0s" for one that was over at once.
                let took = s.elapsed.max(Duration::from_millis(100));
                line += &format!("  ·  {}", util::format_duration(took));
            }
            line
        }
    }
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
            friendly_error("Couldn't read /home/ana/file.txt: Permission denied"),
            "Couldn't read file.txt"
        );
        assert_eq!(
            friendly_error("Couldn't connect to Laptop: timed out"),
            "Couldn't reach Laptop"
        );
    }
}
