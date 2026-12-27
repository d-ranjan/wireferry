use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{DISCOVERY_PORT, TRANSFER_PORT};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Never changes: the other PCs know this one by it.
    pub uuid: String,
    pub name: String,
    pub download_dir: PathBuf,
    /// Most parallel TCP streams per transfer.
    pub streams: u32,
    pub appearance: Appearance,
    pub accent: Accent,
    /// Must be the same on every device.
    pub discovery_port: u16,
    /// Announced to the others.
    pub transfer_port: u16,
    /// Seconds.
    pub announce_interval: u64,
    /// Seconds without an announcement.
    pub offline_after: u64,
    pub ask_before_receiving: bool,
    /// Ask before receiving from a non-contact, even when
    /// `ask_before_receiving` is off. Named from before contacts; stored so.
    pub ask_unverified: bool,
    pub visible_to: Visibility,
    pub sound: bool,
    /// Otherwise a file with the same name is saved as "name (1)".
    pub overwrite: bool,
    /// Applied at startup.
    pub keep_history: KeepHistory,
    /// "Start when I sign in" is switched on once, at the first run of an
    /// installed WireFerry; after that only the user changes it.
    pub autostart_default_applied: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    #[default]
    Everyone,
    /// To everyone else it isn't there, except while "Let people find me"
    /// runs.
    Contacts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeepHistory {
    /// Nothing is stored; conversations last until WireFerry closes.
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

    /// 0xRRGGBB, deep enough for white text on top.
    pub const fn rgb(self) -> u32 {
        match self {
            // Also the colour of WireFerry's icon.
            Self::Cyan => crate::icon::ACCENT,
            Self::Blue => 0x1976d2,
            Self::Indigo => 0x3949ab,
            Self::Purple => 0x8e24aa,
            Self::Pink => 0xd81b60,
            Self::Orange => 0xe64a19,
            // WireFerry's original colour.
            Self::Green => 0x00a884,
            Self::Slate => 0x546e7a,
        }
    }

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
        let mut name = device_name().unwrap_or_else(|| format!("{} device", crate::NAME));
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
        }
    }
}

/// `--profile <name>` or `WIREFERRY_PROFILE`: a separate config and identity,
/// to run two on one machine.
pub fn profile() -> Option<String> {
    let mut args = std::env::args().skip_while(|a| a != "--profile").skip(1);
    args.next()
        .or_else(|| std::env::var("WIREFERRY_PROFILE").ok())
        .filter(|p| !p.is_empty())
}

/// The person's name as their account has it (what Windows shows at sign-in,
/// the full name of a Linux account), else their user name: computer names
/// like DESKTOP-CICN9HI or localhost.localdomain say nothing to others.
#[cfg(windows)]
fn device_name() -> Option<String> {
    let user = std::env::var("USERNAME").ok();
    let full = user.as_deref().and_then(windows_full_name);
    pick_name(full, user)
}

/// The full name of a local account (Microsoft accounts get theirs). Domain
/// accounts aren't found on this PC and give `None`.
#[cfg(windows)]
fn windows_full_name(user: &str) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    use windows_sys::Win32::NetworkManagement::NetManagement::{
        NetApiBufferFree, NetUserGetInfo, USER_INFO_10,
    };

    let user: Vec<u16> = std::ffi::OsStr::new(user)
        .encode_wide()
        .chain([0])
        .collect();
    let mut buf: *mut u8 = std::ptr::null_mut();
    // SAFETY: level 10 fills a USER_INFO_10 in a buffer that NetApiBufferFree
    // releases; its strings are NUL-terminated and live as long as the buffer.
    unsafe {
        if NetUserGetInfo(std::ptr::null(), user.as_ptr(), 10, &mut buf) != 0 || buf.is_null() {
            return None;
        }
        let raw = (*(buf as *const USER_INFO_10)).usri10_full_name;
        let name = (!raw.is_null()).then(|| {
            let len = (0..).take_while(|&i| *raw.add(i) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(raw, len))
                .to_string_lossy()
                .into_owned()
        });
        NetApiBufferFree(buf as *const _);
        name
    }
}

/// The account's full name, else its login name (macOS keeps the full name
/// in the same place).
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn device_name() -> Option<String> {
    use std::ffi::CStr;

    // SAFETY: getpwuid_r writes the entry's strings into `buf`, which outlives
    // their use here; a null result means no entry.
    let (gecos, login) = unsafe {
        let mut pwd: libc::passwd = std::mem::zeroed();
        let mut buf = vec![0 as libc::c_char; 4096];
        let mut result = std::ptr::null_mut();
        let found = libc::getpwuid_r(
            libc::getuid(),
            &mut pwd,
            buf.as_mut_ptr(),
            buf.len(),
            &mut result,
        ) == 0
            && !result.is_null();
        let text = |p: *const libc::c_char| {
            (found && !p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
        };
        (text(pwd.pw_gecos), text(pwd.pw_name))
    };
    let login = login.or_else(|| std::env::var("USER").ok());
    // GECOS: "Full Name,room,phone,…"; "&" stands for the login name.
    let full = gecos.map(|g| {
        let first = g.split(',').next().unwrap_or_default();
        match &login {
            Some(l) if first.contains('&') => {
                let mut chars = l.chars();
                let capital = chars
                    .next()
                    .map(|c| c.to_uppercase().chain(chars).collect::<String>())
                    .unwrap_or_default();
                first.replace('&', &capital)
            }
            _ => first.to_string(),
        }
    });
    pick_name(full, login)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn pick_name(full: Option<String>, user: Option<String>) -> Option<String> {
    [full, user]
        .into_iter()
        .flatten()
        .map(|n| n.trim().to_string())
        .find(|n| !n.is_empty())
}

/// On Android the host name is just "localhost".
#[cfg(target_os = "android")]
fn device_name() -> Option<String> {
    crate::platform::device_name().map(String::from)
}

#[cfg(target_os = "android")]
fn default_download_dir() -> PathBuf {
    crate::platform::paths()
        .map(|p| p.downloads.join("WireFerry"))
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(windows)]
fn default_download_dir() -> PathBuf {
    let base = downloads_folder()
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    match profile() {
        Some(p) => base.join(format!("{}-{p}", crate::NAME)),
        None => base.join(crate::NAME),
    }
}

#[cfg(target_os = "linux")]
fn default_download_dir() -> PathBuf {
    let base = xdg_user_dir("DOWNLOAD", "Downloads")
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    match profile() {
        Some(p) => base.join(format!("WireFerry-{p}")),
        None => base.join("WireFerry"),
    }
}

/// `Downloads/WireFerry` in the home folder.
#[cfg(target_os = "macos")]
fn default_download_dir() -> PathBuf {
    let base = home_folder("Downloads").unwrap_or_else(|| PathBuf::from("."));
    match profile() {
        Some(p) => base.join(format!("WireFerry-{p}")),
        None => base.join("WireFerry"),
    }
}

/// macOS keeps it in the home folder, under its English name.
#[cfg(target_os = "macos")]
pub fn documents_folder() -> Option<PathBuf> {
    home_folder("Documents")
}

#[cfg(target_os = "macos")]
fn home_folder(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(name))
}

/// Wherever the user moved it.
#[cfg(target_os = "linux")]
pub fn documents_folder() -> Option<PathBuf> {
    xdg_user_dir("DOCUMENTS", "Documents")
}

/// A folder from `user-dirs.dirs` in the config folder (the desktop's own
/// list, in the user's language), else `<home>/<fallback>` if it exists.
#[cfg(target_os = "linux")]
fn xdg_user_dir(name: &str, fallback: &str) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let key = format!("XDG_{name}_DIR=");
    let listed = std::fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .and_then(|text| {
            let line = text.lines().find(|l| l.trim_start().starts_with(&key))?;
            let value = line.trim_start()[key.len()..].trim().trim_matches('"');
            let path = match value.strip_prefix("$HOME") {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None => PathBuf::from(value),
            };
            // The home folder itself means the folder is switched off.
            (path.is_absolute() && path != home).then_some(path)
        });
    listed.or_else(|| Some(home.join(fallback)).filter(|p| p.is_dir()))
}

/// Wherever the user moved it. Through the Windows API: the `directories`
/// crate imports `CoTaskMemFree` from `combase.dll`, which Windows 7 lacks.
#[cfg(windows)]
fn downloads_folder() -> Option<PathBuf> {
    use windows_sys::Win32::UI::Shell::FOLDERID_Downloads;
    known_folder(&FOLDERID_Downloads)
}

/// Wherever the user moved it.
#[cfg(windows)]
pub fn documents_folder() -> Option<PathBuf> {
    use windows_sys::Win32::UI::Shell::FOLDERID_Documents;
    known_folder(&FOLDERID_Documents)
}

#[cfg(windows)]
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

/// `%APPDATA%\WireFerry`: config, keys, history, logs.
#[cfg(windows)]
pub fn app_data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("WireFerry"))
}

/// `$XDG_DATA_HOME/wireferry`, normally `.local/share/wireferry` in the home
/// folder: config, keys, history, logs.
#[cfg(target_os = "linux")]
pub fn app_data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
    Some(base.join("wireferry"))
}

/// `Library/Application Support/WireFerry` in the home folder: config,
/// keys, history, logs.
#[cfg(target_os = "macos")]
pub fn app_data_dir() -> Option<PathBuf> {
    Some(home_folder("Library/Application Support")?.join("WireFerry"))
}

/// `%APPDATA%\WireFerry\config\<stem>.<ext>` (`.local/share/wireferry/config`
/// on Linux), or `<stem>-<profile>.<ext>` for a profile.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub fn data_file(stem: &str, ext: &str) -> Option<PathBuf> {
    let dir = app_data_dir()?.join("config");
    let file = match profile() {
        Some(p) => format!("{stem}-{p}.{ext}"),
        None => format!("{stem}.{ext}"),
    };
    Some(dir.join(file))
}

/// In the app's private storage; there are no profiles on Android.
#[cfg(target_os = "android")]
pub fn data_file(stem: &str, ext: &str) -> Option<PathBuf> {
    Some(crate::platform::paths()?.data.join(format!("{stem}.{ext}")))
}

impl Config {
    fn path() -> Option<PathBuf> {
        data_file("config", "json")
    }

    /// Creates (and saves) the defaults on the first run.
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

    /// Without creating a config file.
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

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_full_name_comes_first_then_the_user_name() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(pick_name(s("Dipu Ranjan"), s("dr")), s("Dipu Ranjan"));
        assert_eq!(pick_name(s("  "), s("dr")), s("dr"));
        assert_eq!(pick_name(None, s("dr")), s("dr"));
        assert_eq!(pick_name(None, None), None);
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn this_account_has_a_name() {
        assert!(device_name().is_some_and(|n| !n.is_empty()));
    }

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
