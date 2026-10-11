//! The message box at the bottom of a conversation.

use egui::{self, Align2, Frame, Id, Margin, ScrollArea, Sense, TextEdit, Vec2, vec2};
use egui_phosphor::{fill, regular as icon};

use super::Action;
use super::contacts::Contact;
use super::style::{Palette, fill_font};
use super::widgets::icon_button;

/// Longest message the box accepts (characters; stays below the 64 KB wire limit).
pub(super) const MAX_MESSAGE_CHARS: usize = 16_000;

/// The message box grows with its text up to this height, then scrolls.
const MAX_FIELD_HEIGHT: f32 = 120.0;

/// The bottom bar: attach buttons, the message box and the send button.
/// Enter sends; Alt+Enter (or Shift+Enter) starts a new line.
pub fn composer(
    ui: &mut egui::Ui,
    c: &Contact,
    draft: &mut String,
    editing: bool,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    use egui::{Event, Key, KeyboardShortcut, Modifiers};

    let edit_id = Id::new(("composer", &c.uuid));
    let mut send_now = false;
    if ui.memory(|m| m.has_focus(edit_id)) {
        ui.input_mut(|i| {
            // The text box knows one "new line" shortcut; map Shift+Enter onto it.
            for event in &mut i.events {
                if let Event::Key {
                    key: Key::Enter,
                    modifiers,
                    ..
                } = event
                    && modifiers.shift
                    && !modifiers.alt
                {
                    modifiers.shift = false;
                    modifiers.alt = true;
                }
            }
            // Plain Enter only: `consume_key` would also match Alt/Shift+Enter.
            let before = i.events.len();
            i.events.retain(|e| {
                !matches!(e, Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none())
            });
            send_now = i.events.len() != before;
        });
    }

    if editing {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("{}  Editing message", icon::PENCIL_SIMPLE))
                    .size(12.5)
                    .color(pal.accent),
            );
            if ui
                .add(
                    egui::Button::new(egui::RichText::new("Cancel").size(12.5).color(pal.sub))
                        .frame(false),
                )
                .clicked()
                || ui.input(|i| i.key_pressed(Key::Escape))
            {
                actions.push(Action::CancelEdit);
            }
        });
        ui.add_space(4.0);
    }
    ui.horizontal(|ui| {
        let blocked = c.cannot_send();
        ui.add_enabled_ui(blocked.is_none(), |ui| {
            if icon_button(ui, icon::PAPERCLIP, "Send files", pal).clicked() {
                actions.push(Action::PickFiles);
            }
            if icon_button(ui, icon::FOLDER_SIMPLE, "Send folder", pal).clicked() {
                actions.push(Action::PickFolder);
            }
        });
        ui.add_space(4.0);
        let field_w = (ui.available_width() - 52.0).max(120.0);
        Frame::new()
            .fill(pal.field)
            .corner_radius(21)
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.set_width(field_w - 32.0);
                // Room up to the scroll limit: a scroll area is also capped by the
                // space around it, and the row alone is shorter than one line of
                // text. Top-down, so the text box keeps its own height in that room.
                ui.set_max_height(MAX_FIELD_HEIGHT);
                let hint = blocked
                    .clone()
                    .unwrap_or_else(|| "Type a message".to_string());
                ui.vertical(|ui| {
                    ScrollArea::vertical()
                        .max_height(MAX_FIELD_HEIGHT)
                        .min_scrolled_height(0.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::multiline(draft)
                                    .id(edit_id)
                                    .hint_text(hint)
                                    .frame(Frame::NONE)
                                    .desired_rows(1)
                                    .desired_width(f32::INFINITY)
                                    .return_key(KeyboardShortcut::new(Modifiers::ALT, Key::Enter))
                                    .char_limit(MAX_MESSAGE_CHARS),
                            );
                        });
                });
            });
        let can_send = blocked.is_none() && !draft.trim().is_empty();
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::click());
        // A green circle once there's something to send; a plain grey icon before.
        if can_send {
            ui.painter().circle_filled(rect.center(), 21.0, pal.accent);
        }
        ui.painter().text(
            rect.center() + vec2(1.0, 0.0),
            Align2::CENTER_CENTER,
            fill::PAPER_PLANE_RIGHT,
            fill_font(if can_send { 19.0 } else { 22.0 }),
            if can_send { pal.on_accent } else { pal.sub },
        );
        let resp = resp.on_hover_text("Send (Enter) · Alt+Enter for a new line");
        if can_send {
            resp.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        if can_send && (send_now || resp.clicked()) {
            let text = draft.trim().to_string();
            if editing {
                actions.push(Action::SaveEdit(text));
            } else {
                actions.push(Action::SendText(text));
                draft.clear();
            }
            ui.memory_mut(|m| m.request_focus(edit_id));
        }
    });
}
