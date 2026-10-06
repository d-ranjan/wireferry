//! The window and taskbar icon, drawn at startup (no image files to ship).

use egui::{self, Color32};

use super::style::{ACCENT, mix};

/// The app icon: a white lightning bolt on an accent-coloured rounded square.
pub fn window_icon() -> egui::IconData {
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
