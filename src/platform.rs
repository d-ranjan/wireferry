//! What the Android app tells the engine before anything starts: where its
//! files go and the phone's name. On Windows these come from `%APPDATA%`, the
//! known folders and the host name instead.

use std::path::PathBuf;
use std::sync::OnceLock;

pub struct Paths {
    /// `Context.filesDir`: config, key, devices.json, history.db.
    pub data: PathBuf,
    pub logs: PathBuf,
    /// Shared storage's `Download` folder.
    pub downloads: PathBuf,
}

struct Platform {
    paths: Paths,
    device_name: String,
}

static PLATFORM: OnceLock<Platform> = OnceLock::new();

/// Once, before `Config::load`; later calls are ignored.
pub fn init(paths: Paths, device_name: String) {
    let _ = PLATFORM.set(Platform { paths, device_name });
}

/// `None` until `init`.
pub fn paths() -> Option<&'static Paths> {
    PLATFORM.get().map(|p| &p.paths)
}

pub fn device_name() -> Option<&'static str> {
    PLATFORM
        .get()
        .map(|p| p.device_name.trim())
        .filter(|n| !n.is_empty())
}
