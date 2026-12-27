//! The window loads its system libraries by name when it opens, and ends the
//! program without some of them. The packages name them as dependencies; an
//! AppImage can't, so it brings copies in `usr/lib/wireferry`, next to the
//! program's `usr/bin` (packaging/linux/build-appimage.sh). They are used only
//! where the system has none.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// What an X11 window needs. The last of each set is what the window asks for,
/// the ones before it what that needs; a set comes from one place, since the
/// two xkbcommon libraries only work with each other's own version.
const X11: &[&[&str]] = &[
    &["libX11-xcb.so.1"],
    &["libXrender.so.1", "libXfixes.so.3", "libXcursor.so.1"],
    &["libXext.so.6", "libXi.so.6"],
    &[
        "libxcb-xkb.so.1",
        "libxkbcommon.so.0",
        "libxkbcommon-x11.so.0",
    ],
];
const WAYLAND: &[&[&str]] = &[&["libxkbcommon.so.0"]];

/// Before the window opens: loads the AppImage's copy of what is missing. The
/// window then gets that one, as a library that is already loaded is found by
/// its name. Does nothing in an installed WireFerry.
pub fn load_missing() {
    let Some(ours) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.join("lib/wireferry")))
        .filter(|dir| dir.is_dir())
    else {
        return;
    };
    // The window goes by the same variables.
    let wayland = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()));
    for set in if wayland { WAYLAND } else { X11 } {
        let Some(wanted) = set.last() else { continue };
        if load(Path::new(wanted)) {
            continue;
        }
        let loaded = set.iter().all(|name| load(&ours.join(name)));
        if loaded {
            log::info!("this system has no {wanted}: using the AppImage's own");
        } else {
            log::warn!("this system has no {wanted}, and the AppImage's own doesn't load");
        }
    }
}

/// A path without a folder is looked for among the system's libraries. What is
/// loaded stays loaded.
fn load(library: &Path) -> bool {
    let Ok(name) = CString::new(library.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `name` is NUL-terminated; these libraries do nothing when loaded.
    !unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) }.is_null()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_is_loaded_by_name_or_not_at_all() {
        assert!(load(Path::new("libc.so.6")));
        assert!(!load(Path::new("libwireferry-has-no-such.so.1")));
        assert!(!load(Path::new("/nowhere/libc.so.6")));
    }
}
