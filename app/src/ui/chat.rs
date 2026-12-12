//! The desktop's side of a conversation; what both UIs share is in
//! `lanshare::view`.

use std::path::PathBuf;

use chrono::{DateTime, Local};
use lanshare::model::{Direction, Snapshot, Transfer};
use lanshare::util;
use slint::Color;

use super::icons::fill;
use super::palette::hex;

/// How much of a conversation's stored history is loaded.
#[derive(Default)]
pub struct Conversation {
    pub oldest: Option<DateTime<Local>>,
    /// Older items remain in history.
    pub more: bool,
}

pub enum Click {
    Open(PathBuf),
    Reveal(PathBuf),
}

/// Open a file of a kind that is safe to open, otherwise show it in its
/// folder (a folder is opened). `None` when it isn't there any more. The text
/// is for the tooltip.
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
