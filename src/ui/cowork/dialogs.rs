//! The dialogs of shared folders: where an accepted folder goes, and the
//! confirmation before sharing stops.

use egui::{
    self, Align, Align2, Color32, FontId, Frame, Id, Layout, Margin, RichText, Sense, Shadow, Vec2,
    vec2,
};
use egui_phosphor::regular as icon;

use super::{AcceptDialog, CoworkAction, act};
use crate::ui::Action;
use crate::ui::style::Palette;

fn frame(pal: &Palette) -> Frame {
    Frame::new()
        .fill(pal.card)
        .corner_radius(16)
        .inner_margin(Margin::same(24))
        .shadow(Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(90),
        })
}

fn title(ui: &mut egui::Ui, glyph: &str, color: Color32, text: String, pal: &Palette) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 20.0, color.gamma_multiply(0.14));
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(20.0),
            color,
        );
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(text).size(17.0).strong().color(pal.text)).wrap());
    });
}

fn button(label: &str, fill: Option<Color32>, pal: &Palette) -> egui::Button<'static> {
    let (fill, color) = match fill {
        Some(f) => (f, pal.on_accent),
        None => (Color32::TRANSPARENT, pal.text),
    };
    egui::Button::new(RichText::new(label.to_string()).color(color))
        .fill(fill)
        .corner_radius(17)
        .min_size(vec2(0.0, 34.0))
}

/// "Work on Reports together": where the folder goes on this PC.
pub fn accept_modal(
    ctx: &egui::Context,
    dialog: &AcceptDialog,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let response = egui::Modal::new(Id::new("cowork_accept"))
        .frame(frame(pal))
        .show(ctx, |ui| {
            ui.set_width(440.0);
            title(
                ui,
                icon::FOLDER_SIMPLE_USER,
                pal.accent,
                format!("Work on {} together", dialog.folder),
                pal,
            );
            ui.add_space(12.0);
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "{} shares this folder with you. Your PC keeps its own copy, saved in:",
                        dialog.from
                    ))
                    .size(13.0)
                    .color(pal.sub),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            Frame::new()
                .fill(pal.field)
                .corner_radius(8)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(dialog.path.display().to_string())
                                .size(13.0)
                                .color(pal.text),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "You can work on your copy even when the other PC is off. Pick a \
                         folder that already has the files to save a transfer.",
                    )
                    .size(12.5)
                    .color(pal.sub),
                )
                .wrap(),
            );
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if ui.add(button("Accept", Some(pal.accent), pal)).clicked() {
                        actions.push(act(CoworkAction::ConfirmAccept));
                    }
                    if ui.add(button("Cancel", None, pal)).clicked() {
                        actions.push(act(CoworkAction::CancelAccept));
                    }
                    if ui
                        .add(button("Choose another folder…", None, pal))
                        .clicked()
                    {
                        actions.push(act(CoworkAction::PickAcceptPath));
                    }
                },
            );
        });
    if response.should_close() {
        actions.push(act(CoworkAction::CancelAccept));
    }
}

/// "Stop sharing Reports?"
pub fn stop_modal(
    ctx: &egui::Context,
    id: &str,
    name: &str,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let response = egui::Modal::new(Id::new("cowork_stop"))
        .frame(frame(pal))
        .show(ctx, |ui| {
            ui.set_width(400.0);
            title(
                ui,
                icon::LINK_BREAK,
                pal.danger,
                format!("Stop sharing {name}?"),
                pal,
            );
            ui.add_space(12.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "The files stay where they are on both PCs, but changes no longer \
                         travel between them.",
                    )
                    .size(13.0)
                    .color(pal.sub),
                )
                .wrap(),
            );
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if ui
                        .add(button("Stop sharing", Some(pal.danger), pal))
                        .clicked()
                    {
                        actions.push(act(CoworkAction::Stop(id.to_string())));
                    }
                    if ui.add(button("Cancel", None, pal)).clicked() {
                        actions.push(act(CoworkAction::CancelStop));
                    }
                },
            );
        });
    if response.should_close() {
        actions.push(act(CoworkAction::CancelStop));
    }
}
