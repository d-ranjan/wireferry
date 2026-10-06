//! Start LANShare when the user signs in.
//!
//! Windows' per-user "Run" registry key is the source of truth (not the
//! config), so the setting stays correct even if the entry is removed
//! elsewhere, e.g. in Task Manager's "Startup apps". No admin rights needed.
//! Each profile gets its own entry.

use std::io;

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

use crate::config::profile;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn entry_name() -> String {
    match profile() {
        Some(p) => format!("LANShare ({p})"),
        None => "LANShare".into(),
    }
}

/// Whether LANShare starts when the user signs in.
pub fn is_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN, KEY_READ)
        .and_then(|k| k.get_value::<String, _>(entry_name()))
        .is_ok()
}

/// Turn starting at sign-in on or off. The entry starts the current
/// executable minimized (and with the current profile).
pub fn set(enable: bool) -> io::Result<()> {
    let (key, _) =
        RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(RUN, KEY_SET_VALUE)?;
    if !enable {
        return match key.delete_value(entry_name()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
    }
    let mut line = format!("\"{}\" --minimized", std::env::current_exe()?.display());
    if let Some(p) = profile() {
        line += &format!(" --profile \"{p}\"");
    }
    key.set_value(entry_name(), &line)
}
