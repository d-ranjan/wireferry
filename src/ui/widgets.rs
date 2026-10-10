//! Small reusable pieces: buttons, avatars, switches, empty states.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    self, Align2, Color32, FontId, Frame, Galley, Margin, RichText, Sense, Stroke, Vec2, pos2, vec2,
};

use super::style::{OFFLINE, ONLINE, Palette, hex, mix};

const AVATAR_COLORS: [Color32; 8] = [
    hex(0x00a884),
    hex(0x53bdeb),
    hex(0xa5b337),
    hex(0xff7f66),
    hex(0x7f66ff),
    hex(0xffbc38),
    hex(0xe26ab6),
    hex(0x2a9d8f),
];

pub fn avatar(
    ui: &mut egui::Ui,
    radius: f32,
    name: &str,
    seed: &str,
    online: Option<bool>,
    bg: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(radius * 2.0), Sense::hover());
    paint_avatar(ui.painter(), rect.center(), radius, name, seed, online, bg);
}

pub fn paint_avatar(
    p: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    name: &str,
    seed: &str,
    online: Option<bool>,
    bg: Color32,
) {
    let hash = seed.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    });
    p.circle_filled(
        center,
        radius,
        AVATAR_COLORS[(hash % AVATAR_COLORS.len() as u64) as usize],
    );
    p.text(
        center,
        Align2::CENTER_CENTER,
        initials(name),
        FontId::proportional(radius * 0.78),
        Color32::WHITE,
    );
    if let Some(online) = online {
        let dot = center + Vec2::splat(radius * 0.72);
        p.circle_filled(dot, radius * 0.24 + 2.0, bg);
        p.circle_filled(dot, radius * 0.24, if online { ONLINE } else { OFFLINE });
    }
}

fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|w| !w.is_empty())
        .collect();
    let letters: String = match words.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(1).collect(),
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

pub fn truncated(
    p: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
    job.wrap = TextWrapping::truncate_at_width(width.max(10.0));
    p.layout_job(job)
}

/// The app icon, as big as `size` points.
pub fn logo(ui: &mut egui::Ui, size: f32) {
    let ctx = ui.ctx().clone();
    // Drawn at the screen's own pixel size, so it is sharp at any scaling.
    let px = (size * ctx.pixels_per_point()).ceil() as usize;
    let id = egui::Id::new(("app_logo", px));
    let texture = match ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        Some(t) => t,
        None => {
            let image =
                egui::ColorImage::from_rgba_unmultiplied([px, px], &lanshare::icon::rgba(px));
            let t = ctx.load_texture("app_logo", image, egui::TextureOptions::LINEAR);
            ctx.data_mut(|d| d.insert_temp(id, t.clone()));
            t
        }
    };
    ui.add(egui::Image::new(&texture).fit_to_exact_size(Vec2::splat(size)));
}

/// Primary rounded button with an icon.
pub fn pill(glyph: &str, text: &str, pal: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(format!("{glyph}  {text}")).color(pal.on_accent))
        .fill(pal.accent)
        .stroke(Stroke::NONE)
        .corner_radius(17)
        .min_size(vec2(0.0, 34.0))
}

/// A thin ring around a plain (unfilled) button while the pointer is over it.
pub fn hover_ring(ui: &egui::Ui, response: &egui::Response, pal: &Palette) {
    if response.hovered() {
        ui.painter().rect_stroke(
            response.rect,
            17,
            Stroke::new(1.0_f32, pal.sub.gamma_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
    }
}

/// Small outlined button with an icon, used inside bubbles.
pub fn chip_button(glyph: &str, text: &str, color: Color32) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(format!("{glyph}  {text}"))
            .size(13.0)
            .color(color),
    )
    .fill(Color32::TRANSPARENT)
    .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.55)))
    .corner_radius(14)
    .min_size(vec2(0.0, 28.0))
}

/// Round icon-only button with a hover background.
pub fn icon_button(ui: &mut egui::Ui, glyph: &str, tooltip: &str, pal: &Palette) -> egui::Response {
    icon_button_sized(ui, glyph, tooltip, 36.0, pal)
}

/// [`icon_button`] `size` points across.
pub fn icon_button_sized(
    ui: &mut egui::Ui,
    glyph: &str,
    tooltip: &str,
    size: f32,
    pal: &Palette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if resp.hovered() {
        ui.painter()
            .circle_filled(rect.center(), size / 2.0, pal.button_hover);
    }
    let color = if resp.hovered() { pal.text } else { pal.sub };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(size * 5.0 / 9.0),
        color,
    );
    // Named after its tooltip for screen readers (and tests).
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tooltip));
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A centered icon, title and explanation for empty views.
pub fn empty_state(ui: &mut egui::Ui, glyph: &str, title: &str, text: &str, pal: &Palette) {
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 32.0, pal.accent.gamma_multiply(0.14));
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(30.0),
            pal.accent,
        );
        ui.add_space(12.0);
        ui.label(RichText::new(title).size(15.0).strong().color(pal.text));
        if !text.is_empty() {
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.sub)).wrap());
        }
    });
}

/// A navigation entry in the settings sidebar.
pub fn nav_item(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    selected: bool,
    pal: &Palette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let bg = if selected {
        pal.accent.gamma_multiply(0.16)
    } else if resp.hovered() {
        pal.button_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 10.0, bg);
    let color = if selected { pal.accent } else { pal.text };
    let y = rect.center().y;
    ui.painter().text(
        pos2(rect.left() + 14.0, y),
        Align2::LEFT_CENTER,
        glyph,
        FontId::proportional(18.0),
        color,
    );
    ui.painter().text(
        pos2(rect.left() + 44.0, y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.5),
        color,
    );
    // Painted text has no name for screen readers (or tests); give it one.
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn number<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    suffix: &str,
) {
    ui.add_sized(
        vec2(96.0, 32.0),
        egui::DragValue::new(value)
            .range(range)
            .suffix(suffix)
            .speed(0.2),
    );
}

/// iOS-style on/off switch.
pub fn toggle(ui: &mut egui::Ui, on: &mut bool, pal: &Palette) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let off_color = if ui.visuals().dark_mode {
        hex(0x3b4a54)
    } else {
        hex(0xc5ccd3)
    };
    let track = mix(off_color, pal.accent, t);
    ui.painter().rect_filled(rect, 12.0, track);
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), 9.0, Color32::WHITE);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The text of a [`banner`].
pub fn banner_text(ui: &mut egui::Ui, text: String, pal: &Palette) {
    ui.add(egui::Label::new(RichText::new(text).size(13.0).color(pal.text)).wrap());
}

/// A coloured strip with an icon, then whatever `content` draws.
pub fn banner(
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
