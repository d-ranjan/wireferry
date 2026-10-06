//! The start screen shown while no device is selected.

use egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Margin, RichText, Sense, Shadow, Vec2,
    vec2,
};
use egui_phosphor::{fill, regular as icon};

use super::style::{Palette, fill_font};
use super::widgets::chip_button;
use super::{Action, App};

impl App {
    pub(super) fn welcome(&self, ui: &mut egui::Ui, pal: &Palette, actions: &mut Vec<Action>) {
        let config = self.shared.config();
        let steps = [
            (
                icon::CURSOR_CLICK,
                "Pick a device",
                "Nearby PCs running LANShare appear on the left.",
            ),
            (
                icon::UPLOAD_SIMPLE,
                "Drop your files",
                "Drag files or folders into the window, or use Send.",
            ),
            (
                icon::CHECK_CIRCLE,
                "That's it",
                "Files arrive in the other PC's LANShare folder.",
            ),
        ];
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() / 2.0 - 220.0).max(24.0));
            // Logo tile
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(84.0), Sense::hover());
            ui.painter().rect_filled(rect, 24.0, pal.accent);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                fill::LIGHTNING,
                fill_font(46.0),
                pal.on_accent,
            );
            ui.add_space(16.0);
            ui.label(
                RichText::new("LANShare")
                    .size(30.0)
                    .strong()
                    .color(pal.text),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Fast file sharing on your local network")
                    .size(15.0)
                    .color(pal.sub),
            );
            ui.add_space(28.0);

            let card_w = 196.0;
            let gap = 14.0;
            let row_w = card_w * 3.0 + gap * 2.0;
            if ui.available_width() >= row_w + 32.0 {
                ui.allocate_ui_with_layout(
                    vec2(row_w, 150.0),
                    Layout::left_to_right(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (i, (ic, title, text)) in steps.iter().enumerate() {
                            step_card(ui, i + 1, ic, title, text, card_w, pal);
                        }
                    },
                );
            } else {
                for (i, (ic, title, text)) in steps.iter().enumerate() {
                    step_card(ui, i + 1, ic, title, text, card_w + 60.0, pal);
                    ui.add_space(gap);
                }
            }

            ui.add_space(24.0);
            ui.horizontal(|ui| {
                let label = format!(
                    "{}  Received files are saved to {}",
                    icon::FOLDER_SIMPLE,
                    config.download_dir.display()
                );
                let galley_w = ui
                    .painter()
                    .layout_no_wrap(label.clone(), FontId::proportional(13.0), pal.sub)
                    .size()
                    .x
                    + 120.0;
                ui.add_space(((ui.available_width() - galley_w) / 2.0).max(0.0));
                ui.label(RichText::new(label).size(13.0).color(pal.sub));
                if ui
                    .add(chip_button(icon::ARROW_SQUARE_OUT, "Open", pal.accent))
                    .clicked()
                {
                    actions.push(Action::Open(config.download_dir.clone()));
                }
            });
        });
    }
}

/// One step on the welcome screen.
fn step_card(
    ui: &mut egui::Ui,
    n: usize,
    glyph: &str,
    title: &str,
    text: &str,
    width: f32,
    pal: &Palette,
) {
    Frame::new()
        .fill(pal.card)
        .corner_radius(14)
        .inner_margin(Margin::same(16))
        .shadow(Shadow {
            offset: [0, 1],
            blur: 3,
            spread: 0,
            color: Color32::from_black_alpha(22),
        })
        .show(ui, |ui| {
            ui.set_width(width - 32.0);
            ui.set_min_height(112.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                    ui.painter().circle_filled(
                        rect.center(),
                        18.0,
                        pal.accent.gamma_multiply(0.16),
                    );
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        glyph,
                        FontId::proportional(19.0),
                        pal.accent,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(n.to_string()).size(12.0).color(pal.sub));
                    });
                });
                ui.add_space(10.0);
                ui.label(RichText::new(title).size(14.5).strong().color(pal.text));
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.sub)).wrap());
            });
        });
}
