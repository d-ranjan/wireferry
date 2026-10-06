use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{DISCOVERY_PORT, TRANSFER_PORT};

/// Persistent user settings.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Stable identity of this device on the network.
    pub uuid: String,
    /// Name other devices see.
    pub name: String,
    /// Where received files are stored.
    pub download_dir: PathBuf,
    /// Maximum number of parallel TCP streams per transfer.
    pub streams: u32,
    /// Light / dark mode.
    pub appearance: Appearance,
    /// UDP port for finding devices; must be the same on every device.
    pub discovery_port: u16,
    /// TCP port this device receives files on (announced to others).
    pub transfer_port: u16,
    /// Seconds between presence announcements.
    pub announce_interval: u64,
    /// Seconds without an announcement before a device is shown as offline.
    pub offline_after: u64,
    /// Ask the user before receiving anything.
    pub ask_before_receiving: bool,
    /// Replace existing files with the same name (otherwise save as "name (1)").
    pub overwrite: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    /// Follow the operating system.
    #[default]
    System,
    Light,
    Dark,
}

impl Default for Config {
    fn default() -> Self {
        let mut name = hostname::get()
            .ok()
            .and_then(|h| h.into_string().ok())
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| "LANShare device".into());
        if let Some(profile) = profile() {
            name = format!("{name} ({profile})");
        }
        Self {
            uuid: uuid::Uuid::new_v4().to_string(),
            name,
            download_dir: default_download_dir(),
            streams: 4,
            appearance: Appearance::System,
            discovery_port: DISCOVERY_PORT,
            // A second instance on the same machine needs its own port.
            transfer_port: if profile().is_some() {
                TRANSFER_PORT + 1
            } else {
                TRANSFER_PORT
            },
            announce_interval: 2,
            offline_after: 8,
            ask_before_receiving: false,
            overwrite: false,
        }
    }
}

/// `--profile <name>` (or `LANSHARE_PROFILE`) selects a separate config and
/// identity, which makes it possible to run two instances on one machine.
pub fn profile() -> Option<String> {
    let mut args = std::env::args().skip_while(|a| a != "--profile").skip(1);
    args.next()
        .or_else(|| std::env::var("LANSHARE_PROFILE").ok())
        .filter(|p| !p.is_empty())
}

fn default_download_dir() -> PathBuf {
    let base = downloads_folder()
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    match profile() {
        Some(p) => base.join(format!("LANShare-{p}")),
        None => base.join("LANShare"),
    }
}

/// The user's Downloads folder, wherever they moved it.
///
/// Uses the Windows API directly: the `directories` crate pulls in bindings
/// that import `CoTaskMemFree` from `combase.dll`, which Windows 7 lacks.
fn downloads_folder() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;

    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

    let mut raw = std::ptr::null_mut();
    // SAFETY: on success `raw` is a NUL-terminated wide string we must free with CoTaskMemFree.
    unsafe {
        let ok = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, 0, &mut raw) == 0;
        let path = ok.then(|| {
            let len = (0..).take_while(|&i| *raw.add(i) != 0).count();
            PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(
                raw, len,
            )))
        });
        CoTaskMemFree(raw as *const _);
        path
    }
}

impl Config {
    /// `%APPDATA%\lanshare\config\config.json` (one file per profile).
    fn path() -> Option<PathBuf> {
        let dir = PathBuf::from(std::env::var_os("APPDATA")?)
            .join("lanshare")
            .join("config");
        let file = match profile() {
            Some(p) => format!("config-{p}.json"),
            None => "config.json".into(),
        };
        Some(dir.join(file))
    }

    /// Load the config, creating (and persisting) defaults on first run.
    pub fn load() -> Self {
        let config: Config = Self::path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        config.save();
        config
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, bytes);
        }
    }
}
