//! Contacts and keys in a conversation: the contact request banner, the
//! dialog for removing a contact, the warning shown when a device's key
//! changed, and the dialog that confirms it again with a number (on both PCs).

use std::sync::Arc;

use egui::{
    self, Align, Align2, Color32, FontId, Frame, Id, Layout, Margin, RichText, Sense, Shadow,
    TextEdit, Vec2, vec2,
};
use egui_phosphor::regular as icon;
use lanshare::model::{PendingContact, lock};
use lanshare::secure::pairing::{format_number, parse_number};
use lanshare::secure::{Pairing, PairingState};

use super::contacts::Contact;
use super::style::Palette;
use super::widgets::{banner, banner_text, chip_button, hover_ring};
use super::{Action, App};

impl App {
    /// The request to show: the open conversation's first, then any other
    /// that is still going.
    pub(super) fn shown_pairing(&self) -> Option<Arc<Pairing>> {
        let showable = |p: &Pairing| {
            let state = p.state();
            state.is_open() || matches!(state, PairingState::Failed(_))
        };
        let pairings = lock(&self.shared.pairings);
        self.selected
            .as_ref()
            .and_then(|uuid| pairings.get(uuid))
            .filter(|p| showable(p))
            .or_else(|| pairings.values().find(|p| showable(p)))
            .cloned()
    }
}

/// The dialog for one request: on the PC asked it shows the number, on the
/// PC asking it takes the number.
pub fn pairing_modal(
    ctx: &egui::Context,
    pairing: &Arc<Pairing>,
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
    let name = &pairing.peer_name;
    let state = pairing.state();
    let response = egui::Modal::new(Id::new("pairing"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(400.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 20.0, pal.accent.gamma_multiply(0.14));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    icon::SHIELD_CHECK,
                    FontId::proportional(20.0),
                    pal.accent,
                );
                ui.add_space(6.0);
                let title = if pairing.incoming {
                    format!("{name} wants to confirm this PC")
                } else {
                    format!("Confirm {name}")
                };
                ui.label(RichText::new(title).size(17.0).strong().color(pal.text));
            });
            ui.add_space(14.0);
            let text = |ui: &mut egui::Ui, s: String| {
                ui.add(egui::Label::new(RichText::new(s).size(13.0).color(pal.sub)).wrap());
            };
            let waiting = |ui: &mut egui::Ui, s: String| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(16.0).color(pal.accent));
                    ui.label(RichText::new(s).size(13.0).color(pal.sub));
                });
            };
            let close = Action::ClosePairing(pairing.clone());
            let mut buttons: Vec<(String, bool, Action)> = Vec::new();
            match &state {
                PairingState::Connecting => {
                    waiting(ui, format!("Connecting to {name}…"));
                    buttons.push(("Cancel".into(), false, close));
                }
                PairingState::Showing(number) => {
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(format_number(*number))
                                .font(FontId::monospace(36.0))
                                .strong()
                                .color(pal.text),
                        );
                    });
                    ui.add_space(10.0);
                    text(
                        ui,
                        "If you know who is asking, tell them this number, for example over \
                         the phone. This closes by itself once they have typed it."
                            .into(),
                    );
                    buttons.push(("Decline".into(), false, close));
                }
                PairingState::Typing { tries_left, wrong } => {
                    text(
                        ui,
                        format!(
                            "{name} shows a number now. Ask for it, for example over the \
                             phone, and type it here."
                        ),
                    );
                    ui.add_space(12.0);
                    // What was typed so far is widget state, kept by egui.
                    let id = Id::new(("pairing number", &pairing.id));
                    let mut typed: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_default();
                    ui.vertical_centered(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut typed)
                                .font(FontId::monospace(28.0))
                                .hint_text("000 000")
                                .horizontal_align(Align::Center)
                                .char_limit(7)
                                .desired_width(170.0),
                        )
                        .request_focus();
                    });
                    typed.retain(|c| c.is_ascii_digit() || c == ' ');
                    // Checked as soon as all six digits are there.
                    if let Some(number) = parse_number(&typed) {
                        actions.push(Action::SubmitNumber(pairing.clone(), number));
                        typed.clear();
                    }
                    ui.data_mut(|d| d.insert_temp(id, typed));
                    if *wrong {
                        ui.add_space(8.0);
                        let left = match tries_left {
                            1 => "1 try left".to_string(),
                            n => format!("{n} tries left"),
                        };
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(format!("That's not the number. {left}."))
                                    .size(13.0)
                                    .color(pal.danger),
                            );
                        });
                    }
                    buttons.push(("Cancel".into(), false, close));
                }
                PairingState::Checking => {
                    waiting(ui, "Checking the number…".into());
                    buttons.push(("Cancel".into(), false, close));
                }
                PairingState::Failed(e) => {
                    text(ui, e.clone());
                    buttons.push((
                        "Ask again".into(),
                        true,
                        Action::Pair(pairing.peer_uuid.clone()),
                    ));
                    buttons.push(("Close".into(), false, close));
                }
                PairingState::Confirmed | PairingState::Dismissed => {}
            }
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for (label, primary, action) in buttons {
                        let (fill, color) = if primary {
                            (pal.accent, pal.on_accent)
                        } else {
                            (Color32::TRANSPARENT, pal.text)
                        };
                        let button = egui::Button::new(RichText::new(label).color(color))
                            .fill(fill)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(17)
                            .min_size(vec2(0.0, 34.0));
                        let r = ui.add(button);
                        if !primary {
                            hover_ring(ui, &r, pal);
                        }
                        if r.clicked() {
                            actions.push(action);
                        }
                    }
                },
            );
        });
    if response.should_close() {
        actions.push(Action::ClosePairing(pairing.clone()));
    }
}

/// Shown in a conversation when the device showed a different key than
/// before: nothing can be sent until it is confirmed again.
pub fn changed_key_banner(
    ui: &mut egui::Ui,
    c: &Contact,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    Frame::new()
        .fill(pal.danger.gamma_multiply(0.12))
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icon::SHIELD_WARNING)
                        .size(20.0)
                        .color(pal.danger),
                );
                ui.add_space(4.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(chip_button(icon::SHIELD_CHECK, "Confirm again", pal.accent))
                        .clicked()
                    {
                        actions.push(Action::Pair(c.uuid.clone()));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "LANShare couldn't confirm this is {}. If it was reset, \
                                     confirm it again before sending anything.",
                                    c.name
                                ))
                                .size(13.0)
                                .color(pal.text),
                            )
                            .wrap(),
                        );
                    });
                });
            });
        });
}

/// A contact request with this device: from it (Accept or Decline), or from
/// here (waiting, Cancel).
pub fn contact_request_banner(
    ui: &mut egui::Ui,
    c: &Contact,
    request: &PendingContact,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let name = &c.name;
    if request.incoming {
        banner(ui, pal.accent, icon::USER_PLUS, pal, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(chip_button(icon::CHECK, "Accept", pal.accent))
                    .clicked()
                {
                    actions.push(Action::AnswerContact(c.uuid.clone(), true));
                }
                if ui.add(chip_button(icon::X, "Decline", pal.sub)).clicked() {
                    actions.push(Action::AnswerContact(c.uuid.clone(), false));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    banner_text(ui, format!("{name} wants to add you to contacts"), pal);
                });
            });
        });
    } else {
        banner(ui, pal.sub, icon::HOURGLASS_MEDIUM, pal, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(chip_button(icon::X, "Cancel", pal.sub)).clicked() {
                    actions.push(Action::WithdrawContact(c.uuid.clone()));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    banner_text(ui, format!("Waiting for {name} to accept"), pal);
                });
            });
        });
    }
}

/// Asks before removing a contact; says what happens to shared folders.
pub fn remove_contact_modal(
    ctx: &egui::Context,
    name: &str,
    folders: usize,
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
    let response = egui::Modal::new(Id::new("remove_contact"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(
                RichText::new(format!("Remove {name} from contacts?"))
                    .size(17.0)
                    .strong()
                    .color(pal.text),
            );
            ui.add_space(10.0);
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
            ui.add(egui::Label::new(RichText::new(text).size(13.0).color(pal.sub)).wrap());
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let remove = egui::Button::new(RichText::new("Remove").color(pal.on_accent))
                        .fill(pal.danger)
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(17)
                        .min_size(vec2(0.0, 34.0));
                    if ui.add(remove).clicked() {
                        actions.push(Action::ConfirmRemoveContact);
                    }
                    let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text))
                        .fill(Color32::TRANSPARENT)
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(17)
                        .min_size(vec2(0.0, 34.0));
                    let r = ui.add(cancel);
                    hover_ring(ui, &r, pal);
                    if r.clicked() {
                        actions.push(Action::CancelRemoveContact);
                    }
                },
            );
        });
    if response.should_close() {
        actions.push(Action::CancelRemoveContact);
    }
}
