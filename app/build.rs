//! Embeds LANShare's icon and application manifest in the executable.
//!
//! The icon shows in Explorer, shortcuts and pinned taskbar buttons. The
//! manifest turns on the current look of Windows' own dialogs and buttons
//! (message boxes, file pickers), which otherwise look like Windows 95, and
//! declares the Windows versions LANShare is made for.
//!
//! The icon is drawn by the same code as the window icon (the engine's
//! `src/icon.rs`). It is written as a compiled resource file (`.res`), which
//! the MSVC linker takes directly, so no resource compiler is needed. A `.ico`
//! file is written next to it for the installer (see
//! `tools/build-installer.ps1`).

#[path = "../src/icon.rs"]
#[allow(dead_code)]
mod icon;

use std::path::PathBuf;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="LANShare" version="1.0.0.0"/>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
        processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <!-- Windows 7, 8, 8.1, 10 and 11 -->
      <supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}"/>
      <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#;

/// Sizes in the icon, as Windows picks them for different views and DPIs.
const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../src/icon.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let images: Vec<Vec<u8>> = SIZES.iter().map(|&s| dib(s)).collect();

    std::fs::write(out.join("lanshare.ico"), ico(&images)).unwrap();
    let res = out.join("lanshare.res");
    std::fs::write(&res, resources(&images)).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

/// One icon image as stored in .ico and .res files: a 32-bit DIB with
/// alpha, rows bottom to top, followed by the 1-bit transparency mask.
fn dib(size: u32) -> Vec<u8> {
    let rgba = icon::rgba(size as usize);
    let s = size as usize;
    let mask_row = (s.div_ceil(32)) * 4;
    let mut out = Vec::new();
    // BITMAPINFOHEADER; the height counts the colour bitmap and the mask.
    for v in [40u32, size, size * 2] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    let image_size = (s * s * 4 + mask_row * s) as u32;
    for v in [0u32, image_size, 0, 0, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..s).rev() {
        for x in 0..s {
            let p = &rgba[(y * s + x) * 4..][..4];
            out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    for y in (0..s).rev() {
        let mut row = vec![0u8; mask_row];
        for x in 0..s {
            if rgba[(y * s + x) * 4 + 3] == 0 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

/// The directory entry fields shared by .ico files and icon group resources.
fn entry_head(size: u32, bytes: usize) -> Vec<u8> {
    let side = if size >= 256 { 0 } else { size as u8 };
    let mut e = vec![side, side, 0, 0];
    e.extend_from_slice(&1u16.to_le_bytes()); // planes
    e.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    e.extend_from_slice(&(bytes as u32).to_le_bytes());
    e
}

fn ico(images: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [0u16, 1, images.len() as u16] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let mut offset = 6 + 16 * images.len();
    for (size, image) in SIZES.iter().zip(images) {
        out.extend(entry_head(*size, image.len()));
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += image.len();
    }
    for image in images {
        out.extend_from_slice(image);
    }
    out
}

/// A .res file with one RT_ICON per size, the RT_GROUP_ICON tying them
/// together (the executable's icon is its first icon group), and the manifest.
fn resources(images: &[Vec<u8>]) -> Vec<u8> {
    const RT_ICON: u16 = 3;
    const RT_GROUP_ICON: u16 = 14;
    let mut out = Vec::new();
    // A .res file starts with an empty entry.
    resource(&mut out, 0, 0, 0, &[]);
    for (i, image) in images.iter().enumerate() {
        resource(&mut out, RT_ICON, i as u16 + 1, 0x1010, image);
    }
    let mut group = Vec::new();
    for v in [0u16, 1, images.len() as u16] {
        group.extend_from_slice(&v.to_le_bytes());
    }
    for (i, (size, image)) in SIZES.iter().zip(images).enumerate() {
        group.extend(entry_head(*size, image.len()));
        group.extend_from_slice(&(i as u16 + 1).to_le_bytes());
    }
    resource(&mut out, RT_GROUP_ICON, 1, 0x1030, &group);
    // The manifest Windows reads when the program starts.
    const RT_MANIFEST: u16 = 24;
    resource(&mut out, RT_MANIFEST, 1, 0x1030, MANIFEST.as_bytes());
    out
}

fn resource(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes()); // header size
    for v in [0xffffu16, kind, 0xffff, id] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes()); // data version
    out.extend_from_slice(&flags.to_le_bytes());
    let language: u16 = if kind == 0 { 0 } else { 0x0409 };
    out.extend_from_slice(&language.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // version
    out.extend_from_slice(&0u32.to_le_bytes()); // characteristics
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}
