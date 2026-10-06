//! LANShare's icon, drawn in code so there are no image files to ship: a
//! white lightning bolt on an accent-coloured rounded square. Used for the
//! window, the taskbar and the tray, each at its own size.

/// The accent colour as 0xRRGGBB; the UI palette uses the same one.
pub const ACCENT: u32 = 0x00a884;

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
    let inside_square = |x: f32, y: f32| {
        let r = 0.22;
        let dx = (x - 0.5).abs() - (0.5 - r);
        let dy = (y - 0.5).abs() - (0.5 - r);
        dx.max(0.0).hypot(dy.max(0.0)) <= r
    };
    let accent = [(ACCENT >> 16) as u8, (ACCENT >> 8) as u8, ACCENT as u8];
    let mut rgba = Vec::with_capacity(size * size * 4);
    for py in 0..size {
        for px in 0..size {
            let (mut cover, mut bolt) = (0.0f32, 0.0f32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    if inside_square(x, y) {
                        cover += 1.0;
                        if inside_bolt(x, y) {
                            bolt += 1.0;
                        }
                    }
                }
            }
            let n = (SAMPLES * SAMPLES) as f32;
            // Blend the accent towards white by the share of the bolt.
            let t = if cover > 0.0 { bolt / cover } else { 0.0 };
            let blend = |c: u8| (c as f32 + (255.0 - c as f32) * t).round() as u8;
            rgba.extend_from_slice(&[
                blend(accent[0]),
                blend(accent[1]),
                blend(accent[2]),
                (cover / n * 255.0).round() as u8,
            ]);
        }
    }
    rgba
}
