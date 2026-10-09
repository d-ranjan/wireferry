//! Look and feel: light and dark palettes, fonts and text styles.

use std::path::PathBuf;
use std::sync::Arc;

use egui::{self, Color32, CornerRadius, FontFamily, FontId, RichText, vec2};
use lanshare::config::{Accent, Appearance};

pub const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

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

/// The colours for light or dark mode, with `accent` for buttons, progress,
/// highlights and the bubbles this PC sent (which are tinted with it).
pub fn palette(dark: bool, accent: Accent) -> Palette {
    let accent = hex(accent.rgb());
    if dark {
        let chat = hex(0x0b141a);
        Palette {
            side: hex(0x111b21),
            header: hex(0x202c33),
            chat,
            out_bubble: mix(chat, accent, 0.5),
            in_bubble: hex(0x202c33),
            accent,
            on_accent: Color32::WHITE,
            // Light enough to stand out on the tinted bubble.
            out_accent: mix(accent, Color32::WHITE, 0.45),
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
            out_bubble: light_tint(accent),
            in_bubble: Color32::WHITE,
            accent,
            on_accent: Color32::WHITE,
            out_accent: accent,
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

/// Whether Windows is set to dark apps. The toolkit can't tell on this
/// renderer (it always answers dark), so the registry is asked. Windows
/// versions without the setting are light.
pub fn system_is_dark() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .is_ok_and(|light| light == 0)
}

/// Push the light/dark choice and accent colours into egui.
pub fn apply(ctx: &egui::Context, appearance: Appearance, accent: Accent) {
    let accent = hex(accent.rgb());
    ctx.set_theme(match appearance {
        Appearance::System => egui::ThemePreference::System,
        Appearance::Light => egui::ThemePreference::Light,
        Appearance::Dark => egui::ThemePreference::Dark,
    });
    ctx.all_styles_mut(|style| {
        style.visuals.selection.bg_fill = accent;
        style.visuals.hyperlink_color = accent;
    });
}

/// A clear, light colour of the accent's hue for sent bubbles: mixing with
/// white would turn it greyish. Every accent gets the same lightness, so dark
/// text reads the same on all; saturation follows the accent (a grey accent
/// stays greyish), up to a limit.
fn light_tint(accent: Color32) -> Color32 {
    let (h, s, _) = hsl(accent);
    from_hsl(h, s.min(0.75), 0.87)
}

/// Hue (0..6, in sixths of the circle), saturation and lightness (0..1).
fn hsl(c: Color32) -> (f32, f32, f32) {
    let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let v = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(v(r), v(g), v(b))
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

pub const ONLINE: Color32 = hex(0x25d366);

pub const OFFLINE: Color32 = hex(0xe5534b);

pub const READ_TICKS: Color32 = hex(0x53bdeb);

/// Font family of the filled Phosphor icons (file-type tiles, logo).
const FILL_FAMILY: &str = "phosphor-fill";

/// Font family for semibold text (Segoe UI Semibold when available).
const SEMIBOLD: &str = "semibold";

/// Global look: fonts (Segoe UI like WhatsApp on Windows, plus the Phosphor
/// icon font), text sizes and spacing.
/// New fonts only take effect from the next frame (see [`App::show`]).
pub fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Regular icons become part of the normal text font, so they can be used inline.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts.font_data.insert(
        FILL_FAMILY.into(),
        Arc::new(egui_phosphor::Variant::Fill.font_data()),
    );
    fonts.families.insert(
        FontFamily::Name(FILL_FAMILY.into()),
        vec![FILL_FAMILY.into(), "Ubuntu-Light".into()],
    );

    // Segoe UI ships with Windows (7 and later), so nothing is bundled; the
    // built-in font stays as the fallback for anything it lacks. The files
    // are mapped rather than read, which keeps ~2 MB out of LANShare's memory.
    let fonts_dir =
        PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
            .join("Fonts");
    let mut load = |name: &str, file: &str| -> bool {
        match lanshare::util::map_file(&fonts_dir.join(file)) {
            Some(bytes) => {
                fonts
                    .font_data
                    .insert(name.into(), Arc::new(egui::FontData::from_static(bytes)));
                true
            }
            None => false,
        }
    };
    let has_regular = load("Segoe UI", "segoeui.ttf");
    let has_semibold = load("Segoe UI Semibold", "seguisb.ttf");
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    if has_regular {
        proportional.insert(0, "Segoe UI".into());
    }
    let mut semibold_chain = proportional.clone();
    if has_semibold {
        semibold_chain.insert(0, "Segoe UI Semibold".into());
    }
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), semibold_chain);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        use egui::TextStyle;
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.5));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.5));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(12.0));
        style.text_styles.insert(TextStyle::Heading, semibold(21.0));
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        style.visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.active.corner_radius = CornerRadius::same(8);
        // Buttons keep their size when hovered or pressed.
        style.visuals.widgets.hovered.expansion = 0.0;
        style.visuals.widgets.active.expansion = 0.0;
        // A border that appears on hover would also shrink a button's padding.
        style.visuals.widgets.hovered.bg_stroke.width =
            style.visuals.widgets.inactive.bg_stroke.width;
        style.visuals.widgets.active.bg_stroke.width =
            style.visuals.widgets.inactive.bg_stroke.width;
    });
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn fill_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FILL_FAMILY.into()))
}

pub fn semibold_text(text: &str, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(semibold(size)).color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_survive_hsl_and_tints_keep_the_hue() {
        for v in [0x0097a7, 0x00a884, 0xe64a19, 0x546e7a, 0x8e24aa, 0x808080] {
            let c = hex(v);
            let (h, s, l) = hsl(c);
            assert_eq!(from_hsl(h, s, l), c, "{v:06x}");
        }
        // Cyan: a clear light cyan, not a greyish one.
        assert_eq!(light_tint(hex(0x0097a7)), hex(0xc5f2f7));
        let (_, s, l) = hsl(light_tint(hex(0x546e7a)));
        assert!(
            s < 0.3 && (l - 0.87).abs() < 0.01,
            "a grey accent stays greyish"
        );
    }
}
