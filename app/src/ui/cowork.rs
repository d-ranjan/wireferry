use std::path::PathBuf;
use std::time::Instant;

use antarshare::cowork::{FileView, Folder, SyncState, VersionView};

pub struct AcceptDialog {
    pub id: String,
    pub folder: String,
    pub from: String,
    pub path: PathBuf,
}

#[derive(Default)]
pub struct CoworkUi {
    pub panel: Option<String>,
    pub accept: Option<AcceptDialog>,
    /// Stopping waits for a yes: (folder id, name).
    pub stop: Option<(String, String)>,
    cache: Option<PanelCache>,
}

/// Read from the database at most once a second.
struct PanelCache {
    folder: String,
    at: Instant,
    files: Vec<FileView>,
    versions: Vec<VersionView>,
}

impl CoworkUi {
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

    /// E.g. after Restore.
    pub fn refresh(&mut self) {
        self.cache = None;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Quiet,
    Busy,
    Notice,
    Problem,
}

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
