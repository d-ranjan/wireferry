//! What the tray announces while the window is hidden: each request and
//! message once. Shared by the Windows and Linux trays.

use std::collections::HashSet;

use chrono::{DateTime, Local};

use crate::model::{Direction, Shared, Status, lock};

/// One notification: its title (the device's name), its text, and the
/// device whose conversation clicking it opens.
pub struct Notice {
    pub title: String,
    pub text: String,
    pub peer: String,
}

pub struct Announcer {
    /// Items already announced (or seen while the window was shown).
    known: HashSet<String>,
    /// Messages older than this are from history and never announced.
    started: DateTime<Local>,
}

impl Default for Announcer {
    fn default() -> Self {
        Self::new()
    }
}

impl Announcer {
    pub fn new() -> Self {
        Self {
            known: HashSet::new(),
            started: Local::now(),
        }
    }

    /// What arrived since the last call, as one notice (the newest, with
    /// "+n more"). Everything is marked known either way, so what arrives
    /// while the window is shown is never announced later.
    pub fn check(&mut self, shared: &Shared, window_shown: bool) -> Option<Notice> {
        let mut fresh = self.fresh(shared);
        if fresh.is_empty() || window_shown {
            return None;
        }
        let count = fresh.len();
        let (peer, mut text) = fresh.pop()?;
        if count > 1 {
            text = format!("{text}\n+{} more", count - 1);
        }
        let title = lock(&shared.peers)
            .get(&peer)
            .map_or_else(|| "A device".to_string(), |p| p.name.clone());
        Some(Notice { title, text, peer })
    }

    /// (device, text), oldest first.
    fn fresh(&mut self, shared: &Shared) -> Vec<(String, String)> {
        let known = &mut self.known;
        let mut fresh: Vec<(String, String)> = Vec::new();
        for t in lock(&shared.transfers).iter() {
            if t.status() == Status::Pending && known.insert(t.id.clone()) {
                let s = t.snapshot();
                let what = if s.files > 1 {
                    format!("{} ({} files)", s.title, s.files)
                } else {
                    s.title
                };
                fresh.push((t.peer_uuid.clone(), format!("wants to send you {what}")));
            }
        }
        for p in lock(&shared.pairings).values() {
            if p.incoming && p.state().is_open() && known.insert(p.id.clone()) {
                fresh.push((p.peer_uuid.clone(), "wants to confirm this PC".into()));
            }
        }
        for (peer, r) in lock(&shared.contact_requests).iter() {
            if r.incoming && known.insert(r.id.clone()) {
                fresh.push((peer.clone(), "wants to add you to contacts".into()));
            }
        }
        if let Some(engine) = shared.cowork.get() {
            for (peer, request) in engine.all_requests() {
                if known.insert(request.id.clone()) {
                    fresh.push((peer, format!("wants to work on {} together", request.name)));
                }
            }
            for folder in engine.all_folders() {
                for attention in folder.view().attention {
                    if let crate::cowork::Attention::Conflict { path, copy } = attention
                        && known.insert(format!("{}:{copy}", folder.id))
                    {
                        let file = path.rsplit('/').next().unwrap_or(&path);
                        fresh.push((
                            folder.peer.clone(),
                            format!("You both changed {file}. Your version was saved as a copy."),
                        ));
                    }
                }
            }
        }
        for m in lock(&shared.messages).iter() {
            if m.direction == Direction::Incoming
                && !m.is_seen()
                && m.created >= self.started
                && known.insert(m.id.clone())
            {
                let text = m.text();
                let text = text.lines().next().unwrap_or_default();
                fresh.push((m.peer_uuid.clone(), text.to_string()));
            }
        }
        fresh
    }
}
