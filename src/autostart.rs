//! Start at sign-in. The per-user Run key is the source of truth, not the
//! config, so the setting stays right when the entry is removed elsewhere
//! (Task Manager's "Startup apps"). Each profile has its own entry.

use std::io;

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

use crate::config::profile;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn entry_name() -> String {
    named("AntarShare")
}

fn named(app: &str) -> String {
    match profile() {
        Some(p) => format!("{app} ({p})"),
        None => app.into(),
    }
}

/// The entry LANShare (this app's name until 0.1.7) wrote is replaced by one
/// for this executable, so start at sign-in stays as the person set it.
pub fn take_over_old_entry() {
    let Ok(key) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN, KEY_READ | KEY_SET_VALUE)
    else {
        return;
    };
    let old = named("LANShare");
    if key.get_value::<String, _>(&old).is_err() {
        return;
    }
    if key.delete_value(&old).is_ok() {
        match set(true) {
            Ok(()) => log::info!("start at sign-in moved over from LANShare"),
            Err(e) => log::warn!("couldn't move start at sign-in over from LANShare: {e}"),
        }
    }
}

pub fn is_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN, KEY_READ)
        .and_then(|k| k.get_value::<String, _>(entry_name()))
        .is_ok()
}

/// The entry starts this executable minimized, with the current profile.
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
