//! Writes the app icon (drawn by `src/icon.rs`) as a macOS `.iconset`
//! folder, which `iconutil` turns into the `.icns` the Mac app shows. Used by
//! `packaging/macos/build-dmg.sh`:
//!
//! ```sh
//! cargo run --example mac_iconset -- wireferry.iconset
//! ```
//!
//! The PNGs are stored uncompressed (no compression library needed); the
//! script has `sips` compress them before `iconutil` packs them.

use std::path::PathBuf;

/// The sizes `iconutil` expects, and the pixels in each.
const FILES: [(&str, usize); 10] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
];

fn main() {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .expect("usage: mac_iconset <folder>.iconset"),
    );
    std::fs::create_dir_all(&dir).expect("couldn't make the folder");
    for (name, size) in FILES {
        let png = png(size as u32, &padded(size));
        std::fs::write(dir.join(name), png).expect("couldn't write the icon");
    }
}

/// macOS icons leave a margin round the shape (824 of 1024 pixels), so it
/// is as big as other apps' icons in the Dock.
fn padded(size: usize) -> Vec<u8> {
    let inner = (size * 824).div_ceil(1024);
    let offset = (size - inner) / 2;
    let icon = wireferry::icon::rgba(inner);
    let mut out = vec![0u8; size * size * 4];
    for y in 0..inner {
        let from = y * inner * 4;
        let to = ((y + offset) * size + offset) * 4;
        out[to..to + inner * 4].copy_from_slice(&icon[from..from + inner * 4]);
    }
    out
}

/// An 8-bit RGBA PNG, its image data in stored (uncompressed) deflate blocks.
fn png(size: u32, rgba: &[u8]) -> Vec<u8> {
    let row = size as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * size as usize);
    for line in rgba.chunks(row) {
        raw.push(0); // no filter
        raw.extend_from_slice(line);
    }
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        let last = blocks.peek().is_none();
        let len = block.len() as u16;
        zlib.push(last as u8);
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut head = Vec::new();
    head.extend_from_slice(&size.to_be_bytes());
    head.extend_from_slice(&size.to_be_bytes());
    head.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &head);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}
