//! See `docs/architecture.md#how-the-ui-is-organised`.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use slint::{ComponentHandle, SharedString};
use wireferry::config::{Accent, Appearance};
use wireferry::cowork::{Attention, FileState};
use wireferry::model::{Compat, Delivery, Direction, Status, lock};
use wireferry::search::{self, Query};
use wireferry::secure::pairing::format_number;
use wireferry::secure::{DeviceTrust, PairingState};
use wireferry::util::{self, format_bytes};
use wireferry::view::contacts::{Activity, Contact, contacts};
use wireferry::view::status::{Status as OwnStatus, status};
use wireferry::view::timeline::{day_label, friendly_error, short_time, timeline, transfer_detail};

use super::app::{App, DeleteTarget, HIGHLIGHT, SEARCH_LIMIT, sync};
use super::background::{FirewallStatus, SoundTestState};
use super::chat::{click_action, file_kind};
use super::cowork::{Tone, file_name, headline};
use super::icons;
use super::many::choices;
use super::palette::{avatar_color, initials, palette, system_is_dark};
use super::{
    ChatHead, ChatItem, FirewallView, FolderBanner, FolderChip, ManyRow, PairingView, Pal,
    PanelRow, SearchHit, SideItem,
};

/// Files listed in a shared folder's panel before "and N more".
const FILE_LIMIT: usize = 300;
const VERSION_LIMIT: usize = 60;

impl App {
    pub fn refresh(&mut self) {
        // A clicked notification asks for its conversation.
        let opened = lock(&self.shared.open_conversation).take();
        if let Some(uuid) = opened {
            self.select(uuid);
        }
        self.alert_requests();
        self.take_notices();
        // What arrives while the window is hidden or minimized stays unread;
        // when it is back, the divider shows what came in meanwhile.
        let on_screen = wireferry::window::is_on_screen();
        if on_screen && !self.on_screen {
            self.unread_marker = None;
        }
        self.on_screen = on_screen;
        if let Some(uuid) = self.selected.clone() {
            self.open_conversation(&uuid, on_screen);
        }
        self.apply_palette();
        let contacts = contacts(&self.shared, self.selected.as_deref());

        self.fill_sidebar(&contacts);
        let selected = self
            .selected
            .as_ref()
            .and_then(|id| contacts.iter().find(|c| &c.uuid == id))
            .cloned();
        self.fill_chat(selected.as_ref());
        self.fill_search(selected.as_ref());
        self.fill_panel(selected.as_ref());
        self.fill_dialogs(&contacts);
        self.fill_overlays(selected.as_ref());
        self.busy = self.is_busy();
    }

    /// While Settings is open, its choice is previewed.
    fn apply_palette(&mut self) {
        let (appearance, accent) = match self.settings_draft() {
            Some(d) => (d.appearance, d.accent),
            None => {
                let config = lock(&self.shared.config);
                (config.appearance, config.accent)
            }
        };
        // "System" follows Windows, which is looked at now and then.
        let dark = match appearance {
            Appearance::System => {
                if self.system_dark.0.elapsed() > Duration::from_secs(3) {
                    self.system_dark = (Instant::now(), system_is_dark());
                }
                self.system_dark.1
            }
            other => other == Appearance::Dark,
        };
        let pal = palette(dark, accent);
        if self.applied == Some(pal) {
            return;
        }
        self.applied = Some(pal);
        let p = self.ui.global::<Pal>();
        p.set_dark(pal.dark);
        p.set_side(pal.side);
        p.set_header(pal.header);
        p.set_chat(pal.chat);
        p.set_out_bubble(pal.out_bubble);
        p.set_in_bubble(pal.in_bubble);
        p.set_accent(pal.accent);
        p.set_on_accent(pal.on_accent);
        p.set_out_accent(pal.out_accent);
        p.set_text(pal.text);
        p.set_sub(pal.sub);
        p.set_hover(pal.hover);
        p.set_selected(pal.selected);
        p.set_danger(pal.danger);
        p.set_line(pal.line);
        p.set_tile(pal.tile);
        p.set_button_hover(pal.button_hover);
        p.set_card(pal.card);
        p.set_field(pal.field);
        p.set_chip(pal.chip);
        p.set_toggle_off(pal.toggle_off);
    }

    fn fill_sidebar(&mut self, contacts: &[Contact]) {
        let ui = self.ui.clone_strong();
        let s = ui.global::<super::Store>();
        let config = self.shared.config();
        s.set_me_name(config.name.clone().into());
        s.set_me_initials(initials(&config.name).into());
        s.set_me_tint(avatar_color(&config.uuid));
        if self.local_ips_at.elapsed() > Duration::from_secs(10) {
            self.local_ips = wireferry::discovery::local_ips();
            self.local_ips_at = Instant::now();
        }
        let port = self.shared.listen_port.load(Ordering::Relaxed);
        let own = status(port, !self.local_ips.is_empty());
        let (icon, tone) = match own {
            OwnStatus::CantReceive => (icons::WARNING_CIRCLE, 2),
            OwnStatus::NoNetwork => (icons::WIFI_SLASH, 2),
            OwnStatus::Ready => (icons::WIFI_HIGH, 1),
        };
        s.set_status_icon(icon.into());
        s.set_status_text(own.text().into());
        s.set_status_tone(tone);
        let warnings: Vec<SharedString> = lock(&self.shared.warnings)
            .values()
            .map(|w| w.into())
            .collect();
        sync(&self.warnings, warnings);

        // Above the device list of a hidden PC: that only contacts see it,
        // or how long everyone else still can.
        if self.shared.only_contacts() {
            match self.shared.findable_for() {
                None => {
                    s.set_privacy(1);
                    s.set_privacy_text("Only your contacts can see this PC".into());
                }
                Some(left) => {
                    // Whole minutes, rounded up.
                    let text = match left.as_secs().div_ceil(60).max(1) {
                        1 => "Others can find you for 1 more minute".to_string(),
                        n => format!("Others can find you for {n} more minutes"),
                    };
                    s.set_privacy(2);
                    s.set_privacy_text(text.into());
                }
            }
        } else {
            s.set_privacy(0);
        }

        let filter = s.get_filter().to_lowercase();
        let visible: Vec<&Contact> = contacts
            .iter()
            .filter(|c| filter.is_empty() || c.name.to_lowercase().contains(&filter))
            .collect();
        // Contacts first, then everyone else, each in the list's order.
        let (mine, others): (Vec<&Contact>, Vec<&Contact>) =
            visible.iter().partition(|c| c.in_contacts);
        let others_title = if mine.is_empty() {
            "ON THE NETWORK"
        } else {
            "OTHERS ON THE NETWORK"
        };
        let mut rows = Vec::new();
        for (title, group) in [("CONTACTS", &mine), (others_title, &others)] {
            if group.is_empty() {
                continue;
            }
            let online = group.iter().filter(|c| c.online).count();
            rows.push(SideItem {
                kind: 0,
                title: format!("{title} · {online} ONLINE").into(),
                ..Default::default()
            });
            for c in group {
                rows.push(self.side_row(c));
            }
        }
        sync(&self.side_items, rows);
        s.set_side_empty(if contacts.is_empty() {
            1
        } else if visible.is_empty() {
            2
        } else {
            0
        });
    }

    fn side_row(&self, c: &Contact) -> SideItem {
        let (sub_icon, sub, tone) = contact_subtitle(c);
        SideItem {
            kind: 1,
            title: SharedString::new(),
            uuid: c.uuid.clone().into(),
            name: c.name.clone().into(),
            initials: initials(&c.name).into(),
            tint: avatar_color(&c.uuid),
            online: c.online,
            time: c
                .last
                .as_ref()
                .map(|t| short_time(t.created()))
                .unwrap_or_default()
                .into(),
            time_accent: c.unread > 0,
            sub_icon: sub_icon.into(),
            sub: sub.into(),
            sub_tone: tone,
            phone: c.is_phone(),
            unread: if c.unread > 0 {
                c.unread.min(999).to_string().into()
            } else {
                SharedString::new()
            },
            selected: self.selected.as_deref() == Some(c.uuid.as_str()),
        }
    }

    fn fill_chat(&mut self, c: Option<&Contact>) {
        let ui = self.ui.clone_strong();
        let s = ui.global::<super::Store>();
        let Some(c) = c else {
            s.set_has_chat(false);
            s.set_welcome_dir(
                self.shared
                    .config()
                    .download_dir
                    .display()
                    .to_string()
                    .into(),
            );
            sync(&self.items, Vec::new());
            sync(&self.folder_chips, Vec::new());
            sync(&self.folder_banners, Vec::new());
            return;
        };
        s.set_has_chat(true);
        // The avatar's dot already shows the state in colour.
        let (status, danger) = match (c.online, c.compat) {
            (false, _) => ("offline".to_string(), false),
            (true, Compat::Same) => ("online".to_string(), false),
            (true, Compat::Older) => (format!("online · older {}", wireferry::NAME), true),
            (true, Compat::Newer) => (format!("online · newer {}", wireferry::NAME), true),
        };
        s.set_chat(ChatHead {
            uuid: c.uuid.clone().into(),
            name: c.name.clone().into(),
            initials: initials(&c.name).into(),
            tint: avatar_color(&c.uuid),
            online: c.online,
            status: status.into(),
            status_danger: danger,
            in_contacts: c.in_contacts,
            can_add: !c.in_contacts && c.request.is_none(),
            cowork: self.shared.cowork.get().is_some() && c.has_shared_folders(),
            changed_key: c.trust == DeviceTrust::Changed,
            request: match &c.request {
                None => 0,
                Some(r) if r.incoming => 1,
                Some(_) => 2,
            },
        });
        let blocked = c.cannot_send().unwrap_or_default();
        let editing = self.editing.as_ref().is_some_and(|(u, _)| *u == c.uuid);
        let draft = s.get_draft();
        s.set_can_send(blocked.is_empty() && !draft.trim().is_empty());
        s.set_blocked(blocked.into());
        s.set_editing(editing);

        self.fill_folders(c);
        let items = self.timeline_items(c);
        sync(&self.items, items);
    }

    fn timeline_items(&mut self, c: &Contact) -> Vec<ChatItem> {
        let timeline = timeline(&self.shared, &c.uuid);
        let more = self
            .conversations
            .get(&c.uuid)
            .is_some_and(|conv| conv.more);
        let (divider_at, unread_count) = self
            .unread_marker
            .as_ref()
            .map_or((None, 0), |u| (u.first, u.count));
        // The search result being shown is lit for a moment, then fades.
        let lit = match &self.jump {
            Some(j) if j.started.elapsed() > HIGHLIGHT * 2 => {
                self.jump = None;
                None
            }
            Some(j) if j.uuid == c.uuid && j.started.elapsed() < HIGHLIGHT => Some(j.id.clone()),
            _ => None,
        };

        let mut items = Vec::with_capacity(timeline.len() + 8);
        if more {
            items.push(ChatItem {
                kind: 5,
                id: "earlier".into(),
                ..Default::default()
            });
        }
        if timeline.is_empty() {
            items.push(ChatItem {
                kind: 6,
                id: "empty".into(),
                text: format!("Say hello to {}", c.name).into(),
                ..Default::default()
            });
        }
        // Consecutive bubbles from the same side form a run: only the first
        // has a tail, and runs are spaced further apart.
        let mut last_day: Option<NaiveDate> = None;
        let mut last_side: Option<Direction> = None;
        let mut divider_done = false;
        for item in &timeline {
            let day = item.created().date_naive();
            let side = match item {
                Activity::Transfer(t) => t.direction,
                Activity::Message(m) => m.direction,
            };
            let mut new_run = last_side != Some(side);
            if last_day != Some(day) {
                items.push(ChatItem {
                    kind: 0,
                    id: format!("day:{day}").into(),
                    text: day_label(day).into(),
                    ..Default::default()
                });
                last_day = Some(day);
                new_run = true;
            }
            if !divider_done
                && unread_count > 0
                && divider_at.is_some_and(|first| item.created() >= first)
            {
                divider_done = true;
                items.push(ChatItem {
                    kind: 1,
                    id: "unread".into(),
                    text: if unread_count == 1 {
                        "1 unread message".into()
                    } else {
                        format!("{unread_count} unread messages").into()
                    },
                    ..Default::default()
                });
                new_run = true;
            }
            let mut row = match item {
                Activity::Message(m) => message_item(m, c),
                Activity::Transfer(t) => self.transfer_item(t, c),
            };
            row.tail = new_run;
            row.highlight = lit.as_deref() == Some(row.id.as_str());
            items.push(row);
            last_side = Some(side);
        }
        items
    }

    fn transfer_item(&mut self, t: &wireferry::model::Transfer, c: &Contact) -> ChatItem {
        let s = t.snapshot();
        let out = t.direction == Direction::Outgoing;
        let time = t.created.format("%H:%M").to_string();
        let finished = s.status == Status::Done;
        if t.is_deleted() {
            return ChatItem {
                kind: 4,
                id: t.id.clone().into(),
                out,
                time: time.into(),
                can_delete: out,
                ..Default::default()
            };
        }
        let eta = if s.status == Status::Running {
            self.rates.eta(&t.id, s.done, s.total)
        } else {
            None
        };
        let busy = matches!(
            s.status,
            Status::Preparing | Status::Connecting | Status::Running
        );
        let progress = if s.status == Status::Running && s.total > 0 {
            s.done as f32 / s.total as f32
        } else {
            -1.0
        };
        let detail = transfer_detail(&s, out, &c.name, eta);
        let (note, note_tone, note_tip) = match &s.status {
            Status::Pending => (
                format!("{} wants to send you this", c.name),
                4,
                String::new(),
            ),
            Status::Failed(msg) => (friendly_error(msg), 2, msg.clone()),
            Status::Cancelled => ("Cancelled".into(), 0, String::new()),
            Status::Declined => ("Declined".into(), 0, String::new()),
            _ => (String::new(), 0, String::new()),
        };
        let note = if matches!(s.status, Status::Failed(_)) {
            format!("{} {note}", icons::WARNING_CIRCLE)
        } else {
            note
        };
        let (tick_icon, tick_tone) = if out {
            match &s.status {
                Status::Preparing | Status::Connecting | Status::Pending => (icons::CLOCK, 0),
                Status::Running => (icons::CHECK, 0),
                Status::Done => (icons::CHECKS, 3),
                Status::Failed(_) | Status::Cancelled | Status::Declined => {
                    (icons::WARNING_CIRCLE, 2)
                }
            }
        } else {
            ("", 0)
        };
        let can_send = c.cannot_send().is_none();
        let buttons: [(&str, &str); 2] = match &s.status {
            Status::Pending => [
                ("Decline", "decline-transfer"),
                ("Accept", "accept-transfer"),
            ],
            Status::Failed(_) if out && can_send => [("Retry", "retry-transfer"), ("", "")],
            Status::Cancelled if out && can_send => [("Send again", "retry-transfer"), ("", "")],
            _ => [("", ""), ("", "")],
        };
        let click = finished.then(|| click_action(t, &s)).flatten();
        let speed = finished
            .then(|| s.speed())
            .flatten()
            .map(|bps| format!("Speed: {}", util::format_rate(bps)));
        let tip: Vec<String> = speed
            .into_iter()
            .chain(click.as_ref().map(|(_, tip)| tip.to_string()))
            .collect();
        let (file_icon, file_color) = file_kind(&s.title, s.files);
        ChatItem {
            kind: 3,
            id: t.id.clone().into(),
            out,
            time: time.into(),
            tick_icon: tick_icon.into(),
            tick_tone,
            // Right click one that has ended to delete it here; one this PC
            // sent that arrived can also be deleted on both PCs.
            can_delete: s.status.is_finished(),
            can_delete_all: out && finished,
            title: s.title.clone().into(),
            detail: detail.into(),
            busy,
            progress,
            file_icon: file_icon.into(),
            file_color,
            note: note.into(),
            note_tone,
            note_tip: note_tip.into(),
            button1: buttons[0].0.into(),
            action1: buttons[0].1.into(),
            button2: buttons[1].0.into(),
            action2: buttons[1].1.into(),
            click: if click.is_some() { "open" } else { "" }.into(),
            tip: tip.join("\n").into(),
            ..Default::default()
        }
    }

    fn fill_folders(&mut self, c: &Contact) {
        let Some(engine) = self.shared.cowork.get().cloned() else {
            sync(&self.folder_chips, Vec::new());
            sync(&self.folder_banners, Vec::new());
            return;
        };
        let peer_name = engine.peer_name(&c.uuid);
        let folders = engine.folders_with(&c.uuid);
        let chips: Vec<FolderChip> = folders
            .iter()
            .map(|f| {
                let (text, tone) = headline(f, &peer_name);
                let (icon, tone) = match tone {
                    Tone::Quiet => (icons::FOLDER_SIMPLE_USER, 0),
                    Tone::Busy => (icons::ARROWS_CLOCKWISE, 1),
                    Tone::Notice => (icons::PENCIL_SIMPLE, 1),
                    Tone::Problem => (icons::WARNING, 2),
                };
                FolderChip {
                    id: f.id.clone().into(),
                    text: text.into(),
                    icon: icon.into(),
                    tone,
                    open: self.cowork.panel.as_deref() == Some(f.id.as_str()),
                }
            })
            .collect();
        sync(&self.folder_chips, chips);

        let name = &peer_name;
        let mut banners = Vec::new();
        for request in engine.requests(&c.uuid) {
            banners.push(FolderBanner {
                kind: 0,
                id: request.id.clone().into(),
                text: format!("{name} wants to work on {} together", request.name).into(),
            });
        }
        for offer in engine.offers(&c.uuid) {
            banners.push(FolderBanner {
                kind: 1,
                id: offer.id.clone().into(),
                text: format!("Waiting for {name} to accept {}", offer.name).into(),
            });
        }
        for folder in &folders {
            let view = folder.view();
            for file in &view.both_editing {
                banners.push(FolderBanner {
                    kind: 2,
                    id: folder.id.clone().into(),
                    text: format!(
                        "{name} is also editing {}. Save your changes as a copy, or close it.",
                        file_name(file)
                    )
                    .into(),
                });
            }
            for attention in &view.attention {
                if let Attention::Deletions(n) = attention {
                    banners.push(FolderBanner {
                        kind: 3,
                        id: folder.id.clone().into(),
                        text: format!(
                            "{name} deleted {n} files in {}. Delete them here too?",
                            folder.name
                        )
                        .into(),
                    });
                }
            }
        }
        sync(&self.folder_banners, banners);
    }

    fn fill_search(&mut self, c: Option<&Contact>) {
        let ui = self.ui.clone_strong();
        let s = ui.global::<super::Store>();
        let open = c.is_some_and(|c| self.search.as_ref().is_some_and(|x| x.uuid == c.uuid));
        s.set_search_open(open);
        let (Some(c), Some(search)) = (c, self.search.as_mut()) else {
            return;
        };
        if !open {
            return;
        }
        if search.searched.as_deref() != Some(search.text.as_str()) {
            let query = Query::new(&search.text);
            (search.hits, search.more) =
                search::search(&self.shared, &search.uuid, &query, SEARCH_LIMIT);
            search.searched = Some(search.text.clone());
            let hits: Vec<SearchHit> = search
                .hits
                .iter()
                .map(|hit| SearchHit {
                    id: hit.id.clone().into(),
                    when: when(hit.created).into(),
                    snippet: snippet(hit, &query, &self.applied),
                })
                .collect();
            sync(&self.hits, hits);
        }
        let query = Query::new(search.searched.as_deref().unwrap_or_default());
        let note = if query.is_empty() {
            format!(
                "Find messages and files in your conversation with {}.",
                c.name
            )
        } else if search.hits.is_empty() {
            "No results".to_string()
        } else {
            String::new()
        };
        s.set_search_note(note.into());
        s.set_search_more(if search.more {
            format!("Showing the newest {SEARCH_LIMIT} results.").into()
        } else {
            SharedString::new()
        });
    }

    /// If its folder still exists.
    fn fill_panel(&mut self, c: Option<&Contact>) {
        let ui = self.ui.clone_strong();
        let s = ui.global::<super::Store>();
        let folder = c.and_then(|c| {
            let engine = self.shared.cowork.get()?;
            let id = self.cowork.panel.as_deref()?;
            engine
                .folder(id)
                .filter(|f| f.peer == c.uuid)
                .map(|f| (f, engine.peer_name(&c.uuid)))
        });
        let Some((folder, peer_name)) = folder else {
            s.set_panel_open(false);
            return;
        };
        // The search and folder panels share the right side.
        if self.search.is_some() {
            s.set_panel_open(false);
            return;
        }
        s.set_panel_open(true);
        let view = folder.view();
        let (status, tone) = headline(&folder, &peer_name);
        s.set_panel_id(folder.id.clone().into());
        s.set_panel_name(folder.name.clone().into());
        s.set_panel_status(status.into());
        s.set_panel_problem(tone == Tone::Problem);

        let mut rows = Vec::new();
        let heading = |rows: &mut Vec<PanelRow>, text: &str| {
            rows.push(PanelRow {
                kind: 0,
                text: text.to_uppercase().into(),
                ..Default::default()
            })
        };
        let text = |kind: i32, t: String| PanelRow {
            kind,
            text: t.into(),
            ..Default::default()
        };
        if !view.attention.is_empty() {
            heading(&mut rows, "Needs your attention");
            for item in &view.attention {
                rows.push(match item {
                    Attention::Conflict { path, copy } => PanelRow {
                        kind: 2,
                        text: format!(
                            "You and {peer_name} both changed {}. Your version was saved as {}.",
                            file_name(path),
                            file_name(copy)
                        )
                        .into(),
                        path: folder
                            .path
                            .join(copy.replace('/', "\\"))
                            .display()
                            .to_string()
                            .into(),
                        ..Default::default()
                    },
                    Attention::Waiting(path) => text(
                        1,
                        format!(
                            "Waiting for {} to close. The new version comes in once it is.",
                            file_name(path)
                        ),
                    ),
                    Attention::Deletions(n) => text(
                        3,
                        format!("{peer_name} deleted {n} files. Delete them here too?"),
                    ),
                    Attention::Problem { path, text: t } => {
                        text(8, format!("{}: {t}", file_name(path)))
                    }
                });
            }
        }
        if folder.has_marks() {
            heading(&mut rows, "Locked while it's being edited");
            rows.push(text(
                4,
                format!(
                    "Files {peer_name} has open are read-only here, so you don't both change them."
                ),
            ));
        }
        if view.downloading.is_some() || view.uploading.is_some() {
            heading(&mut rows, "In progress");
            for (icon, p) in [
                (icons::DOWNLOAD_SIMPLE, view.downloading.as_ref()),
                (icons::UPLOAD_SIMPLE, view.uploading.as_ref()),
            ] {
                let Some(p) = p else { continue };
                rows.push(PanelRow {
                    kind: 5,
                    icon: icon.into(),
                    text: file_name(&p.path).into(),
                    sub: format!("{} of {}", format_bytes(p.done), format_bytes(p.total)).into(),
                    progress: if p.total == 0 {
                        1.0
                    } else {
                        p.done as f32 / p.total as f32
                    },
                    ..Default::default()
                });
            }
        }
        let (files, versions) = self.cowork.lists(&folder);
        heading(&mut rows, "Files");
        if files.is_empty() {
            rows.push(text(9, "Nothing in this folder yet.".into()));
        }
        for f in files.iter().take(FILE_LIMIT) {
            let (right, accent) = match f.state {
                FileState::Synced if f.dir => (String::new(), false),
                FileState::Synced => (format_bytes(f.size), false),
                FileState::Sending => ("Sending".into(), true),
                FileState::Fetching => ("Receiving".into(), true),
                FileState::Editing => ("Being edited".into(), true),
                FileState::Waiting => ("New".into(), true),
            };
            rows.push(PanelRow {
                kind: 6,
                icon: if f.dir {
                    icons::FOLDER_SIMPLE
                } else {
                    icons::FILE
                }
                .into(),
                text: f.path.clone().into(),
                right: right.into(),
                right_accent: accent,
                path: f.path.clone().into(),
                ..Default::default()
            });
        }
        if files.len() > FILE_LIMIT {
            rows.push(text(9, format!("and {} more", files.len() - FILE_LIMIT)));
        }
        heading(&mut rows, "Older versions");
        if versions.is_empty() {
            rows.push(text(
                9,
                "When a file here is replaced or deleted by the other PC, the old version is \
                 kept for a while."
                    .into(),
            ));
        }
        // Newest first.
        let mut newest: Vec<_> = versions.iter().collect();
        newest.sort_by(|a, b| (b.when.as_str(), b.id).cmp(&(a.when.as_str(), a.id)));
        for v in newest.into_iter().take(VERSION_LIMIT) {
            let what = if v.deleted { "Deleted" } else { "Replaced" };
            rows.push(PanelRow {
                kind: 7,
                icon: if v.deleted { icons::TRASH } else { icons::FILE }.into(),
                text: v.path.clone().into(),
                sub: format!("{what} {}", v.when).into(),
                version: v.id as i32,
                ..Default::default()
            });
        }
        sync(&self.panel_rows, rows);
    }

    fn fill_dialogs(&mut self, contacts: &[Contact]) {
        let ui = self.ui.clone_strong();
        let s = ui.global::<super::Store>();
        s.set_quit_open(self.confirm_quit.is_some());
        if let Some(running) = self.confirm_quit {
            let offline = "Until you start it again, this PC can't receive files or messages.";
            s.set_quit_text(
                match running {
                    0 => offline.to_string(),
                    1 => format!("A transfer is still running. It will be stopped. {offline}"),
                    n => {
                        format!("{n} transfers are still running. They will be stopped. {offline}")
                    }
                }
                .into(),
            );
        }

        s.set_clear_open(self.confirm_clear.is_some());
        if let Some((_, name)) = &self.confirm_clear {
            s.set_clear_title(format!("Clear conversation with {name}?").into());
        }

        s.set_delete_open(self.confirm_delete.is_some());
        if let Some(request) = &self.confirm_delete {
            let peer = match &request.target {
                DeleteTarget::Message(m) => &m.peer_uuid,
                DeleteTarget::Transfer(t) => &t.peer_uuid,
            };
            let name = contacts
                .iter()
                .find(|c| &c.uuid == peer)
                .map_or("the other PC", |c| c.name.as_str());
            let (title, text, button) = match (&request.target, request.everyone) {
                (DeleteTarget::Message(_), true) => (
                    "Delete for everyone?",
                    format!("This message is removed on {name}'s PC too."),
                    "Delete for everyone",
                ),
                (DeleteTarget::Transfer(_), true) => (
                    "Delete for everyone?",
                    format!(
                        "It is removed from this chat and from {name}'s PC for good. Your own \
                         file stays."
                    ),
                    "Delete for everyone",
                ),
                (DeleteTarget::Message(_), false) => (
                    "Delete for me?",
                    "This message is deleted on this PC only. The chat shows that it was \
                     deleted."
                        .to_string(),
                    "Delete for me",
                ),
                (DeleteTarget::Transfer(_), false) => (
                    "Delete for me?",
                    "It is deleted from this chat on this PC only. The chat shows that it was \
                     deleted."
                        .to_string(),
                    "Delete for me",
                ),
            };
            s.set_delete_title(title.into());
            s.set_delete_text(text.into());
            s.set_delete_button(button.into());
            s.set_delete_can_file(!request.everyone && request.received_file());
        }

        s.set_remove_open(self.confirm_remove.is_some());
        if let Some((uuid, name)) = &self.confirm_remove {
            let folders = self
                .shared
                .cowork
                .get()
                .map_or(0, |e| e.folders_with(uuid).len());
            let mut text = format!("{name} isn't told. You can add each other again later.");
            if folders > 0 {
                let shared = match folders {
                    1 => "a folder".to_string(),
                    n => format!("{n} folders"),
                };
                text = format!(
                    "You share {shared} with {name}. Sharing stops, and the files stay where \
                     they are on both PCs. {text}"
                );
            }
            s.set_remove_title(format!("Remove {name} from contacts?").into());
            s.set_remove_text(text.into());
        }

        let pairing = self.shown_pairing();
        s.set_pairing_open(pairing.is_some());
        if let Some(p) = pairing {
            let name = &p.peer_name;
            let title = if p.incoming {
                format!("{name} wants to confirm this PC")
            } else {
                format!("Confirm {name}")
            };
            let view = match p.state() {
                PairingState::Connecting => PairingView {
                    title: title.into(),
                    state: 0,
                    text: format!("Connecting to {name}…").into(),
                    ..Default::default()
                },
                PairingState::Showing(number) => PairingView {
                    title: title.into(),
                    state: 1,
                    number: format_number(number).into(),
                    text: "If you know who is asking, tell them this number, for example over the \
                           phone. This closes by itself once they have typed it."
                        .into(),
                    ..Default::default()
                },
                PairingState::Typing { tries_left, wrong } => PairingView {
                    title: title.into(),
                    state: 2,
                    text: format!(
                        "{name} shows a number now. Ask for it, for example over the phone, and \
                         type it here."
                    )
                    .into(),
                    wrong: if wrong {
                        let left = match tries_left {
                            1 => "1 try left".to_string(),
                            n => format!("{n} tries left"),
                        };
                        format!("That's not the number. {left}.").into()
                    } else {
                        SharedString::new()
                    },
                    ..Default::default()
                },
                PairingState::Checking => PairingView {
                    title: title.into(),
                    state: 3,
                    text: "Checking the number…".into(),
                    ..Default::default()
                },
                PairingState::Failed(e) => PairingView {
                    title: title.into(),
                    state: 4,
                    text: e.into(),
                    ..Default::default()
                },
                PairingState::Confirmed | PairingState::Dismissed => PairingView {
                    title: title.into(),
                    state: 5,
                    ..Default::default()
                },
            };
            s.set_pairing(view);
        } else {
            s.set_pairing_typed(SharedString::new());
        }

        self.fill_many(contacts);

        s.set_accept_open(self.cowork.accept.is_some());
        if let Some(d) = &self.cowork.accept {
            s.set_accept_title(format!("Work on {} together", d.folder).into());
            s.set_accept_text(
                format!(
                    "{} shares this folder with you. Your PC keeps its own copy, saved in:",
                    d.from
                )
                .into(),
            );
            s.set_accept_path(d.path.display().to_string().into());
        }
        s.set_stop_open(self.cowork.stop.is_some());
        if let Some((_, name)) = &self.cowork.stop {
            s.set_stop_title(format!("Stop sharing {name}?").into());
        }

        s.set_settings_open(self.settings.is_some());
        if let Some(draft) = self.settings_draft() {
            let window = self.settings.as_ref().expect("draft has a window");
            s.set_sound_test(match window.sound_test.state() {
                SoundTestState::Idle => 0,
                SoundTestState::Playing => 1,
                SoundTestState::Played => 2,
                SoundTestState::Failed => 3,
            });
            if s.get_settings_tab() == 3 {
                let ports = (draft.discovery_port, draft.transfer_port);
                let (state, text) = match self.firewall.status(ports, &self.wake) {
                    FirewallStatus::Checking => (0, "Checking…".to_string()),
                    FirewallStatus::Allowed => {
                        (1, format!("Other PCs can reach {}.", wireferry::NAME))
                    }
                    FirewallStatus::NotAllowed => (2, "Other PCs may be blocked.".to_string()),
                    FirewallStatus::Applying if cfg!(windows) => {
                        (3, "Waiting for Windows…".to_string())
                    }
                    FirewallStatus::Applying => (3, "Waiting for the password…".to_string()),
                };
                let (title, tip) = if cfg!(windows) {
                    ("Windows Firewall", "Windows asks for permission once")
                } else {
                    ("Firewall", "Asks for the administrator password once")
                };
                s.set_firewall(FirewallView {
                    state,
                    title: title.into(),
                    text: text.into(),
                    tip: tip.into(),
                });
            }
        }
    }

    fn fill_many(&mut self, contacts: &[Contact]) {
        let ui = self.ui.clone_strong();
        let s = ui.global::<super::Store>();
        s.set_many_open(self.many.is_some());
        let rows_files = self.many_files_rows();
        let Some(many) = &self.many else {
            return;
        };
        let list = choices(contacts);
        let (rows, folded) = super::many::shown(&list, &many.filter, many.unfolded);
        let ticked = list
            .iter()
            .filter(|c| c.unavailable.is_none() && many.picked.contains(&c.contact.uuid))
            .count();
        let selectable: Vec<&str> = rows
            .iter()
            .filter(|c| c.unavailable.is_none())
            .map(|c| c.contact.uuid.as_str())
            .collect();
        s.set_many_has_devices(!list.is_empty());
        s.set_many_count(
            match ticked {
                0 => "Pick the devices".to_string(),
                1 => "1 device picked".to_string(),
                n => format!("{n} devices picked"),
            }
            .into(),
        );
        s.set_many_select(
            if selectable.is_empty() {
                ""
            } else if selectable.iter().all(|id| many.picked.contains(*id)) {
                "Select none"
            } else {
                "Select all"
            }
            .into(),
        );
        s.set_many_empty(
            if list.is_empty() {
                "There are no devices yet."
            } else if rows.is_empty() && folded == 0 {
                "No matching devices"
            } else {
                ""
            }
            .into(),
        );
        let has_contacts = rows.iter().any(|c| c.contact.in_contacts);
        let mut group = None;
        let mut out = Vec::new();
        for choice in &rows {
            let in_contacts = choice.contact.in_contacts;
            if group != Some(in_contacts) {
                group = Some(in_contacts);
                let title = match (in_contacts, has_contacts) {
                    (true, _) => "CONTACTS",
                    (false, true) => "OTHERS ON THE NETWORK",
                    (false, false) => "ON THE NETWORK",
                };
                out.push(ManyRow {
                    kind: 0,
                    title: title.into(),
                    ..Default::default()
                });
            }
            let c = choice.contact;
            out.push(ManyRow {
                kind: 1,
                title: SharedString::new(),
                uuid: c.uuid.clone().into(),
                name: c.name.clone().into(),
                initials: initials(&c.name).into(),
                tint: avatar_color(&c.uuid),
                online: c.online,
                why: choice.unavailable.as_deref().unwrap_or_default().into(),
                picked: many.picked.contains(&c.uuid),
            });
        }
        // While searching everything matching is shown anyway.
        let searching = !many.filter.trim().is_empty();
        s.set_many_fold(
            if folded > 0 {
                format!("{}  {folded} more can't be sent to now", icons::CARET_DOWN)
            } else if many.unfolded && !searching {
                format!("{}  Hide those that can't be sent to now", icons::CARET_UP)
            } else {
                String::new()
            }
            .into(),
        );
        s.set_many_can_send(many.can_send(contacts));
        sync(&self.many_rows, out);
        sync(&self.many_files, rows_files);
    }

    /// The drop target and the toast.
    fn fill_overlays(&mut self, selected: Option<&Contact>) {
        let ui = self.ui.clone_strong();
        let s = ui.global::<super::Store>();
        s.set_drop_hover(self.drag_hover);
        if self.drag_hover {
            let (icon, text) = match selected {
                _ if self.many.is_some() => {
                    (icons::PAPERCLIP, "Drop to add to the message".to_string())
                }
                Some(c) => match c.cannot_send() {
                    None => (icons::UPLOAD_SIMPLE, format!("Drop to send to {}", c.name)),
                    Some(why) if c.online => (icons::WARNING_CIRCLE, why),
                    Some(why) => (icons::WIFI_SLASH, why),
                },
                None => (
                    icons::CURSOR_CLICK,
                    "Pick a device on the left first".to_string(),
                ),
            };
            s.set_drop_icon(icon.into());
            s.set_drop_text(text.into());
        }
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(3))
        {
            self.toast = None;
        }
        s.set_toast(
            self.toast
                .as_ref()
                .map(|(t, _)| t.clone())
                .unwrap_or_default()
                .into(),
        );
    }
}

fn message_item(m: &wireferry::model::Message, c: &Contact) -> ChatItem {
    let out = m.direction == Direction::Outgoing;
    let time = m.created.format("%H:%M").to_string();
    if m.is_deleted() {
        return ChatItem {
            kind: 4,
            id: m.id.clone().into(),
            out,
            time: time.into(),
            can_delete: out,
            ..Default::default()
        };
    }
    let delivery = m.delivery();
    let failed = out && matches!(delivery, Delivery::Failed(_));
    let (tick_icon, tick_tone) = if out {
        match &delivery {
            Delivery::Sending => (icons::CLOCK, 0),
            Delivery::Delivered => (icons::CHECKS, 3),
            Delivery::Failed(_) => (icons::WARNING_CIRCLE, 2),
        }
    } else {
        ("", 0)
    };
    // Right click: Delete for me on any message not on its way right now;
    // one this PC sent that arrived can also be edited, or deleted on both PCs.
    let on_both = out && delivery == Delivery::Delivered;
    let text = m.text();
    let rich = with_links(&text);
    ChatItem {
        kind: 2,
        id: m.id.clone().into(),
        out,
        text: text.into(),
        has_links: rich.is_some(),
        rich: rich.unwrap_or_default(),
        edited: m.is_edited(),
        time: time.into(),
        tick_icon: tick_icon.into(),
        tick_tone,
        failed,
        reason: match &delivery {
            Delivery::Failed(reason) => reason.clone().into(),
            _ => SharedString::new(),
        },
        can_retry: c.cannot_send().is_none(),
        can_edit: on_both,
        can_delete: !(out && delivery == Delivery::Sending),
        can_delete_all: on_both,
        ..Default::default()
    }
}

/// With its icon and tone.
fn contact_subtitle(c: &Contact) -> (&'static str, String, i32) {
    // A device that can't be reached because of its WireFerry version says so
    // first: nothing else about it matters until that's fixed.
    if c.online {
        match c.compat {
            Compat::Older => {
                let text = format!("Has an older {}", wireferry::NAME);
                return (icons::WARNING_CIRCLE, text, 2);
            }
            Compat::Newer => {
                let text = format!("Has a newer {}", wireferry::NAME);
                return (icons::WARNING_CIRCLE, text, 2);
            }
            Compat::Same => {}
        }
    }
    if let Some(Activity::Message(m)) = &c.last {
        if m.is_deleted() {
            return (icons::PROHIBIT, "This message was deleted".into(), 0);
        }
        let text = m.text();
        let first_line = text.lines().next().unwrap_or_default().to_string();
        return match (m.direction, m.delivery()) {
            (Direction::Incoming, _) => ("", first_line, 0),
            (_, Delivery::Sending) => (icons::CLOCK, first_line, 0),
            (_, Delivery::Delivered) => (icons::CHECKS, first_line, 0),
            (_, Delivery::Failed(_)) => (icons::WARNING_CIRCLE, first_line, 2),
        };
    }
    let Some(Activity::Transfer(t)) = &c.last else {
        return if c.online {
            (icons::DESKTOP, "online".into(), 0)
        } else {
            (icons::WIFI_SLASH, "offline".into(), 0)
        };
    };
    if t.is_deleted() {
        return (icons::PROHIBIT, "This message was deleted".into(), 0);
    }
    let s = t.snapshot();
    let arrow = if t.direction == Direction::Outgoing {
        icons::ARROW_UP
    } else {
        icons::ARROW_DOWN
    };
    match s.status {
        Status::Running => {
            let pct = (s.done.saturating_mul(100))
                .checked_div(s.total)
                .unwrap_or(100);
            (arrow, format!("{} · {pct}%", s.title), 1)
        }
        Status::Done => (icons::CHECK, s.title, 0),
        Status::Failed(_) => (icons::WARNING_CIRCLE, format!("{} failed", s.title), 2),
        Status::Cancelled => (icons::X_CIRCLE, s.title, 0),
        Status::Declined => (icons::PROHIBIT, s.title, 0),
        Status::Pending => (
            icons::TRAY_ARROW_DOWN,
            format!("{} · wants to send", s.title),
            1,
        ),
        Status::Preparing | Status::Connecting => {
            (icons::CLOCK, format!("{} · waiting", s.title), 0)
        }
    }
}

/// Time for today, otherwise the day.
fn when(t: chrono::DateTime<chrono::Local>) -> String {
    if t.date_naive() == chrono::Local::now().date_naive() {
        t.format("%H:%M").to_string()
    } else {
        day_label(t.date_naive())
    }
}

/// The result's line (`view::search::snippet`) with the search words in the
/// accent colour.
fn snippet(
    hit: &search::Hit,
    query: &Query,
    pal: &Option<super::palette::Palette>,
) -> slint::StyledText {
    let accent = pal.map_or(super::palette::hex(Accent::default().rgb()), |p| p.accent);
    let accent = format!(
        "#{:02x}{:02x}{:02x}",
        accent.red(),
        accent.green(),
        accent.blue()
    );
    let (text, ranges) = wireferry::view::search::snippet(hit, query);
    let mut md = String::new();
    let mut at = 0;
    for r in ranges {
        md += &escape_markdown(&text[at..r.start]);
        md += &format!(
            "<font color=\"{accent}\">**{}**</font>",
            escape_markdown(&text[r.clone()])
        );
        at = r.end;
    }
    md += &escape_markdown(&text[at..]);
    slint::StyledText::from_markdown(&md)
        .unwrap_or_else(|_| slint::StyledText::from_plain_text(&hit.text))
}

/// The message with its web addresses as links. `None` without any.
fn with_links(text: &str) -> Option<slint::StyledText> {
    slint::StyledText::from_markdown(&links_markdown(text)?).ok()
}

/// Each link goes to its number in `view::links::links` ("open-link" looks it
/// up).
fn links_markdown(text: &str) -> Option<String> {
    let links = wireferry::view::links::links(text);
    if links.is_empty() {
        return None;
    }
    let mut md = String::new();
    let mut at = 0;
    for (n, link) in links.iter().enumerate() {
        md += &escape_lines(&text[at..link.range.start], at == 0, false);
        md += &format!("[{}]({n})", escape_markdown(&text[link.range.clone()]));
        at = link.range.end;
    }
    md += &escape_lines(&text[at..], false, true);
    Some(md)
}

/// Escaped, with its line breaks, empty lines and indents kept: markdown
/// would drop them. `first` and `last`: whether the message starts and ends
/// here, or a link comes before or after.
fn escape_lines(part: &str, first: bool, last: bool) -> String {
    let mut out = String::new();
    let mut lines = part.split('\n').enumerate().peekable();
    while let Some((i, line)) = lines.next() {
        if i > 0 {
            out.push_str("\\\n");
        }
        let line = line.trim_end_matches('\r');
        let starts = i > 0 || first;
        let ends = lines.peek().is_some() || last;
        let words = if starts {
            line.trim_start_matches([' ', '\t'])
        } else {
            line
        };
        for indent in line[..line.len() - words.len()].chars() {
            out.push_str(if indent == '\t' {
                "\u{a0}\u{a0}\u{a0}\u{a0}"
            } else {
                "\u{a0}"
            });
        }
        if starts && ends && line.is_empty() {
            out.push('\u{a0}');
        }
        out += &escape_markdown(words);
    }
    out
}

/// Every character markdown might read is escaped.
fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\\' | '`' | '*' | '_' | '{' | '}' | '[' | ']' | '(' | ')' | '#' | '+' | '-' | '.'
            | '!' | '|' | '~' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_characters_are_escaped() {
        assert_eq!(escape_markdown("a*b_c <d>"), "a\\*b\\_c &lt;d&gt;");
    }

    #[test]
    fn messages_with_links_keep_their_lines() {
        assert!(with_links("no link, *stars*").is_none());
        let md = |text| {
            assert!(with_links(text).is_some());
            links_markdown(text).unwrap()
        };
        assert_eq!(
            md("*see* https://a.com now\nwww.b.org"),
            "\\*see\\* [https://a\\.com](0) now\\\n[www\\.b\\.org](1)"
        );
        // Empty lines, an indent, and a line break at the end.
        assert_eq!(
            md("1\r\n\r\n  www.b.org\n"),
            "1\\\n\u{a0}\\\n\u{a0}\u{a0}[www\\.b\\.org](0)\\\n\u{a0}"
        );
    }

    #[test]
    fn appearance_indexes_round_trip() {
        for a in [Appearance::System, Appearance::Light, Appearance::Dark] {
            assert!(crate::ui::app::appearance_of(crate::ui::app::appearance_index(a)) == a);
        }
    }
}
