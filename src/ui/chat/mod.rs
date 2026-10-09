//! The conversation with the selected device: header, timeline and composer.

mod bubble;
mod message;
mod search;
mod transfer;

use message::message_bubble;
use search::search_panel;
pub use search::{ChatSearch, Jump};
pub use transfer::Rates;
use transfer::transfer_bubble;

use chrono::{DateTime, Local, NaiveDate};
use egui::{
    self, Align, Color32, FontId, Frame, Key, Layout, Margin, Modifiers, RichText, ScrollArea,
    Sense, pos2, vec2,
};
use egui_phosphor::regular as icon;
use lanshare::model::{Compat, Direction, Shared, lock};
use lanshare::secure::DeviceTrust;

use super::composer::composer;
use super::contacts::{Activity, Contact};
use super::cowork::{CoworkAction, banners, chips};
use super::pairing::{changed_key_banner, contact_request_banner};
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
        let download_dir = self
            .shared
            .existing_chat_folder(&c.name)
            .unwrap_or_else(|| self.shared.config().download_dir);
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            actions.push(Action::OpenSearch);
        }

        // The search and folder panels share the right side.
        if self.search.as_ref().is_some_and(|s| s.uuid == c.uuid) {
            self.cowork.panel = None;
        }
        // The search panel spans the whole height, beside the header too.
        if let Some(search) = self.search.as_mut().filter(|s| s.uuid == c.uuid) {
            let width = (ui.available_width() * 0.4).clamp(240.0, 340.0);
            egui::Panel::right("chat_search")
                .resizable(false)
                .default_size(width)
                .size_range(width..=width)
                .frame(Frame::new().fill(pal.side))
                .show_inside(ui, |ui| {
                    search_panel(ui, search, &self.shared, &c.name, pal, actions)
                });
        }

        self.cowork_panel(ui, &c.uuid, pal, actions);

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
                        ui.spacing_mut().item_spacing.y = 2.0;
                        // `horizontal` is at least this tall, which spread the two lines.
                        ui.spacing_mut().interact_size.y = 0.0;
                        ui.label(RichText::new(&c.name).strong().size(15.5).color(pal.text));
                        // The avatar's dot already shows the state in colour.
                        let (status, color) = match (c.online, c.compat) {
                            (false, _) => ("offline", pal.sub),
                            (true, Compat::Same) => ("online", pal.sub),
                            (true, Compat::Older) => ("online · older LANShare", pal.danger),
                            (true, Compat::Newer) => ("online · newer LANShare", pal.danger),
                        };
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(RichText::new(status).size(12.5).color(color));
                            if c.in_contacts {
                                ui.label(
                                    RichText::new(format!("· {} contact", icon::ADDRESS_BOOK))
                                        .size(12.5)
                                        .color(pal.accent),
                                );
                            }
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::TRASH, "Clear conversation", pal).clicked() {
                            actions.push(Action::AskClear(c.uuid.clone(), c.name.clone()));
                        }
                        if icon_button(ui, icon::FOLDER_OPEN, "Open received files", pal).clicked()
                        {
                            actions.push(Action::Open(download_dir.clone()));
                        }
                        if icon_button(ui, icon::MAGNIFYING_GLASS, "Search (Ctrl+F)", pal).clicked()
                        {
                            actions.push(Action::OpenSearch);
                        }
                        if c.in_contacts {
                            if icon_button(ui, icon::USER_MINUS, "Remove from contacts", pal)
                                .clicked()
                            {
                                actions
                                    .push(Action::AskRemoveContact(c.uuid.clone(), c.name.clone()));
                            }
                        } else if c.request.is_none()
                            && icon_button(ui, icon::USER_PLUS, "Add to contacts", pal).clicked()
                        {
                            actions.push(Action::AddContact(c.uuid.clone()));
                        }
                        if self.shared.cowork.get().is_some()
                            && icon_button(
                                ui,
                                icon::FOLDER_SIMPLE_USER,
                                "Work on a folder together",
                                pal,
                            )
                            .clicked()
                        {
                            actions.push(Action::Cowork(CoworkAction::Share(c.uuid.clone())));
                        }
                    });
                });
            });
        if c.trust == DeviceTrust::Changed {
            egui::Panel::top("changed_key")
                .frame(Frame::new())
                .show_separator_line(false)
                .show_inside(ui, |ui| changed_key_banner(ui, &c, pal, actions));
        }
        if let Some(request) = &c.request {
            egui::Panel::top("contact_request")
                .frame(Frame::new())
                .show_separator_line(false)
                .show_inside(ui, |ui| {
                    contact_request_banner(ui, &c, request, pal, actions)
                });
        }

        if let Some(engine) = self.shared.cowork.get() {
            egui::Panel::top("cowork_strip")
                .resizable(false)
                .frame(Frame::new())
                .show_separator_line(false)
                .show_inside(ui, |ui| {
                    let open = self.cowork.panel.as_deref();
                    chips(ui, engine, &c.uuid, open, pal, actions);
                    banners(ui, engine, &c.uuid, pal, actions);
                });
        }

        egui::Panel::bottom("composer")
            .frame(
                Frame::new()
                    .fill(pal.header)
                    .inner_margin(Margin::symmetric(16, 12)),
            )
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                let editing = self
                    .editing
                    .as_ref()
                    .is_some_and(|(uuid, _)| *uuid == c.uuid);
                let draft = if editing {
                    &mut self.edit_text
                } else {
                    self.drafts.entry(c.uuid.clone()).or_default()
                };
                composer(ui, &c, draft, editing, pal, actions);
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
                    let top = ui.cursor().top();
                    let id = match item {
                        Activity::Transfer(t) => {
                            transfer_bubble(ui, t, &c, new_run, &mut self.rates, pal, actions);
                            &t.id
                        }
                        Activity::Message(m) => {
                            message_bubble(ui, m, &c, new_run, pal, actions);
                            &m.id
                        }
                    };
                    // A search result being shown: scroll to it and highlight it.
                    if let Some(jump) = self
                        .jump
                        .as_mut()
                        .filter(|j| j.uuid == c.uuid && &j.id == id)
                    {
                        let row = egui::Rect::from_min_max(
                            pos2(ui.max_rect().left(), top - 3.0),
                            pos2(ui.max_rect().right(), ui.cursor().top() + 3.0),
                        );
                        if !jump.show(ui, row, pal) {
                            self.jump = None;
                        }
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

    /// Load history back to `created`, so an item from then is in the timeline.
    pub(super) fn load_until(&mut self, uuid: &str, created: DateTime<Local>) {
        self.ensure_loaded(uuid);
        while let Some(c) = self.conversations.get(uuid) {
            if !c.more || c.oldest.is_none_or(|oldest| oldest <= created) {
                break;
            }
            let before = c.oldest;
            self.show_earlier(uuid);
            if self.conversations.get(uuid).and_then(|c| c.oldest) == before {
                break; // nothing more could be loaded
            }
        }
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
