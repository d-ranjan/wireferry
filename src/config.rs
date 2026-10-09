use std::path::{Path, PathBuf};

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
    /// The colour of buttons, highlights and sent bubbles.
    pub accent: Accent,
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
    /// Ask before receiving from a device that isn't a contact, even when
    /// `ask_before_receiving` is off. (Named from before contacts; it is
    /// stored under this name.)
    pub ask_unverified: bool,
    /// Who sees this PC on the network.
    pub visible_to: Visibility,
    /// Play a chime for new messages and incoming transfers.
    pub sound: bool,
    /// Replace existing files with the same name (otherwise save as "name (1)").
    pub overwrite: bool,
    /// How long conversation history is kept (applied at startup).
    pub keep_history: KeepHistory,
    /// "Start when I sign in" is on by default: it is switched on once, the
    /// first time LANShare runs, and after that only the user changes it.
    pub autostart_default_applied: bool,
    /// The "still running in the tray" notice was shown (it is shown once).
    pub tray_notice_shown: bool,
}

/// Who sees this PC on the network (Settings > Privacy).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// It announces itself to everyone and takes requests from anyone.
    #[default]
    Everyone,
    /// It announces itself only to its contacts, and to everyone else it
    /// isn't there (except while "Let people find me" runs).
    Contacts,
}

/// The "Keep history" setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeepHistory {
    /// Nothing is stored; conversations last until LANShare closes.
    #[serde(rename = "no")]
    No,
    #[serde(rename = "1d")]
    Day,
    #[serde(rename = "7d")]
    Week,
    #[serde(rename = "30d")]
    Month,
    #[serde(rename = "90d")]
    Quarter,
    #[serde(rename = "1y")]
    Year,
    #[default]
    #[serde(rename = "forever")]
    Forever,
}

impl KeepHistory {
    pub const ALL: [KeepHistory; 7] = [
        Self::No,
        Self::Day,
        Self::Week,
        Self::Month,
        Self::Quarter,
        Self::Year,
        Self::Forever,
    ];

    /// Days to keep; `None` for "Forever" (and "No", which stores nothing).
    pub fn days(self) -> Option<i64> {
        match self {
            Self::Day => Some(1),
            Self::Week => Some(7),
            Self::Month => Some(30),
            Self::Quarter => Some(90),
            Self::Year => Some(365),
            Self::No | Self::Forever => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::No => "No",
            Self::Day => "1 day",
            Self::Week => "7 days",
            Self::Month => "30 days",
            Self::Quarter => "90 days",
            Self::Year => "1 year",
            Self::Forever => "Forever",
        }
    }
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

/// The accent colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    Cyan,
    Blue,
    Indigo,
    Purple,
    Pink,
    Orange,
    Green,
    Slate,
}

impl Accent {
    pub const ALL: [Accent; 8] = [
        Self::Cyan,
        Self::Blue,
        Self::Indigo,
        Self::Purple,
        Self::Pink,
        Self::Orange,
        Self::Green,
        Self::Slate,
    ];

    /// The colour as 0xRRGGBB, deep enough for white text on top.
    pub const fn rgb(self) -> u32 {
        match self {
            // Also the colour of LANShare's icon.
            Self::Cyan => crate::icon::ACCENT,
            Self::Blue => 0x1976d2,
            Self::Indigo => 0x3949ab,
            Self::Purple => 0x8e24aa,
            Self::Pink => 0xd81b60,
            Self::Orange => 0xe64a19,
            // LANShare's original colour.
            Self::Green => 0x00a884,
            Self::Slate => 0x546e7a,
        }
    }

    /// The name it is stored under, e.g. "cyan".
    fn key(self) -> String {
        self.label().to_lowercase()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cyan => "Cyan",
            Self::Blue => "Blue",
            Self::Indigo => "Indigo",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
            Self::Orange => "Orange",
            Self::Green => "Green",
            Self::Slate => "Slate",
        }
    }
}

/// A colour this version doesn't know becomes the default, so it never makes
/// the whole config unreadable.
impl<'de> Deserialize<'de> for Accent {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Ok(Self::ALL
            .into_iter()
            .find(|a| a.key() == name)
            .unwrap_or_default())
    }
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
            accent: Accent::default(),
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
            ask_unverified: false,
            visible_to: Visibility::Everyone,
            sound: true,
            overwrite: false,
            keep_history: KeepHistory::Forever,
            autostart_default_applied: false,
            tray_notice_shown: false,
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
    use windows_sys::Win32::UI::Shell::FOLDERID_Downloads;
    known_folder(&FOLDERID_Downloads)
}

/// The user's Documents folder, wherever they moved it.
pub fn documents_folder() -> Option<PathBuf> {
    use windows_sys::Win32::UI::Shell::FOLDERID_Documents;
    known_folder(&FOLDERID_Documents)
}

fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;

    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;

    let mut raw = std::ptr::null_mut();
    // SAFETY: on success `raw` is a NUL-terminated wide string we must free with CoTaskMemFree.
    unsafe {
        let ok = SHGetKnownFolderPath(id, 0, 0, &mut raw) == 0;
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

/// `%APPDATA%\lanshare\config\<stem>.<ext>`, or `<stem>-<profile>.<ext>` for a profile.
pub fn data_file(stem: &str, ext: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?)
        .join("lanshare")
        .join("config");
    let file = match profile() {
        Some(p) => format!("{stem}-{p}.{ext}"),
        None => format!("{stem}.{ext}"),
    };
    Some(dir.join(file))
}

impl Config {
    fn path() -> Option<PathBuf> {
        data_file("config", "json")
    }

    /// Load the config, creating (and persisting) defaults on first run.
    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        let config = match read_from(&path) {
            Some(config) => config,
            None => {
                // A file that can't be read is kept for a look, not overwritten:
                // it holds this PC's id, which the other PCs know it by.
                if path.exists() {
                    let aside = path.with_extension("json.broken");
                    log::warn!(
                        "couldn't read {}; it was moved to {} and defaults are used",
                        path.display(),
                        aside.display()
                    );
                    let _ = std::fs::rename(&path, aside);
                }
                Self::default()
            }
        };
        config.save();
        config
    }

    /// The stored settings (or the defaults) without creating a config file.
    pub fn read() -> Self {
        Self::path().and_then(|p| read_from(&p)).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Err(e) = save_to(&path, self) {
            log::warn!("couldn't save settings to {}: {e}", path.display());
        }
    }
}

/// The config at `path`, or else its backup (see [`save_to`]).
fn read_from(path: &Path) -> Option<Config> {
    let parse =
        |p: &Path| -> Option<Config> { serde_json::from_slice(&std::fs::read(p).ok()?).ok() };
    parse(path).or_else(|| parse(&path.with_extension("json.bak")))
}

/// Write the config so that a crash at any moment leaves a readable copy: the
/// new one goes to a temporary file, the old one becomes the backup, and the
/// temporary file takes its place.
fn save_to(path: &Path, config: &Config) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(config)?)?;
    if path.exists() {
        std::fs::rename(path, path.with_extension("json.bak"))?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_accent_falls_back_to_the_default() {
        let config: Config = serde_json::from_str(r#"{"name": "x", "accent": "teal"}"#).unwrap();
        assert_eq!((config.name.as_str(), config.accent), ("x", Accent::Cyan));
    }

    #[test]
    fn a_damaged_config_falls_back_to_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let first = Config::default();
        save_to(&path, &first).unwrap();
        let second = Config {
            name: "renamed".into(),
            ..first.clone()
        };
        save_to(&path, &second).unwrap();
        assert_eq!(read_from(&path).unwrap().name, "renamed");

        // Cut off mid-write: the previous settings, with the same id, come back.
        std::fs::write(&path, b"{\"uuid\": \"x").unwrap();
        let back = read_from(&path).unwrap();
        assert_eq!(back.uuid, first.uuid);
        // Missing (between the two renames): the backup too.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read_from(&path).unwrap().uuid, first.uuid);
    }
}
