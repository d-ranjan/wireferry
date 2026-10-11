//! Send to many: the button above the device list and its dialog. Each ticked
//! device gets an ordinary copy in its own conversation (docs/using.md#sending-to-many).

use std::collections::HashSet;
use std::path::PathBuf;

use egui::{
    self, Align, Align2, Color32, FontId, Frame, Id, Layout, Margin, RichText, ScrollArea, Sense,
    Shadow, Stroke, TextEdit, Vec2, pos2, vec2,
};
use egui_phosphor::regular as icon;
use lanshare::model::Compat;
use lanshare::secure::DeviceTrust;

use super::Action;
use super::composer::MAX_MESSAGE_CHARS;
use super::contacts::Contact;
use super::style::Palette;
use super::widgets::{chip_button, hover_ring, paint_avatar, pill, truncated};

/// The open dialog: who is ticked, and what goes to them.
#[derive(Default)]
pub struct SendToMany {
    /// Ticked devices (ids). A device that can't be sent to any more stays
    /// in here but isn't sent to.
    pub picked: HashSet<String>,
    pub text: String,
    /// Files and folders to send, in the order they were added.
    pub paths: Vec<PathBuf>,
    /// The search field above the list.
    pub filter: String,
    /// The devices that can't be sent to are shown, not folded away.
    pub unfolded: bool,
}

impl SendToMany {
    /// The ticked devices that can be sent to right now, in list order.
    pub fn targets<'a>(&self, contacts: &'a [Contact]) -> Vec<&'a Contact> {
        choices(contacts)
            .into_iter()
            .filter(|c| c.unavailable.is_none() && self.picked.contains(&c.contact.uuid))
            .map(|c| c.contact)
            .collect()
    }

    /// Whether Send does something: someone to send to, and something to send.
    pub fn can_send(&self, contacts: &[Contact]) -> bool {
        !self.targets(contacts).is_empty() && self.has_content()
    }

    fn has_content(&self) -> bool {
        !self.text.trim().is_empty() || !self.paths.is_empty()
    }

    /// Adds files or folders, each once.
    pub fn add_paths(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            if !self.paths.contains(&p) {
                self.paths.push(p);
            }
        }
    }
}

/// A device in the dialog's list.
pub struct Choice<'a> {
    pub contact: &'a Contact,
    /// Why it can't be ticked, if it can't.
    pub unavailable: Option<&'static str>,
}

/// The dialog's list: contacts first, then everyone else; in each group the
/// devices that can be sent to come first, otherwise in the device list's order.
pub fn choices(contacts: &[Contact]) -> Vec<Choice<'_>> {
    let mut list: Vec<Choice> = contacts
        .iter()
        .map(|c| Choice {
            contact: c,
            unavailable: unavailable(c),
        })
        .collect();
    list.sort_by_key(|c| (!c.contact.in_contacts, c.unavailable.is_some()));
    list
}

/// What the list shows: the devices whose name matches `filter`, and how
/// many that can't be sent to are folded into one row at the end. They are
/// folded unless `unfolded`, and never while searching, so a device found by
/// name always shows why it can't be ticked.
pub fn shown<'l, 'a>(
    list: &'l [Choice<'a>],
    filter: &str,
    unfolded: bool,
) -> (Vec<&'l Choice<'a>>, usize) {
    let filter = filter.trim().to_lowercase();
    let matching = list
        .iter()
        .filter(|c| filter.is_empty() || c.contact.name.to_lowercase().contains(&filter));
    if unfolded || !filter.is_empty() {
        return (matching.collect(), 0);
    }
    let (rows, folded): (Vec<&Choice>, Vec<&Choice>) =
        matching.partition(|c| c.unavailable.is_none());
    (rows, folded.len())
}

/// Short form of [`Contact::cannot_send`], for a row of the list.
fn unavailable(c: &Contact) -> Option<&'static str> {
    if !c.online {
        return Some("Offline");
    }
    match c.compat {
        Compat::Older => Some("Has an older LANShare"),
        Compat::Newer => Some("Has a newer LANShare"),
        Compat::Same if c.trust == DeviceTrust::Changed => Some("Needs confirming"),
        Compat::Same => None,
    }
}

/// What the toast says once it is sent.
pub fn sending_text(devices: usize) -> String {
    match devices {
        1 => "Sending to 1 device".into(),
        n => format!("Sending to {n} devices"),
    }
}

/// The button under the search field.
pub fn many_button(ui: &mut egui::Ui, pal: &Palette, actions: &mut Vec<Action>) {
    Frame::new()
        .inner_margin(Margin {
            left: 12,
            right: 12,
            top: 2,
            bottom: 6,
        })
        .show(ui, |ui| {
            if ui
                .add(chip_button(icon::USERS_THREE, "Send to many", pal.accent))
                .clicked()
            {
                actions.push(Action::OpenMany);
            }
        });
}

/// The dialog. Ticking devices and typing only change `dialog` (widget state);
/// everything else is an [`Action`].
pub fn many_modal(
    ctx: &egui::Context,
    dialog: &mut SendToMany,
    contacts: &[Contact],
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let frame = Frame::new()
        .fill(pal.card)
        .corner_radius(16)
        .inner_margin(Margin::same(24))
        .shadow(Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(90),
        });
    let list = choices(contacts);
    let response = egui::Modal::new(Id::new("send_to_many"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 20.0, pal.accent.gamma_multiply(0.14));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    icon::USERS_THREE,
                    FontId::proportional(20.0),
                    pal.accent,
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Send to many")
                        .size(17.0)
                        .strong()
                        .color(pal.text),
                );
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new("Each device gets its own copy, in its own chat.")
                    .size(13.0)
                    .color(pal.sub),
            );
            ui.add_space(12.0);

            // The list takes what the window has to spare, between about
            // three and seven rows.
            let spare = ctx.content_rect().height() - 470.0;
            device_list(ui, dialog, &list, spare.clamp(144.0, 336.0), pal);
            ui.add_space(12.0);

            Frame::new()
                .fill(pal.header)
                .corner_radius(10)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut dialog.text)
                            .hint_text("Message")
                            .frame(Frame::NONE)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .char_limit(MAX_MESSAGE_CHARS),
                    );
                });
            attachments(ui, dialog, pal, actions);
            ui.add_space(16.0);

            let can_send = dialog.can_send(contacts);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add(chip_button(icon::PAPERCLIP, "Files…", pal.accent))
                        .clicked()
                    {
                        actions.push(Action::ManyFiles);
                    }
                    if ui
                        .add(chip_button(icon::FOLDER_SIMPLE, "Folder…", pal.accent))
                        .clicked()
                    {
                        actions.push(Action::ManyFolder);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let send =
                            ui.add_enabled(can_send, pill(icon::PAPER_PLANE_RIGHT, "Send", pal));
                        if send.clicked() {
                            actions.push(Action::SendMany);
                        }
                        let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(17)
                            .min_size(vec2(0.0, 34.0));
                        let r = ui.add(cancel);
                        hover_ring(ui, &r, pal);
                        if r.clicked() {
                            actions.push(Action::CloseMany);
                        }
                    });
                },
            );
        });
    if response.should_close() {
        actions.push(Action::CloseMany);
    }
}

/// The search field, how many are ticked, Select all, and the devices to tick.
fn device_list(
    ui: &mut egui::Ui,
    dialog: &mut SendToMany,
    list: &[Choice],
    max_height: f32,
    pal: &Palette,
) {
    if !list.is_empty() {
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
                    ui.add(
                        TextEdit::singleline(&mut dialog.filter)
                            .id(Id::new("send_to_many_filter"))
                            .hint_text("Search devices")
                            .frame(Frame::NONE)
                            .desired_width(f32::INFINITY),
                    );
                });
            });
        ui.add_space(8.0);
    }
    let (rows, folded) = shown(list, &dialog.filter, dialog.unfolded);
    let ticked = list
        .iter()
        .filter(|c| c.unavailable.is_none() && dialog.picked.contains(&c.contact.uuid))
        .count();
    // Select all works on what is shown, so a search narrows it.
    let selectable: Vec<&str> = rows
        .iter()
        .filter(|c| c.unavailable.is_none())
        .map(|c| c.contact.uuid.as_str())
        .collect();
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 22.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            let count = match ticked {
                0 => "Pick the devices".to_string(),
                1 => "1 device picked".to_string(),
                n => format!("{n} devices picked"),
            };
            ui.label(RichText::new(count).size(12.5).color(pal.sub));
            if selectable.is_empty() {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let all = selectable.iter().all(|id| dialog.picked.contains(*id));
                let label = if all { "Select none" } else { "Select all" };
                let button = egui::Button::new(RichText::new(label).size(12.5).color(pal.accent))
                    .frame(false);
                if ui.add(button).clicked() {
                    for id in &selectable {
                        if all {
                            dialog.picked.remove(*id);
                        } else {
                            dialog.picked.insert(id.to_string());
                        }
                    }
                }
            });
        },
    );
    ui.add_space(4.0);
    Frame::new()
        .fill(pal.header)
        .corner_radius(10)
        .inner_margin(Margin::symmetric(0, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let empty = if list.is_empty() {
                Some("There are no devices yet.")
            } else if rows.is_empty() && folded == 0 {
                Some("No matching devices")
            } else {
                None
            };
            if let Some(text) = empty {
                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(text).size(13.0).color(pal.sub));
                });
                ui.add_space(10.0);
                return;
            }
            ScrollArea::vertical()
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let has_contacts = rows.iter().any(|c| c.contact.in_contacts);
                    let mut group = None;
                    for choice in &rows {
                        let in_contacts = choice.contact.in_contacts;
                        if group != Some(in_contacts) {
                            group = Some(in_contacts);
                            let title = match (in_contacts, has_contacts) {
                                (true, _) => "CONTACTS",
                                (false, true) => "OTHERS ON THE NETWORK",
                                (false, false) => "ON THE NETWORK",
                            };
                            section_title(ui, title, pal);
                        }
                        let uuid = &choice.contact.uuid;
                        let picked = dialog.picked.contains(uuid);
                        if device_row(ui, choice, picked, pal).clicked() {
                            if picked {
                                dialog.picked.remove(uuid);
                            } else {
                                dialog.picked.insert(uuid.clone());
                            }
                        }
                    }
                    // While searching everything matching is shown anyway.
                    let searching = !dialog.filter.trim().is_empty();
                    let fold = if folded > 0 {
                        Some(format!(
                            "{}  {folded} more can't be sent to now",
                            icon::CARET_DOWN
                        ))
                    } else if dialog.unfolded && !searching {
                        Some(format!(
                            "{}  Hide those that can't be sent to now",
                            icon::CARET_UP
                        ))
                    } else {
                        None
                    };
                    if let Some(text) = fold {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            let button =
                                egui::Button::new(RichText::new(text).size(12.5).color(pal.sub))
                                    .frame(false);
                            if ui.add(button).clicked() {
                                dialog.unfolded = !dialog.unfolded;
                            }
                        });
                        ui.add_space(4.0);
                    }
                });
        });
}

fn section_title(ui: &mut egui::Ui, title: &str, pal: &Palette) {
    Frame::new()
        .inner_margin(Margin {
            left: 12,
            right: 12,
            top: 8,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.label(RichText::new(title).size(11.0).color(pal.sub));
        });
}

/// A device with its round tick on the right; greyed out, with the reason,
/// when it can't be sent to.
fn device_row(ui: &mut egui::Ui, choice: &Choice, picked: bool, pal: &Palette) -> egui::Response {
    let c = choice.contact;
    let enabled = choice.unavailable.is_none();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), sense);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, picked, &c.name)
    });
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter_at(rect);
    let bg = if enabled && resp.hovered() {
        pal.hover
    } else {
        pal.header
    };
    p.rect_filled(rect, 0.0, bg);
    paint_avatar(
        &p,
        pos2(rect.left() + 12.0 + 16.0, rect.center().y),
        16.0,
        &c.name,
        &c.uuid,
        Some(c.online),
        bg,
    );
    let x = rect.left() + 56.0;
    let tick = pos2(rect.right() - 12.0 - 10.0, rect.center().y);
    let width = tick.x - 10.0 - 12.0 - x;
    let name_color = if enabled { pal.text } else { pal.sub };
    let name = truncated(&p, &c.name, FontId::proportional(15.0), name_color, width);
    match choice.unavailable {
        None => {
            let y = rect.center().y - name.size().y / 2.0;
            p.galley(pos2(x, y), name, name_color);
        }
        Some(why) => {
            p.galley(pos2(x, rect.top() + 6.0), name, name_color);
            let why = truncated(&p, why, FontId::proportional(12.0), pal.sub, width);
            p.galley(pos2(x, rect.top() + 26.0), why, pal.sub);
        }
    }
    if enabled {
        if picked {
            p.circle_filled(tick, 10.0, pal.accent);
            p.text(
                tick,
                Align2::CENTER_CENTER,
                icon::CHECK,
                FontId::proportional(13.0),
                pal.on_accent,
            );
        } else {
            p.circle_stroke(tick, 9.5, Stroke::new(1.5_f32, pal.sub));
        }
    }
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// The files and folders added so far, each with a ✕ to take it out again.
fn attachments(ui: &mut egui::Ui, dialog: &SendToMany, pal: &Palette, actions: &mut Vec<Action>) {
    if dialog.paths.is_empty() {
        return;
    }
    // About three files; more scroll.
    ScrollArea::vertical()
        .id_salt("send_to_many_files")
        .max_height(118.0)
        .auto_shrink([false, true])
        .show(ui, |ui| attachment_rows(ui, dialog, pal, actions));
}

fn attachment_rows(
    ui: &mut egui::Ui,
    dialog: &SendToMany,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    for (i, path) in dialog.paths.iter().enumerate() {
        ui.add_space(6.0);
        let glyph = if path.is_dir() {
            icon::FOLDER
        } else {
            icon::FILE
        };
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        Frame::new()
            .stroke(Stroke::new(1.0_f32, pal.line))
            .corner_radius(10)
            .inner_margin(Margin {
                left: 10,
                right: 4,
                top: 2,
                bottom: 2,
            })
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 28.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(RichText::new(glyph).size(15.0).color(pal.accent));
                        let remove_w = 28.0;
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width() - remove_w, 28.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(name).size(13.0).color(pal.text),
                                    )
                                    .truncate(),
                                );
                            },
                        );
                        let (rect, r) =
                            ui.allocate_exact_size(Vec2::splat(remove_w), Sense::click());
                        if r.hovered() {
                            ui.painter()
                                .circle_filled(rect.center(), 12.0, pal.button_hover);
                        }
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            icon::X,
                            FontId::proportional(14.0),
                            if r.hovered() { pal.text } else { pal.sub },
                        );
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Remove")
                        });
                        if r.on_hover_text("Remove").clicked() {
                            actions.push(Action::RemoveManyPath(i));
                        }
                    },
                );
            });
    }
}
