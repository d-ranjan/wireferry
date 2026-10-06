//! Light and dark palettes, and the app icon.

use egui::{self, Color32};
use lanshare::config::Appearance;

pub const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// The one accent colour used for buttons, progress and highlights.
pub const ACCENT: Color32 = hex(0x00a884);

#[derive(Clone, Copy)]
pub struct Palette {
    pub side: Color32,
    pub header: Color32,
    pub chat: Color32,
    pub out_bubble: Color32,
    pub in_bubble: Color32,
    pub accent: Color32,
    /// Text/icons drawn on top of `accent`.
    pub on_accent: Color32,
    /// Accent as used for progress on the outgoing bubble.
    pub out_accent: Color32,
    pub text: Color32,
    pub sub: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub danger: Color32,
    pub line: Color32,
    pub tile: Color32,
    /// Background of an icon button under the mouse (on header colour).
    pub button_hover: Color32,
    /// Raised surfaces: cards, the settings dialog.
    pub card: Color32,
    /// Background of the message box.
    pub field: Color32,
    /// Date and "unread" labels in the chat.
    pub chip: Color32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            side: hex(0x111b21),
            header: hex(0x202c33),
            chat: hex(0x0b141a),
            out_bubble: hex(0x005c4b),
            in_bubble: hex(0x202c33),
            accent: ACCENT,
            on_accent: Color32::WHITE,
            out_accent: hex(0x7ae3c3),
            text: hex(0xe9edef),
            sub: hex(0x8696a0),
            hover: hex(0x202c33),
            selected: hex(0x2a3942),
            danger: hex(0xf15c6d),
            line: hex(0x222d34),
            tile: Color32::from_white_alpha(14),
            button_hover: hex(0x2f3c44),
            card: hex(0x1b252c),
            field: hex(0x2a3942),
            chip: hex(0x182229),
        }
    } else {
        Palette {
            side: Color32::WHITE,
            header: hex(0xf0f2f5),
            chat: hex(0xefeae2),
            out_bubble: hex(0xd9fdd3),
            in_bubble: Color32::WHITE,
            accent: ACCENT,
            on_accent: Color32::WHITE,
            out_accent: ACCENT,
            text: hex(0x111b21),
            sub: hex(0x667781),
            hover: hex(0xf5f6f6),
            selected: hex(0xf0f2f5),
            danger: hex(0xea0038),
            line: hex(0xe9edef),
            tile: Color32::from_black_alpha(10),
            button_hover: hex(0xdfe3e7),
            card: Color32::WHITE,
            field: Color32::WHITE,
            chip: Color32::WHITE,
        }
    }
}

/// Push the light/dark choice and accent colours into egui.
pub fn apply(ctx: &egui::Context, appearance: Appearance) {
    ctx.set_theme(match appearance {
        Appearance::System => egui::ThemePreference::System,
        Appearance::Light => egui::ThemePreference::Light,
        Appearance::Dark => egui::ThemePreference::Dark,
    });
    ctx.all_styles_mut(|style| {
        style.visuals.selection.bg_fill = ACCENT;
        style.visuals.hyperlink_color = ACCENT;
    });
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// The app icon: a white lightning bolt on an accent-coloured rounded square.
pub fn icon() -> egui::IconData {
    const SIZE: usize = 64;
    const SAMPLES: usize = 4;
    const BOLT: [(f32, f32); 6] = [
        (0.60, 0.12),
        (0.27, 0.56),
        (0.48, 0.56),
        (0.40, 0.88),
        (0.74, 0.43),
        (0.53, 0.43),
    ];
    let inside_bolt = |x: f32, y: f32| {
        // Even-odd ray cast; the bolt is concave.
        let mut inside = false;
        for i in 0..BOLT.len() {
            let (x1, y1) = BOLT[i];
            let (x2, y2) = BOLT[(i + 1) % BOLT.len()];
            if (y1 > y) != (y2 > y) && x < x1 + (y - y1) / (y2 - y1) * (x2 - x1) {
                inside = !inside;
            }
        }
        inside
    };
    let inside_square = |x: f32, y: f32| {
        let r = 0.22;
        let dx = (x - 0.5).abs() - (0.5 - r);
        let dy = (y - 0.5).abs() - (0.5 - r);
        dx.max(0.0).hypot(dy.max(0.0)) <= r
    };
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let (mut cover, mut bolt) = (0.0f32, 0.0f32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / SIZE as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / SIZE as f32;
                    if inside_square(x, y) {
                        cover += 1.0;
                        if inside_bolt(x, y) {
                            bolt += 1.0;
                        }
                    }
                }
            }
            let n = (SAMPLES * SAMPLES) as f32;
            let c = if cover > 0.0 {
                mix(ACCENT, Color32::WHITE, bolt / cover)
            } else {
                ACCENT
            };
            rgba.extend_from_slice(&[c.r(), c.g(), c.b(), (cover / n * 255.0).round() as u8]);
        }
    }
    egui::IconData {
        rgba,
        width: SIZE as u32,
        height: SIZE as u32,
    }
}
