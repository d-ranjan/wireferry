//! Things drawn over the window: the quit and clear confirmations, toasts and the drop target.

use std::time::Duration;

use egui::{
    self, Align, Align2, Color32, FontId, Frame, Id, Layout, Margin, RichText, Sense, Shadow,
    Stroke, StrokeKind, Vec2, pos2, vec2,
};
use egui_phosphor::regular as icon;

use super::contacts::Contact;
use super::style::Palette;
use super::{Action, App};

/// "Quit anyway?" while `running` transfers would be stopped.
pub fn quit_modal(ctx: &egui::Context, running: usize, pal: &Palette, actions: &mut Vec<Action>) {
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
    let response = egui::Modal::new(Id::new("quit"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 20.0, pal.danger.gamma_multiply(0.14));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    icon::POWER,
                    FontId::proportional(20.0),
                    pal.danger,
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Quit LANShare?")
                        .size(17.0)
                        .strong()
                        .color(pal.text),
                );
            });
            ui.add_space(12.0);
            let text = match running {
                1 => "A transfer is still running. It will be stopped.".to_string(),
                n => format!("{n} transfers are still running. They will be stopped."),
            };
            ui.add(egui::Label::new(RichText::new(text).size(13.0).color(pal.sub)).wrap());
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let quit = egui::Button::new(RichText::new("Quit").color(Color32::WHITE))
                        .fill(pal.danger)
                        .stroke(Stroke::NONE)
                        .corner_radius(17)
                        .min_size(vec2(0.0, 34.0));
                    if ui.add(quit).clicked() {
                        actions.push(Action::ConfirmQuit);
                    }
                    let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text))
                        .fill(Color32::TRANSPARENT)
                        .corner_radius(17)
                        .min_size(vec2(0.0, 34.0));
                    let r = ui.add(cancel);
                    super::widgets::hover_ring(ui, &r, pal);
                    if r.clicked() {
                        actions.push(Action::CancelQuit);
                    }
                },
            );
        });
    if response.should_close() {
        actions.push(Action::CancelQuit);
    }
}

/// "Clear conversation?" confirmation for the device `uuid` called `name`.
pub fn clear_modal(
    ctx: &egui::Context,
    uuid: &str,
    name: &str,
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
    let response = egui::Modal::new(Id::new("clear_conversation"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 20.0, pal.danger.gamma_multiply(0.14));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    icon::TRASH,
                    FontId::proportional(20.0),
                    pal.danger,
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("Clear conversation with {name}?"))
                        .size(17.0)
                        .strong()
                        .color(pal.text),
                );
            });
            ui.add_space(12.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Messages and the list of transfers are removed. \
                         Files you received stay in your download folder.",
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
                    let clear = egui::Button::new(
                        RichText::new(format!("{}  Clear", icon::TRASH)).color(Color32::WHITE),
                    )
                    .fill(pal.danger)
                    .stroke(Stroke::NONE)
                    .corner_radius(17)
                    .min_size(vec2(0.0, 34.0));
                    if ui.add(clear).clicked() {
                        actions.push(Action::ClearConversation(uuid.to_string()));
                    }
                    let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text))
                        .fill(Color32::TRANSPARENT)
                        .corner_radius(17)
                        .min_size(vec2(0.0, 34.0));
                    let r = ui.add(cancel);
                    super::widgets::hover_ring(ui, &r, pal);
                    if r.clicked() {
                        actions.push(Action::CancelClear);
                    }
                },
            );
        });
    if response.should_close() {
        actions.push(Action::CancelClear);
    }
}

/// What the "Delete?" confirmation is about.
pub enum DeleteTarget {
    Message(std::sync::Arc<lanshare::model::Message>),
    Transfer(std::sync::Arc<lanshare::model::Transfer>),
}

/// "Delete this message / file?" confirmation; `name` is the other device.
pub fn delete_modal(
    ctx: &egui::Context,
    target: &DeleteTarget,
    name: &str,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let (title, text) = match target {
        DeleteTarget::Message(_) => (
            "Delete this message?".to_string(),
            format!("It is removed on {name}'s PC too."),
        ),
        DeleteTarget::Transfer(_) => (
            "Delete this file?".to_string(),
            format!(
                "It is removed from this chat and from {name}'s PC for good. Your own file stays."
            ),
        ),
    };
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
    let response = egui::Modal::new(Id::new("delete_item"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 20.0, pal.danger.gamma_multiply(0.14));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    icon::TRASH,
                    FontId::proportional(20.0),
                    pal.danger,
                );
                ui.add_space(6.0);
                ui.label(RichText::new(title).size(17.0).strong().color(pal.text));
            });
            ui.add_space(12.0);
            ui.add(egui::Label::new(RichText::new(text).size(13.0).color(pal.sub)).wrap());
            ui.add_space(20.0);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let delete = egui::Button::new(
                        RichText::new(format!("{}  Delete", icon::TRASH)).color(Color32::WHITE),
                    )
                    .fill(pal.danger)
                    .stroke(Stroke::NONE)
                    .corner_radius(17)
                    .min_size(vec2(0.0, 34.0));
                    if ui.add(delete).clicked() {
                        actions.push(Action::ConfirmDelete);
                    }
                    let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text))
                        .fill(Color32::TRANSPARENT)
                        .corner_radius(17)
                        .min_size(vec2(0.0, 34.0));
                    let r = ui.add(cancel);
                    super::widgets::hover_ring(ui, &r, pal);
                    if r.clicked() {
                        actions.push(Action::CancelDelete);
                    }
                },
            );
        });
    if response.should_close() {
        actions.push(Action::CancelDelete);
    }
}

impl App {
    pub(super) fn paint_toast(&mut self, ctx: &egui::Context) {
        let Some((text, at)) = &self.toast else {
            return;
        };
        if at.elapsed() > Duration::from_secs(3) {
            self.toast = None;
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("toast")));
        let screen = ctx.content_rect();
        let galley = painter.layout_no_wrap(
            format!("{}   {text}", icon::INFO),
            FontId::proportional(14.0),
            Color32::WHITE,
        );
        let size = galley.size() + vec2(36.0, 20.0);
        let rect =
            egui::Rect::from_center_size(pos2(screen.center().x, screen.bottom() - 96.0), size);
        painter.rect_filled(rect, 20.0, Color32::from_black_alpha(225));
        painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
    }
}

pub fn drop_overlay(ctx: &egui::Context, pal: &Palette, target: Option<&Contact>) {
    if ctx.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        Id::new("drop_overlay"),
    ));
    let screen = ctx.content_rect();
    painter.rect_filled(screen, 0.0, Color32::from_black_alpha(170));
    painter.rect_stroke(
        screen.shrink(24.0),
        20.0,
        Stroke::new(2.0_f32, pal.accent),
        StrokeKind::Inside,
    );
    let (glyph, text) = match target {
        Some(c) => match c.cannot_send() {
            None => (icon::UPLOAD_SIMPLE, format!("Drop to send to {}", c.name)),
            Some(why) if c.online => (icon::WARNING_CIRCLE, why),
            Some(why) => (icon::WIFI_SLASH, why),
        },
        None => (
            icon::CURSOR_CLICK,
            "Pick a device on the left first".to_string(),
        ),
    };
    let center = screen.center() - vec2(0.0, 30.0);
    painter.circle_filled(center, 44.0, pal.accent);
    painter.text(
        center,
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(40.0),
        pal.on_accent,
    );
    painter.text(
        screen.center() + vec2(0.0, 42.0),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(22.0),
        Color32::WHITE,
    );
}
