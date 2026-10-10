//! A text message bubble.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{self, Color32, FontId, Margin, RichText, pos2};
use egui_phosphor::regular as icon;
use lanshare::model::{Delivery, Direction, Message};

use super::bubble::{
    bubble_frame, deleted_bubble, menu_before, meta_width, paint_meta, remember_rect,
};
use crate::ui::Action;
use crate::ui::contacts::Contact;
use crate::ui::style::{Palette, READ_TICKS, semibold_text};

/// A text message bubble, sized to its text. Like WhatsApp, the time sits at
/// the end of the last line when it fits there (an invisible spacer of the
/// time's width is appended to the text, so it wraps exactly when needed).
pub fn message_bubble(
    ui: &mut egui::Ui,
    m: &Arc<Message>,
    c: &Contact,
    tail: bool,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let out = m.direction == Direction::Outgoing;
    if m.is_deleted() {
        deleted_bubble(ui, out, tail, &m.created, pal);
        return;
    }
    let delivery = m.delivery();
    let failed = out && matches!(delivery, Delivery::Failed(_));
    let ticks = out.then_some(match &delivery {
        Delivery::Sending | Delivery::Waiting => (icon::CLOCK, pal.sub),
        Delivery::Delivered => (icon::CHECKS, READ_TICKS),
        Delivery::Failed(_) => (icon::WARNING_CIRCLE, pal.danger),
    });
    let max_w = (ui.available_width() * 0.65).clamp(200.0, 560.0);
    let font = FontId::proportional(14.5);
    let mut job = LayoutJob::default();
    job.append(&m.text(), 0.0, TextFormat::simple(font.clone(), pal.text));
    if m.is_edited() {
        job.append(
            "  edited",
            0.0,
            TextFormat::simple(FontId::proportional(11.0), pal.sub),
        );
    }
    // An undelivered message shows its time on the "Not delivered" row instead.
    if !failed {
        job.append(
            "\u{00A0}",
            meta_width(ui, &m.created, ticks.is_some()) + 6.0,
            TextFormat::simple(font, Color32::TRANSPARENT),
        );
    }
    job.wrap.max_width = max_w;
    let text_w = ui.painter().layout_job(job.clone()).size().x.ceil() + 1.0;
    let can_retry = c.cannot_send().is_none();
    let failed_row_w =
        150.0 + if can_retry { 44.0 } else { 0.0 } + meta_width(ui, &m.created, true);
    let width = if failed {
        text_w.max(failed_row_w)
    } else {
        text_w
    };

    // Right click: Delete for me on any message not on its way right now;
    // one this PC sent that arrived can also be edited, or deleted on both PCs.
    let has_menu = !(out && delivery == Delivery::Sending);
    let on_both = out && delivery == Delivery::Delivered;
    if has_menu {
        let mut picked = None;
        menu_before(ui, &m.id, |ui| picked = change_menu(ui, m, on_both));
        actions.extend(picked);
    }
    bubble_frame(
        ui,
        out,
        tail,
        Margin {
            left: 9,
            right: 8,
            top: 6,
            bottom: 7,
        },
        pal,
        |ui| {
            ui.set_width(width);
            let shown = ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let text = ui.add(egui::Label::new(job).wrap().selectable(true));
                if has_menu {
                    // The text answers clicks itself (to select it), so the
                    // menu has to be on it too.
                    let mut picked = None;
                    text.context_menu(|ui| picked = change_menu(ui, m, on_both));
                    actions.extend(picked);
                }
                if !failed {
                    paint_meta(
                        ui,
                        pos2(text.rect.right(), text.rect.bottom() + 1.0),
                        &m.created,
                        ticks,
                        pal,
                    );
                }
                if let (true, Delivery::Failed(reason)) = (failed, &delivery) {
                    let row = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(
                            RichText::new(icon::WARNING_CIRCLE)
                                .size(13.5)
                                .color(pal.danger),
                        );
                        ui.label(RichText::new("Not delivered").size(12.5).color(pal.danger))
                            .on_hover_text(reason);
                        if can_retry {
                            ui.add_space(4.0);
                            let retry = ui
                                .add(
                                    egui::Button::new(semibold_text("Retry", 12.5, pal.out_accent))
                                        .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if retry.clicked() {
                                actions.push(Action::RetryMessage(m.clone()));
                            }
                        }
                    });
                    let r = row.response.rect;
                    paint_meta(
                        ui,
                        pos2(r.left() + width, r.bottom() - 2.0),
                        &m.created,
                        ticks,
                        pal,
                    );
                }
            });
            if has_menu {
                remember_rect(ui, &m.id, shown.response.rect);
            }
        },
    );
}

/// A message's right-click menu; what was picked. `on_both`: it was sent
/// from here and arrived, so it can be edited and deleted for everyone.
fn change_menu(ui: &mut egui::Ui, m: &Arc<Message>, on_both: bool) -> Option<Action> {
    let mut picked = None;
    if on_both
        && ui
            .button(format!("{}  Edit", icon::PENCIL_SIMPLE))
            .clicked()
    {
        picked = Some(Action::EditMessage(m.clone()));
        ui.close();
    }
    if ui
        .button(format!("{}  Delete for me", icon::TRASH))
        .clicked()
    {
        picked = Some(Action::DeleteMessage(m.clone(), false));
        ui.close();
    }
    if on_both
        && ui
            .button(format!("{}  Delete for everyone", icon::TRASH))
            .clicked()
    {
        picked = Some(Action::DeleteMessage(m.clone(), true));
        ui.close();
    }
    picked
}
