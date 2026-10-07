//! The shared folders of a conversation: a chip for each, and banners for
//! requests and warnings.

use egui::{self, Align, Color32, Frame, Layout, Margin, RichText, Stroke, vec2};
use egui_phosphor::regular as icon;
use lanshare::cowork::{Attention, Engine};

use super::{CoworkAction, Tone, act, file_name, headline};
use crate::ui::Action;
use crate::ui::style::Palette;
use crate::ui::widgets::chip_button;

/// One chip per shared folder, below the header. Clicking opens its panel.
/// Nothing is drawn when nothing is shared.
pub fn chips(
    ui: &mut egui::Ui,
    engine: &Engine,
    peer: &str,
    open: Option<&str>,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let folders = engine.folders_with(peer);
    if folders.is_empty() {
        return;
    }
    let peer_name = engine.peer_name(peer);
    Frame::new()
        .fill(pal.header)
        .inner_margin(Margin {
            left: 16,
            right: 16,
            top: 0,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                for f in &folders {
                    let (text, tone) = headline(f, &peer_name);
                    let color = match tone {
                        Tone::Quiet => pal.sub,
                        Tone::Busy => pal.accent,
                        Tone::Notice => pal.accent,
                        Tone::Problem => pal.danger,
                    };
                    let glyph = match tone {
                        Tone::Problem => icon::WARNING,
                        Tone::Busy => icon::ARROWS_CLOCKWISE,
                        Tone::Notice => icon::PENCIL_SIMPLE,
                        Tone::Quiet => icon::FOLDER_SIMPLE_USER,
                    };
                    let mut button = chip_button(glyph, &text, color);
                    if open == Some(f.id.as_str()) {
                        button = button.fill(color.gamma_multiply(0.12));
                    }
                    if ui.add(button).clicked() {
                        actions.push(act(CoworkAction::OpenPanel(f.id.clone())));
                    }
                }
            });
        });
}

/// Requests waiting for an answer, requests made here, and warnings that
/// both people should see.
pub fn banners(
    ui: &mut egui::Ui,
    engine: &Engine,
    peer: &str,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let name = engine.peer_name(peer);
    for request in engine.requests(peer) {
        banner(ui, pal.accent, icon::FOLDER_SIMPLE_USER, pal, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(chip_button(icon::CHECK, "Accept", pal.accent))
                    .clicked()
                {
                    actions.push(act(CoworkAction::Accept(request.id.clone())));
                }
                if ui.add(chip_button(icon::X, "Decline", pal.sub)).clicked() {
                    actions.push(act(CoworkAction::Decline(request.id.clone())));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    text(
                        ui,
                        format!("{name} wants to work on {} together", request.name),
                        pal,
                    );
                });
            });
        });
    }
    for offer in engine.offers(peer) {
        banner(ui, pal.sub, icon::HOURGLASS_MEDIUM, pal, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(chip_button(icon::X, "Cancel", pal.sub)).clicked() {
                    actions.push(act(CoworkAction::CancelOffer(offer.id.clone())));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    text(
                        ui,
                        format!("Waiting for {name} to accept {}", offer.name),
                        pal,
                    );
                });
            });
        });
    }
    for folder in engine.folders_with(peer) {
        let view = folder.view();
        for file in &view.both_editing {
            banner(ui, pal.danger, icon::WARNING, pal, |ui| {
                text(
                    ui,
                    format!(
                        "{name} is also editing {}. Save your changes as a copy, or close it.",
                        file_name(file)
                    ),
                    pal,
                );
            });
        }
        for attention in &view.attention {
            if let Attention::Deletions(n) = attention {
                banner(ui, pal.danger, icon::WARNING, pal, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(chip_button(icon::TRASH, "Delete them", pal.danger))
                            .clicked()
                        {
                            actions.push(act(CoworkAction::ApproveDeletes(folder.id.clone())));
                        }
                        if ui
                            .add(chip_button(
                                icon::ARROW_COUNTER_CLOCKWISE,
                                "Keep them",
                                pal.accent,
                            ))
                            .clicked()
                        {
                            actions.push(act(CoworkAction::KeepFiles(folder.id.clone())));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            text(
                                ui,
                                format!(
                                    "{name} deleted {n} files in {}. Delete them here too?",
                                    folder.name
                                ),
                                pal,
                            );
                        });
                    });
                });
            }
        }
    }
}

fn text(ui: &mut egui::Ui, text: String, pal: &Palette) {
    ui.add(egui::Label::new(RichText::new(text).size(13.0).color(pal.text)).wrap());
}

/// A coloured strip with an icon, then whatever `content` draws.
fn banner(
    ui: &mut egui::Ui,
    color: Color32,
    glyph: &str,
    _pal: &Palette,
    content: impl FnOnce(&mut egui::Ui),
) {
    Frame::new()
        .fill(color.gamma_multiply(0.12))
        .stroke(Stroke::NONE)
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(glyph).size(20.0).color(color));
                ui.add_space(4.0);
                content(ui);
            });
        });
}
