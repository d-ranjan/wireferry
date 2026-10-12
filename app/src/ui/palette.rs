//! Light and dark colours, whether Windows uses dark mode, and avatar colours
//! and initials.

use lanshare::config::Accent;
use slint::Color;

pub const fn hex(v: u32) -> Color {
    Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// What `Pal` in theme.slint holds.
#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub side: Color,
    pub header: Color,
    pub chat: Color,
    pub out_bubble: Color,
    pub in_bubble: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub out_accent: Color,
    pub text: Color,
    pub sub: Color,
    pub hover: Color,
    pub selected: Color,
    pub danger: Color,
    pub line: Color,
    pub tile: Color,
    pub button_hover: Color,
    pub card: Color,
    pub field: Color,
    pub chip: Color,
    pub toggle_off: Color,
}

const WHITE: Color = hex(0xffffff);

/// The colours for light or dark mode, with `accent` for buttons, progress,
/// highlights and the bubbles this PC sent (which are tinted with it).
pub fn palette(dark: bool, accent: Accent) -> Palette {
    let accent = hex(accent.rgb());
    if dark {
        let chat = hex(0x0b141a);
        Palette {
            dark,
            side: hex(0x111b21),
            header: hex(0x202c33),
            chat,
            out_bubble: mix(chat, accent, 0.5),
            in_bubble: hex(0x202c33),
            accent,
            on_accent: WHITE,
            // Light enough to stand out on the tinted bubble.
            out_accent: mix(accent, WHITE, 0.45),
            text: hex(0xe9edef),
            sub: hex(0x8696a0),
            hover: hex(0x202c33),
            selected: hex(0x2a3942),
            danger: hex(0xf15c6d),
            line: hex(0x222d34),
            tile: Color::from_argb_u8(14, 255, 255, 255),
            button_hover: hex(0x2f3c44),
            card: hex(0x1b252c),
            field: hex(0x2a3942),
            chip: hex(0x182229),
            toggle_off: hex(0x3b4a54),
        }
    } else {
        Palette {
            dark,
            side: WHITE,
            header: hex(0xf0f2f5),
            chat: hex(0xefeae2),
            out_bubble: light_tint(accent),
            in_bubble: WHITE,
            accent,
            on_accent: WHITE,
            out_accent: accent,
            text: hex(0x111b21),
            sub: hex(0x667781),
            hover: hex(0xf5f6f6),
            selected: hex(0xf0f2f5),
            danger: hex(0xea0038),
            line: hex(0xe9edef),
            tile: Color::from_argb_u8(10, 0, 0, 0),
            button_hover: hex(0xdfe3e7),
            card: WHITE,
            field: WHITE,
            chip: WHITE,
            toggle_off: hex(0xc5ccd3),
        }
    }
}

/// Whether Windows is set to dark apps. Windows versions without the setting
/// are light.
pub fn system_is_dark() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .is_ok_and(|light| light == 0)
}

/// A clear, light colour of the accent's hue for sent bubbles: mixing with
/// white would turn it greyish. Every accent gets the same lightness, so dark
/// text reads the same on all; saturation follows the accent, up to a limit.
fn light_tint(accent: Color) -> Color {
    let (h, s, _) = hsl(accent);
    from_hsl(h, s.min(0.75), 0.87)
}

/// Hue (0..6, in sixths of the circle), saturation and lightness (0..1).
fn hsl(c: Color) -> (f32, f32, f32) {
    let [r, g, b] = [c.red(), c.green(), c.blue()].map(|v| v as f32 / 255.0);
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

fn from_hsl(h: f32, s: f32, l: f32) -> Color {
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
    Color::from_rgb_u8(v(r), v(g), v(b))
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color::from_rgb_u8(
        l(a.red(), b.red()),
        l(a.green(), b.green()),
        l(a.blue(), b.blue()),
    )
}

const AVATAR_COLORS: [Color; 8] = [
    hex(0x00a884),
    hex(0x53bdeb),
    hex(0xa5b337),
    hex(0xff7f66),
    hex(0x7f66ff),
    hex(0xffbc38),
    hex(0xe26ab6),
    hex(0x2a9d8f),
];

/// The avatar colour of a device, always the same for its id.
pub fn avatar_color(seed: &str) -> Color {
    let hash = seed.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    });
    AVATAR_COLORS[(hash % AVATAR_COLORS.len() as u64) as usize]
}

/// One or two letters for an avatar.
pub fn initials(name: &str) -> String {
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
        assert_eq!(light_tint(hex(0x0097a7)), hex(0xc5f2f7));
    }

    #[test]
    fn initials_take_the_first_two_words() {
        assert_eq!(initials("reception-pc"), "RP");
        assert_eq!(initials("laptop"), "L");
        assert_eq!(initials("  "), "?");
    }
}
