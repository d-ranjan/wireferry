//! Shared folders ("co-work") in the conversation: a button in the header,
//! one chip per shared folder, banners for requests, and a panel with the
//! folder's files and old versions.
//!
//! Like the rest of the UI these modules only draw and report what the user
//! did as [`CoworkAction`]s; [`App::apply_cowork`] carries them out.

mod dialogs;
mod header;
mod panel;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use lanshare::cowork::{Engine, FileView, Folder, SyncState, VersionView};
use lanshare::secure::DeviceTrust;
use lanshare::util;

pub use dialogs::{accept_modal, stop_modal};
pub use header::{banners, chips};

use super::contacts::Contact;
use super::{Action, App};

/// What the person did with shared folders.
pub enum CoworkAction {
    /// Pick a folder to work on together with this device.
    Share(String),
    OpenPanel(String),
    ClosePanel,
    /// Ask where an accepted folder should go.
    Accept(String),
    /// Choose another place in the accept dialog.
    PickAcceptPath,
    ConfirmAccept,
    CancelAccept,
    Decline(String),
    /// Withdraw a request the other PC hasn't answered.
    CancelOffer(String),
    /// Ask before stopping (folder id, name).
    AskStop(String, String),
    Stop(String),
    CancelStop,
    /// Edit files anyway while the other PC is away.
    Unlock(String),
    ApproveDeletes(String),
    KeepFiles(String),
    Restore(String, i64),
    OpenVersion(String, i64),
}

/// The accept dialog: where the folder from `from` will be saved.
pub struct AcceptDialog {
    pub id: String,
    pub folder: String,
    pub from: String,
    pub path: PathBuf,
}

/// Widget state of the shared-folder parts.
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
    fn lists(&mut self, folder: &Folder) -> (&[FileView], &[VersionView]) {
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
    fn refresh(&mut self) {
        self.cache = None;
    }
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

/// How a chip is coloured.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Quiet,
    Busy,
    Notice,
    Problem,
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl App {
    pub(super) fn cowork_engine(&self) -> Option<Arc<Engine>> {
        self.shared.cowork.get().cloned()
    }

    pub(super) fn apply_cowork(&mut self, action: CoworkAction, contacts: &[Contact]) {
        let Some(engine) = self.cowork_engine() else {
            return;
        };
        match action {
            CoworkAction::Share(uuid) => {
                let Some(c) = contacts.iter().find(|c| c.uuid == uuid) else {
                    return;
                };
                if let Some(why) = c.cannot_pair() {
                    self.show_toast(why);
                    return;
                }
                if c.trust != DeviceTrust::Contact {
                    // Folders are only shared with contacts.
                    let name = &c.name;
                    if c.trust == DeviceTrust::Changed {
                        self.show_toast(format!("Confirm {name} again first"));
                    } else if c.request.is_some() {
                        self.show_toast(format!(
                            "Waiting for {name} to accept your contact request"
                        ));
                    } else {
                        let c = c.clone();
                        self.add_contact(&c);
                        self.show_toast(format!(
                            "Sent {name} a contact request. Share the folder once it's accepted."
                        ));
                    }
                    return;
                }
                let picked = rfd::FileDialog::new()
                    .set_title(format!("Work on a folder together with {}", c.name))
                    .pick_folder();
                if let Some(path) = picked
                    && let Err(e) = engine.share(&uuid, &path)
                {
                    self.show_toast(e);
                }
            }
            CoworkAction::OpenPanel(id) => {
                self.search = None;
                self.cowork.refresh();
                self.cowork.panel = Some(id);
            }
            CoworkAction::ClosePanel => self.cowork.panel = None,
            CoworkAction::Accept(id) => {
                let found = engine.all_requests().into_iter().find(|(_, r)| r.id == id);
                if let Some((peer, request)) = found {
                    self.cowork.accept = Some(AcceptDialog {
                        path: engine.default_path(&request.name),
                        folder: request.name,
                        from: engine.peer_name(&peer),
                        id,
                    });
                }
            }
            CoworkAction::PickAcceptPath => {
                if let Some(dialog) = &mut self.cowork.accept {
                    let picked = rfd::FileDialog::new()
                        .set_title(format!("Where should {} go?", dialog.folder))
                        .pick_folder();
                    if let Some(path) = picked {
                        dialog.path = path;
                    }
                }
            }
            CoworkAction::ConfirmAccept => {
                if let Some(dialog) = self.cowork.accept.take()
                    && let Err(e) = engine.accept(&dialog.id, &dialog.path)
                {
                    self.show_toast(e);
                }
            }
            CoworkAction::CancelAccept => self.cowork.accept = None,
            CoworkAction::Decline(id) | CoworkAction::CancelOffer(id) => engine.stop(&id),
            CoworkAction::AskStop(id, name) => self.cowork.stop = Some((id, name)),
            CoworkAction::Stop(id) => {
                engine.stop(&id);
                self.cowork.stop = None;
                if self.cowork.panel.as_deref() == Some(id.as_str()) {
                    self.cowork.panel = None;
                }
            }
            CoworkAction::CancelStop => self.cowork.stop = None,
            CoworkAction::Unlock(id) => {
                if let Some(f) = engine.folder(&id) {
                    f.unlock();
                }
            }
            CoworkAction::ApproveDeletes(id) => {
                if let Some(f) = engine.folder(&id) {
                    f.approve_deletes();
                }
            }
            CoworkAction::KeepFiles(id) => {
                if let Some(f) = engine.folder(&id) {
                    f.decline_deletes();
                }
            }
            CoworkAction::Restore(folder, version) => {
                if let Some(f) = engine.folder(&folder) {
                    f.restore(version);
                    self.cowork.refresh();
                }
            }
            CoworkAction::OpenVersion(folder, version) => {
                if let Some(path) = engine.folder(&folder).and_then(|f| f.version_path(version)) {
                    util::open(&path);
                }
            }
        }
    }

    /// Short messages from the engine (a request was declined...) as toasts.
    pub(super) fn show_cowork_notices(&mut self) {
        let toasts = std::mem::take(&mut *lanshare::model::lock(&self.shared.toasts));
        if !toasts.is_empty() {
            self.show_toast(toasts.join(
                "
",
            ));
        }
        if let Some(engine) = self.cowork_engine() {
            let notices = engine.take_notices();
            if !notices.is_empty() {
                self.show_toast(notices.join("\n"));
            }
        }
    }
}

/// Wrap a co-work action for the main action list.
pub(super) fn act(action: CoworkAction) -> Action {
    Action::Cowork(action)
}
