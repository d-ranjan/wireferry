//! Files the Android app's pickers gave. Without All files access they have no
//! path, only a `content://` URI that Android opens for the app (see
//! `docs/android.md#choosing-what-to-send`). A transfer's sources keep such a
//! URI where a PC has a path.

use std::fs::File;
use std::io;
use std::path::Path;

pub struct PickedItem {
    pub uri: String,
    pub name: String,
    pub dir: bool,
    /// In bytes; 0 for a folder.
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: Option<i64>,
}

/// Implemented by the app. `PermissionDenied` when Android no longer lets it
/// read what was picked.
pub trait PickedFiles: Send + Sync {
    fn describe(&self, uri: &str) -> io::Result<PickedItem>;
    /// What is directly in a picked folder, or in a folder inside one.
    fn list(&self, uri: &str) -> io::Result<Vec<PickedItem>>;
    /// At its start, and seekable.
    fn open(&self, uri: &str) -> io::Result<File>;
}

/// The URI, when that is what `source` is.
pub fn uri(source: &Path) -> Option<&str> {
    source.to_str().filter(|s| s.starts_with("content://"))
}

/// As part of an item's path. An app may call its files anything.
pub(crate) fn safe_name(name: &str) -> String {
    match name.trim() {
        "" | "." | ".." => "_".into(),
        n => n.replace(['/', '\\', '\0'], "_"),
    }
}
