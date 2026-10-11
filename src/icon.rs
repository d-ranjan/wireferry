//! LANShare's icon, drawn in code so there are no image files to ship: a
//! white lightning bolt on an accent-coloured rounded square, with a small
//! white wired-network symbol in front of it, set off by an accent-coloured edge. Used for the
//! window, the taskbar and the tray, each at its own size.

/// The icon's colour as 0xRRGGBB, also the default accent of the UI.
pub const ACCENT: u32 = 0x0097a7;

/// The icon as `size`×`size` RGBA pixels, rows top to bottom.
pub fn rgba(size: usize) -> Vec<u8> {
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
    // The wired-network symbol, centred on the bolt: a box joined to two
    // boxes by lines. Rectangles are (left, top, right, bottom).
    const NETWORK_SCALE: f32 = 0.8;
    /// Where its centre is: on the widest part of the bolt, a little right of the middle.
    const NETWORK_AT: (f32, f32) = (0.52, 0.53);
    // Too small to make out below this size: only the bolt is drawn.
    let with_network = size >= 24;
    /// The edge around the symbol that keeps it apart from the bolt.
    const EDGE: f32 = 0.025;
    const NODES: [(f32, f32, f32, f32); 3] = [
        (0.41, 0.38, 0.59, 0.49),
        (0.24, 0.60, 0.42, 0.71),
        (0.58, 0.60, 0.76, 0.71),
    ];
    const LINES: [(f32, f32, f32, f32); 4] = [
        (0.4825, 0.49, 0.5175, 0.55),
        (0.3125, 0.5325, 0.6875, 0.5675),
        (0.3125, 0.55, 0.3475, 0.60),
        (0.6525, 0.55, 0.6875, 0.60),
    ];
    // Distance to a rectangle (negative inside), with rounded corners.
    let rect_distance = |x: f32, y: f32, (l, t, r, b): (f32, f32, f32, f32), round: f32| {
        let dx = (x - (l + r) / 2.0).abs() - ((r - l) / 2.0 - round);
        let dy = (y - (t + b) / 2.0).abs() - ((b - t) / 2.0 - round);
        dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - round
    };
    // Distance to the symbol, which is drawn at `NETWORK_SCALE` around its centre.
    let network_distance = |x: f32, y: f32| {
        let qx = 0.5 + (x - NETWORK_AT.0) / NETWORK_SCALE;
        let qy = 0.545 + (y - NETWORK_AT.1) / NETWORK_SCALE;
        let nodes = NODES.iter().map(|&r| rect_distance(qx, qy, r, 0.02));
        let lines = LINES.iter().map(|&r| rect_distance(qx, qy, r, 0.0));
        nodes.chain(lines).fold(f32::MAX, f32::min) * NETWORK_SCALE
    };
    let inside_square = |x: f32, y: f32| {
        let r = 0.22;
        let dx = (x - 0.5).abs() - (0.5 - r);
        let dy = (y - 0.5).abs() - (0.5 - r);
        dx.max(0.0).hypot(dy.max(0.0)) <= r
    };
    let accent = [
        (ACCENT >> 16) as f32,
        ((ACCENT >> 8) & 0xff) as f32,
        (ACCENT & 0xff) as f32,
    ];
    let mut rgba = Vec::with_capacity(size * size * 4);
    for py in 0..size {
        for px in 0..size {
            // Average the colour of the samples inside the square.
            let (mut cover, mut sum) = (0.0f32, [0.0f32; 3]);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    if inside_square(x, y) {
                        cover += 1.0;
                        let d = if with_network {
                            network_distance(x, y)
                        } else {
                            f32::MAX
                        };
                        let c = if d <= 0.0 {
                            [255.0; 3]
                        } else if d <= EDGE {
                            accent
                        } else if inside_bolt(x, y) {
                            [255.0; 3]
                        } else {
                            accent
                        };
                        for (s, c) in sum.iter_mut().zip(c) {
                            *s += c;
                        }
                    }
                }
            }
            let n = (SAMPLES * SAMPLES) as f32;
            let channel = |i: usize| {
                if cover > 0.0 {
                    (sum[i] / cover).round() as u8
                } else {
                    0
                }
            };
            rgba.extend_from_slice(&[
                channel(0),
                channel(1),
                channel(2),
                (cover / n * 255.0).round() as u8,
            ]);
        }
    }
    rgba
}

/// The power symbol of the tray menu's Quit, as `size`×`size` RGBA pixels in
/// `color` (0xRRGGBB) on transparent: a ring open at the top with a bar
/// through the opening.
pub fn power_rgba(size: usize, color: u32) -> Vec<u8> {
    const SAMPLES: usize = 4;
    const CENTER: (f32, f32) = (0.5, 0.54);
    const RADIUS: f32 = 0.32;
    /// Half the opening at the top, from straight up (radians).
    const OPENING: f32 = 0.70;
    const BAR: (f32, f32) = (0.12, 0.47);
    // At least about 1.5 pixels thick, so it stays visible at 16 pixels.
    let half = (0.055f32).max(0.75 / size as f32);
    let ends =
        [-OPENING, OPENING].map(|a| (CENTER.0 + RADIUS * a.sin(), CENTER.1 - RADIUS * a.cos()));
    // Distance to the ring (with round ends) or the bar.
    let distance = |x: f32, y: f32| {
        let (dx, dy) = (x - CENTER.0, y - CENTER.1);
        let ring = if dx.atan2(-dy).abs() >= OPENING {
            (dx.hypot(dy) - RADIUS).abs()
        } else {
            ends.iter()
                .map(|&(ex, ey)| (x - ex).hypot(y - ey))
                .fold(f32::MAX, f32::min)
        };
        let bar = (x - 0.5).hypot(y - y.clamp(BAR.0, BAR.1));
        ring.min(bar)
    };
    let rgb = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
    let mut rgba = Vec::with_capacity(size * size * 4);
    for py in 0..size {
        for px in 0..size {
            let mut cover = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    cover += (distance(x, y) <= half) as usize;
                }
            }
            let alpha = (cover * 255 / (SAMPLES * SAMPLES)) as u8;
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], alpha]);
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::power_rgba;

    #[test]
    fn the_power_symbol_is_a_ring_open_at_the_top_with_a_bar() {
        let size = 32;
        let img = power_rgba(size, 0x112233);
        let alpha = |x: usize, y: usize| img[(y * size + x) * 4 + 3];
        assert_eq!(
            &img[..3],
            &[0x11, 0x22, 0x33],
            "drawn in the colour asked for"
        );
        // The bar, the ring at the bottom and at the sides.
        assert!(alpha(16, 8) > 200, "bar");
        assert!(alpha(16, 27) > 100, "bottom of the ring");
        assert!(alpha(6, 17) > 100, "left of the ring");
        assert!(alpha(26, 17) > 100, "right of the ring");
        // Empty: the middle, the corners, and the opening beside the bar.
        assert_eq!(alpha(16, 20), 0, "middle");
        assert_eq!(alpha(0, 0), 0, "corner");
        assert_eq!(alpha(12, 7), 0, "opening");
        assert_eq!(alpha(20, 7), 0, "opening");
    }
}
