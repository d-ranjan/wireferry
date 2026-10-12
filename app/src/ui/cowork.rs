//! Shared folders ("co-work") in the conversation, as data: the open panel,
//! its dialogs, and how a folder's state is put in words. See docs/cowork.md.

use std::path::PathBuf;
use std::time::Instant;

use lanshare::cowork::{FileView, Folder, SyncState, VersionView};

/// The accept dialog: where the folder from `from` will be saved.
pub struct AcceptDialog {
    pub id: String,
    pub folder: String,
    pub from: String,
    pub path: PathBuf,
}

/// The state of the shared-folder parts of the window.
#[derive(Default)]
pub struct CoworkUi {
    /// The folder whose panel is open.
    pub panel: Option<String>,
    pub accept: Option<AcceptDialog>,
    /// Stopping waits for a yes (folder id, name).
    pub stop: Option<(String, String)>,
    cache: Option<PanelCache>,
}

/// The panel's lists, read from the database at most once a second.
struct PanelCache {
    folder: String,
    at: Instant,
    files: Vec<FileView>,
    versions: Vec<VersionView>,
}

impl CoworkUi {
    /// The files and versions of `folder`, fresh enough.
    pub fn lists(&mut self, folder: &Folder) -> (&[FileView], &[VersionView]) {
        let stale = self
            .cache
            .as_ref()
            .is_none_or(|c| c.folder != folder.id || c.at.elapsed().as_millis() > 1000);
        if stale {
            self.cache = Some(PanelCache {
                folder: folder.id.clone(),
                at: Instant::now(),
                files: folder.files(),
                versions: folder.versions(),
            });
        }
        let c = self.cache.as_ref().expect("filled above");
        (&c.files, &c.versions)
    }

    /// Show the lists again right away (after Restore, say).
    pub fn refresh(&mut self) {
        self.cache = None;
    }
}

/// How a chip is coloured.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Quiet,
    Busy,
    Notice,
    Problem,
}

/// The header text of a folder: what is going on with it, in a few words.
pub fn headline(folder: &Folder, peer_name: &str) -> (String, Tone) {
    let view = folder.view();
    let name = &folder.name;
    if let Some(file) = view.remote_editing.first() {
        let who = if view.both_editing.is_empty() {
            format!("{peer_name} is editing")
        } else {
            "both of you are editing".to_string()
        };
        return (format!("{} · {who}", file_name(file)), Tone::Notice);
    }
    let (text, tone) = match view.state {
        SyncState::Missing => ("Folder not found".to_string(), Tone::Problem),
        SyncState::Offline if folder.has_marks() => {
            (format!("{peer_name}'s PC is offline"), Tone::Notice)
        }
        SyncState::Offline => ("Offline".to_string(), Tone::Quiet),
        SyncState::Syncing(0) => ("Syncing".to_string(), Tone::Busy),
        SyncState::Syncing(1) => ("Syncing 1 file".to_string(), Tone::Busy),
        SyncState::Syncing(n) => (format!("Syncing {n} files"), Tone::Busy),
        SyncState::UpToDate => ("Up to date".to_string(), Tone::Quiet),
    };
    let tone = if view.attention.is_empty() {
        tone
    } else {
        Tone::Notice
    };
    (format!("{name} · {text}"), tone)
}

pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
