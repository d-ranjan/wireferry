//! The bubble shape shared by messages and transfers, and its time and ticks.

use chrono::{DateTime, Local};
use egui::{
    self, Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, Shadow, Stroke, pos2,
};

use crate::ui::style::Palette;

/// A chat bubble on its side of the conversation, with WhatsApp's 7.5 px
/// corners and soft shadow; the first bubble of a run gets a tail.
pub fn bubble_frame<R>(
    ui: &mut egui::Ui,
    out: bool,
    tail: bool,
    margin: Margin,
    pal: &Palette,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let fill = if out { pal.out_bubble } else { pal.in_bubble };
    let side = (ui.available_width() * 0.05).clamp(18.0, 60.0);
    let layout = if out {
        Layout::right_to_left(Align::Min)
    } else {
        Layout::left_to_right(Align::Min)
    };
    ui.with_layout(layout, |ui| {
        ui.add_space(side);
        let r = 8;
        let corner = match (tail, out) {
            (true, true) => CornerRadius {
                nw: r,
                ne: 0,
                sw: r,
                se: r,
            },
            (true, false) => CornerRadius {
                nw: 0,
                ne: r,
                sw: r,
                se: r,
            },
            _ => CornerRadius::same(r),
        };
        let shown = Frame::new()
            .fill(fill)
            .corner_radius(corner)
            .inner_margin(margin)
            .shadow(Shadow {
                offset: [0, 1],
                blur: 1,
                spread: 0,
                color: Color32::from_black_alpha(36),
            })
            .show(ui, add);
        if tail {
            let rect = shown.response.rect;
            let (x, dir) = if out {
                (rect.right(), 1.0)
            } else {
                (rect.left(), -1.0)
            };
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    pos2(x, rect.top()),
                    pos2(x + 8.0 * dir, rect.top()),
                    pos2(x, rect.top() + 12.0),
                ],
                fill,
                Stroke::NONE,
            ));
        }
        shown.inner
    })
    .inner
}

/// Make the bubble `key` answer a right click with `menu`; the response also
/// tells about a left click. Call it before
/// the bubble is drawn (the buttons inside must stay on top of it) and call
/// [`remember_rect`] from inside the bubble, so the next frame knows where it is.
pub fn menu_before(
    ui: &mut egui::Ui,
    key: &str,
    menu: impl FnOnce(&mut egui::Ui),
) -> Option<egui::Response> {
    let response = click_before(ui, key)?;
    response.context_menu(menu);
    Some(response)
}

/// Like [`menu_before`], for a bubble that only answers a left click.
pub fn click_before(ui: &mut egui::Ui, key: &str) -> Option<egui::Response> {
    let id = egui::Id::new(("bubble_menu", key));
    let rect = ui.data(|d| d.get_temp::<egui::Rect>(id))?;
    Some(ui.interact(rect, id, egui::Sense::click()))
}

pub fn remember_rect(ui: &mut egui::Ui, key: &str, content: egui::Rect) {
    let id = egui::Id::new(("bubble_menu", key));
    ui.data_mut(|d| d.insert_temp(id, content.expand(9.0)));
}

/// What is left of a deleted message or file.
pub fn deleted_bubble(
    ui: &mut egui::Ui,
    out: bool,
    tail: bool,
    time: &DateTime<Local>,
    pal: &Palette,
) {
    let text = format!(
        "{}  This message was deleted",
        egui_phosphor::regular::PROHIBIT
    );
    let font = FontId::proportional(14.0);
    let w = ui
        .painter()
        .layout_no_wrap(text.clone(), font.clone(), pal.sub)
        .size()
        .x;
    bubble_frame(
        ui,
        out,
        tail,
        egui::Margin {
            left: 9,
            right: 8,
            top: 6,
            bottom: 7,
        },
        pal,
        |ui| {
            let total = w + meta_width(ui, time, false) + 12.0;
            let mut format = egui::text::TextFormat::simple(font, pal.sub);
            format.italics = true;
            let galley = ui
                .painter()
                .layout_job(egui::text::LayoutJob::single_section(text, format));
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(total, galley.size().y), egui::Sense::hover());
            ui.painter().galley(rect.left_top(), galley, pal.sub);
            paint_meta(ui, pos2(rect.right(), rect.bottom() + 1.0), time, None, pal);
        },
    );
}

/// Time and ticks drawn at a bubble's bottom-right corner.
pub fn paint_meta(
    ui: &egui::Ui,
    at: egui::Pos2,
    time: &DateTime<Local>,
    ticks: Option<(&str, Color32)>,
    pal: &Palette,
) {
    let painter = ui.painter();
    let mut x = at.x;
    if let Some((glyph, color)) = ticks {
        let g = painter.layout_no_wrap(glyph.to_string(), FontId::proportional(14.0), color);
        x -= g.size().x;
        painter.galley(pos2(x, at.y - g.size().y + 1.0), g, color);
        x -= 3.0;
    }
    let g = painter.layout_no_wrap(
        time.format("%H:%M").to_string(),
        FontId::proportional(11.0),
        pal.sub,
    );
    painter.galley(pos2(x - g.size().x, at.y - g.size().y), g, pal.sub);
}

/// Width taken by [`paint_meta`].
pub fn meta_width(ui: &egui::Ui, time: &DateTime<Local>, ticks: bool) -> f32 {
    let w = ui
        .painter()
        .layout_no_wrap(
            time.format("%H:%M").to_string(),
            FontId::proportional(11.0),
            Color32::WHITE,
        )
        .size()
        .x;
    w + if ticks { 20.0 } else { 0.0 }
}
