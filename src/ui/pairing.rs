//! The "Check the code" dialog, and the warning shown when a device's key
//! changed.

use std::sync::Arc;

use egui::{
    self, Align, Align2, Color32, FontId, Frame, Id, Layout, Margin, RichText, Sense, Shadow, Vec2,
    vec2,
};
use egui_phosphor::regular as icon;
use lanshare::model::lock;
use lanshare::secure::pairing::format_code;
use lanshare::secure::{Pairing, PairingState};

use super::contacts::Contact;
use super::style::Palette;
use super::widgets::chip_button;
use super::{Action, App};

impl App {
    /// The code check to show: the open conversation's first, then any other
    /// that is waiting for an answer here.
    pub(super) fn shown_pairing(&self) -> Option<Arc<Pairing>> {
        let showable = |p: &Pairing| {
            matches!(
                p.state(),
                PairingState::Connecting | PairingState::Code(_) | PairingState::Failed(_)
            )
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

/// The dialog for one code check.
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
                    format!("{name} wants to check the code")
                } else {
                    format!("Check the code with {name}")
                };
                ui.label(RichText::new(title).size(17.0).strong().color(pal.text));
            });
            ui.add_space(14.0);
            let text = |ui: &mut egui::Ui, s: String| {
                ui.add(egui::Label::new(RichText::new(s).size(13.0).color(pal.sub)).wrap());
            };
            let mut buttons: Vec<(String, bool, Action)> = Vec::new();
            match &state {
                PairingState::Connecting => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(16.0).color(pal.accent));
                        ui.label(
                            RichText::new(format!("Connecting to {name}…"))
                                .size(13.0)
                                .color(pal.sub),
                        );
                    });
                    buttons.push((
                        "Cancel".into(),
                        false,
                        Action::DismissPairing(pairing.clone()),
                    ));
                }
                PairingState::Code(code) => {
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(format_code(*code))
                                .font(FontId::monospace(36.0))
                                .strong()
                                .color(pal.text),
                        );
                    });
                    ui.add_space(10.0);
                    text(
                        ui,
                        format!(
                            "{name} shows a code now too. Check together that both codes \
                             are the same, for example over the phone."
                        ),
                    );
                    buttons.push((
                        "Codes match".into(),
                        true,
                        Action::AnswerPairing(pairing.clone(), true),
                    ));
                    buttons.push((
                        "They're different".into(),
                        false,
                        Action::AnswerPairing(pairing.clone(), false),
                    ));
                }
                PairingState::Failed(e) => {
                    text(ui, e.clone());
                    buttons.push((
                        "Close".into(),
                        false,
                        Action::DismissPairing(pairing.clone()),
                    ));
                }
                _ => {}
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
                            super::widgets::hover_ring(ui, &r, pal);
                        }
                        if r.clicked() {
                            actions.push(action);
                        }
                    }
                },
            );
        });
    if response.should_close() {
        actions.push(Action::DismissPairing(pairing.clone()));
    }
}

/// Shown in a conversation when the device showed a different key than
/// before: nothing can be sent until the code is checked.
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
                        .add(chip_button(icon::SHIELD_CHECK, "Check code", pal.accent))
                        .clicked()
                    {
                        actions.push(Action::Pair(c.uuid.clone()));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "LANShare couldn't confirm this is {}. If it was reset, \
                                     check the code together before sending anything.",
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
