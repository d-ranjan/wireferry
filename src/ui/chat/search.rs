//! Searching the open conversation: a panel beside the chat with a search box
//! and the matching messages and files, newest first. Clicking a result
//! scrolls the conversation to it and highlights it for a moment.

use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{self, Frame, Id, Key, Margin, RichText, ScrollArea, Sense, Stroke, TextEdit};
use egui_phosphor::regular as icon;
use lanshare::model::{Direction, Shared};
use lanshare::search::{self, Hit, Query};

use super::day_label;
use crate::ui::Action;
use crate::ui::style::{Palette, semibold};
use crate::ui::widgets::icon_button;

/// Most results listed.
const LIMIT: usize = 100;
/// How long a result stays highlighted in the conversation.
const HIGHLIGHT: Duration = Duration::from_millis(2000);

/// The search panel's state for one conversation.
pub struct ChatSearch {
    /// The conversation searched.
    pub uuid: String,
    text: String,
    /// What `hits` were found for.
    searched: String,
    hits: Vec<Hit>,
    more: bool,
    /// Put the cursor in the search box on the next frame.
    focus: bool,
}

impl ChatSearch {
    pub fn new(uuid: String) -> Self {
        Self {
            uuid,
            text: String::new(),
            searched: String::new(),
            hits: Vec::new(),
            more: false,
            focus: true,
        }
    }

    /// Put the cursor back in the search box (Ctrl+F while it's open).
    pub fn focus(&mut self) {
        self.focus = true;
    }
}

/// A result being shown in the conversation: scrolled to once, then
/// highlighted until it fades.
pub struct Jump {
    pub uuid: String,
    pub id: String,
    started: Instant,
    scrolled: bool,
}

impl Jump {
    pub fn new(uuid: String, id: String) -> Self {
        Self {
            uuid,
            id,
            started: Instant::now(),
            scrolled: false,
        }
    }

    /// Scroll to the item drawn in `row` (the first time) and paint the
    /// highlight over it. Returns false once the highlight is over.
    pub fn show(&mut self, ui: &mut egui::Ui, row: egui::Rect, pal: &Palette) -> bool {
        if !self.scrolled {
            ui.scroll_to_rect(row, Some(egui::Align::Center));
            self.scrolled = true;
        }
        let t = self.started.elapsed().as_secs_f32() / HIGHLIGHT.as_secs_f32();
        if t >= 1.0 {
            return false;
        }
        // Full strength for the first half, then fade out.
        let strength = if t < 0.5 { 1.0 } else { (1.0 - t) * 2.0 };
        ui.painter()
            .rect_filled(row, 0.0, pal.accent.gamma_multiply(0.22 * strength));
        ui.ctx().request_repaint();
        true
    }
}

/// The panel: title, search box and results. `name` is the device's.
pub fn search_panel(
    ui: &mut egui::Ui,
    search: &mut ChatSearch,
    shared: &Shared,
    name: &str,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    Frame::new()
        .fill(pal.header)
        .inner_margin(Margin {
            left: 6,
            right: 16,
            top: 14,
            bottom: 14,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if icon_button(ui, icon::X, "Close search (Esc)", pal).clicked() {
                    actions.push(Action::CloseSearch);
                }
                ui.label(
                    RichText::new("Search messages")
                        .font(semibold(15.5))
                        .color(pal.text),
                );
            });
        });

    // Search box: a rounded pill with a magnifier, like the device search.
    Frame::new()
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            Frame::new()
                .fill(pal.header)
                .corner_radius(18)
                .inner_margin(Margin::symmetric(12, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(icon::MAGNIFYING_GLASS)
                                .size(16.0)
                                .color(pal.sub),
                        );
                        let field = ui.add(
                            TextEdit::singleline(&mut search.text)
                                .id(Id::new(("chat_search", &search.uuid)))
                                .hint_text("Search")
                                .frame(Frame::NONE)
                                .desired_width(f32::INFINITY),
                        );
                        if std::mem::take(&mut search.focus) {
                            field.request_focus();
                        }
                        // Esc ends the search (the box gives up focus on Esc first).
                        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                            actions.push(Action::CloseSearch);
                        }
                    });
                });
        });

    if search.text != search.searched {
        let query = Query::new(&search.text);
        (search.hits, search.more) = search::search(shared, &search.uuid, &query, LIMIT);
        search.searched = search.text.clone();
    }
    let query = Query::new(&search.searched);

    if query.is_empty() {
        note(
            ui,
            &format!("Find messages and files in your conversation with {name}."),
            pal,
        );
        return;
    }
    if search.hits.is_empty() {
        note(ui, "No results", pal);
        return;
    }
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for hit in &search.hits {
                if result_row(ui, hit, &query, pal).clicked() {
                    actions.push(Action::JumpTo {
                        uuid: search.uuid.clone(),
                        id: hit.id.clone(),
                        created: hit.created,
                    });
                }
            }
            if search.more {
                note(ui, &format!("Showing the newest {LIMIT} results."), pal);
            }
        });
}

/// A centred line of grey text in the panel.
fn note(ui: &mut egui::Ui, text: &str, pal: &Palette) {
    ui.add_space(24.0);
    Frame::new()
        .inner_margin(Margin::symmetric(24, 0))
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add(egui::Label::new(RichText::new(text).size(13.0).color(pal.sub)).wrap());
            });
        });
}

/// One result: when, then the text with the search words highlighted.
fn result_row(ui: &mut egui::Ui, hit: &Hit, query: &Query, pal: &Palette) -> egui::Response {
    let width = ui.available_width();
    // The hover background goes under the text, which is laid out first.
    let background = ui.painter().add(egui::Shape::Noop);
    let shown = Frame::new()
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.set_width(width - 32.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(RichText::new(when(hit.created)).size(12.0).color(pal.sub));
                ui.add(egui::Label::new(snippet(hit, query, width - 32.0, pal)).selectable(false));
            });
        });
    let rect = shown.response.rect;
    let response = ui
        .interact(rect, ui.id().with(("search_hit", &hit.id)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.hovered() {
        ui.painter()
            .set(background, egui::Shape::rect_filled(rect, 0.0, pal.hover));
    }
    ui.painter().hline(
        rect.left() + 16.0..=rect.right(),
        rect.bottom() - 0.5,
        Stroke::new(1.0_f32, pal.line),
    );
    response
}

/// Time for today, otherwise the day.
fn when(t: DateTime<Local>) -> String {
    if t.date_naive() == Local::now().date_naive() {
        t.format("%H:%M").to_string()
    } else {
        day_label(t.date_naive())
    }
}

/// Up to two lines of the item's text with the search words in the accent
/// colour. A long message starts shortly before the first match, so the
/// match is visible.
fn snippet(hit: &Hit, query: &Query, width: f32, pal: &Palette) -> LayoutJob {
    let plain = egui::FontId::proportional(14.0);
    let mut job = LayoutJob::default();
    let prefix = match (hit.files, hit.direction) {
        (Some(n), _) if n > 1 => format!("{}  ", icon::FOLDER_SIMPLE),
        (Some(_), _) => format!("{}  ", icon::FILE),
        (None, Direction::Outgoing) => "You: ".to_string(),
        (None, Direction::Incoming) => String::new(),
    };
    job.append(&prefix, 0.0, TextFormat::simple(plain.clone(), pal.sub));

    let text = hit.text.replace(['\n', '\r'], " ");
    let first = query.highlights(&text).first().map_or(0, |r| r.start);
    let text = if first > 60 {
        // Start a few words before the first match.
        let from = text[..first]
            .char_indices()
            .rev()
            .nth(30)
            .map_or(0, |(i, _)| i);
        format!("…{}", &text[from..])
    } else {
        text
    };
    let mut at = 0;
    for r in query.highlights(&text) {
        job.append(
            &text[at..r.start],
            0.0,
            TextFormat::simple(plain.clone(), pal.text),
        );
        job.append(
            &text[r.clone()],
            0.0,
            TextFormat::simple(semibold(14.0), pal.accent),
        );
        at = r.end;
    }
    job.append(&text[at..], 0.0, TextFormat::simple(plain, pal.text));
    job.wrap = TextWrapping {
        max_width: width,
        max_rows: 2,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    job
}
