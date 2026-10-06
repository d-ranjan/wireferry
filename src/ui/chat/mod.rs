//! The conversation with the selected device: header, timeline and composer.

mod bubble;
mod message;
mod transfer;

use message::message_bubble;
pub use transfer::Rates;
use transfer::transfer_bubble;

use chrono::{DateTime, Local, NaiveDate};
use egui::{
    self, Align, Color32, FontId, Frame, Layout, Margin, RichText, ScrollArea, Sense, vec2,
};
use egui_phosphor::regular as icon;
use lanshare::model::{Direction, Shared, lock};

use super::composer::composer;
use super::contacts::{Activity, Contact};
use super::style::Palette;
use super::welcome::welcome;
use super::widgets::{avatar, chip_button, empty_state, icon_button};
use super::{Action, App};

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
    uuid: String,
    /// Creation time of the first unread item.
    first: Option<DateTime<Local>>,
    count: usize,
}

impl UnreadMarker {
    fn new(shared: &Shared, uuid: &str) -> Self {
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
fn timeline(shared: &Shared, uuid: &str) -> Vec<Activity> {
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

impl App {
    /// Bookkeeping for the open conversation, done before it is drawn: load
    /// its newest history the first time, note what is unread for the
    /// divider (once per opening), then mark everything as read.
    pub(super) fn open_conversation(&mut self, uuid: &str) {
        self.ensure_loaded(uuid);
        if self.unread_marker.as_ref().map(|u| u.uuid.as_str()) != Some(uuid) {
            self.unread_marker = Some(UnreadMarker::new(&self.shared, uuid));
        }
        self.shared.mark_conversation_seen(uuid);
    }

    pub(super) fn chat(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        contacts: &[Contact],
        actions: &mut Vec<Action>,
    ) {
        let Some(c) = self
            .selected
            .as_ref()
            .and_then(|id| contacts.iter().find(|c| &c.uuid == id))
            .cloned()
        else {
            welcome(ui, &self.shared.config().download_dir, pal, actions);
            return;
        };
        let download_dir = self.shared.config().download_dir;

        egui::Panel::top("chat_header")
            .frame(Frame::new().fill(pal.header).inner_margin(Margin {
                left: 16,
                right: 10,
                top: 12,
                bottom: 12,
            }))
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    avatar(ui, 21.0, &c.name, &c.uuid, Some(c.online), pal.header);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&c.name).strong().size(15.5).color(pal.text));
                        // The avatar's dot already shows the state in colour.
                        let status = if c.online { "online" } else { "offline" };
                        ui.label(RichText::new(status).size(12.5).color(pal.sub));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::TRASH, "Clear conversation", pal).clicked() {
                            actions.push(Action::AskClear(c.uuid.clone(), c.name.clone()));
                        }
                        if icon_button(ui, icon::FOLDER_OPEN, "Open received files", pal).clicked()
                        {
                            actions.push(Action::Open(download_dir.clone()));
                        }
                    });
                });
            });

        egui::Panel::bottom("composer")
            .frame(
                Frame::new()
                    .fill(pal.header)
                    .inner_margin(Margin::symmetric(16, 12)),
            )
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                let draft = self.drafts.entry(c.uuid.clone()).or_default();
                composer(ui, &c, draft, pal, actions);
            });

        let timeline = timeline(&self.shared, &c.uuid);
        let more = self
            .conversations
            .get(&c.uuid)
            .is_some_and(|conv| conv.more);
        let (divider_at, unread_count) = self
            .unread_marker
            .as_ref()
            .map_or((None, 0), |u| (u.first, u.count));

        ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(12.0);
                if more {
                    ui.vertical_centered(|ui| {
                        if ui
                            .add(chip_button(
                                icon::CLOCK_COUNTER_CLOCKWISE,
                                "Show earlier messages",
                                pal.accent,
                            ))
                            .clicked()
                        {
                            actions.push(Action::ShowEarlier(c.uuid.clone()));
                        }
                    });
                    ui.add_space(8.0);
                }
                if timeline.is_empty() {
                    ui.add_space(40.0);
                    empty_state(
                        ui,
                        icon::PAPER_PLANE_TILT,
                        &format!("Say hello to {}", c.name),
                        "Type a message below, or drop files and folders anywhere in this window.",
                        pal,
                    );
                }
                // Consecutive bubbles from the same side form a run: only the
                // first has a tail, and runs are spaced further apart.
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
                        ui.add_space(6.0);
                        chip(ui, &day_label(day), pal);
                        last_day = Some(day);
                        new_run = true;
                    }
                    if !divider_done && divider_at.is_some_and(|first| item.created() >= first) {
                        divider_done = true;
                        unread_divider(ui, unread_count, pal);
                        new_run = true;
                    }
                    ui.add_space(if new_run { 10.0 } else { 2.0 });
                    match item {
                        Activity::Transfer(t) => {
                            transfer_bubble(ui, t, &c, new_run, &mut self.rates, pal, actions)
                        }
                        Activity::Message(m) => message_bubble(ui, m, &c, new_run, pal, actions),
                    }
                    last_side = Some(side);
                }
                ui.add_space(16.0);
            });
    }

    /// Load the newest page of a conversation from history the first time it's opened.
    fn ensure_loaded(&mut self, uuid: &str) {
        if self.conversations.contains_key(uuid) {
            return;
        }
        let conversation = self
            .shared
            .history
            .get()
            .and_then(|h| h.load_page(&self.shared, uuid, None).ok())
            .map(|page| Conversation {
                oldest: page.oldest,
                more: page.more,
            })
            .unwrap_or_default();
        self.conversations.insert(uuid.to_string(), conversation);
    }

    /// Load the page of history before the oldest item shown.
    pub(super) fn show_earlier(&mut self, uuid: &str) {
        let oldest = self.conversations.get(uuid).and_then(|c| c.oldest);
        if let Some(h) = self.shared.history.get()
            && let Ok(page) = h.load_page(&self.shared, uuid, oldest)
            && let Some(c) = self.conversations.get_mut(uuid)
        {
            c.oldest = page.oldest.or(c.oldest);
            c.more = page.more;
        }
    }
}

/// The "N unread messages" divider across the conversation.
fn unread_divider(ui: &mut egui::Ui, count: usize, pal: &Palette) {
    if count == 0 {
        return;
    }
    let text = if count == 1 {
        "1 unread message".to_string()
    } else {
        format!("{count} unread messages")
    };
    ui.add_space(8.0);
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    ui.painter()
        .rect_filled(band, 0.0, pal.chip.gamma_multiply(0.45));
    let g = ui
        .painter()
        .layout_no_wrap(text, FontId::proportional(12.5), pal.sub);
    let r = egui::Rect::from_center_size(band.center(), g.size() + vec2(24.0, 10.0));
    ui.painter().rect_filled(r, 8.0, pal.chip);
    ui.painter().galley(r.center() - g.size() / 2.0, g, pal.sub);
}

/// A centered date label in the chat stream, WhatsApp-style.
fn chip(ui: &mut egui::Ui, text: &str, pal: &Palette) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(12.5), pal.sub);
    let size = galley.size() + vec2(24.0, 12.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), size.y), Sense::hover());
    let rect = egui::Rect::from_center_size(row.center(), size);
    ui.painter().rect_filled(
        rect.translate(vec2(0.0, 1.0)),
        8.0,
        Color32::from_black_alpha(20),
    );
    ui.painter().rect_filled(rect, 8.0, pal.chip);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, pal.sub);
    ui.add_space(4.0);
}

fn day_label(day: NaiveDate) -> String {
    let today = Local::now().date_naive();
    if day == today {
        "Today".into()
    } else if today.pred_opt() == Some(day) {
        "Yesterday".into()
    } else {
        day.format("%-d %B %Y").to_string()
    }
}
