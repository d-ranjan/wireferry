//! The desktop's side of a conversation; what both UIs share is in
//! `antarshare::view`.

use std::path::PathBuf;

use antarshare::model::{Direction, Snapshot, Transfer};
use antarshare::util;
use antarshare::view::timeline::{FileType, file_color, file_type};
use chrono::{DateTime, Local};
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
    let t = file_type(title, files);
    let icon = match t {
        FileType::Folder => fill::FOLDER,
        FileType::Pdf => fill::FILE_PDF,
        FileType::Image => fill::FILE_IMAGE,
        FileType::Video => fill::FILE_VIDEO,
        FileType::Audio => fill::FILE_AUDIO,
        FileType::Archive => fill::FILE_ZIP,
        FileType::Document => fill::FILE_DOC,
        FileType::Text => fill::FILE_TEXT,
        FileType::Spreadsheet => fill::FILE_XLS,
        FileType::Code => fill::FILE_CODE,
        FileType::Disc => fill::DISC,
        FileType::Other => fill::FILE,
    };
    (icon, hex(file_color(t)))
}
