//! The firewall on macOS: there is nothing for WireFerry to do. Its firewall
//! is off unless the person switched it on, and then macOS itself asks
//! whether WireFerry may accept incoming connections. So the Settings card
//! never shows (see `docs/mac.md#the-firewall`).

pub fn is_allowed(_discovery_port: u16, _transfer_port: u16) -> bool {
    true
}

pub fn allow(_discovery_port: u16, _transfer_port: u16) -> Result<(), String> {
    Ok(())
}

/// Only the Windows installer opens the firewall itself.
pub fn allow_as_admin(_: u16, _: u16) -> Result<(), String> {
    Err("not used on macOS".into())
}

pub fn remove_as_admin() -> Result<(), String> {
    Err("not used on macOS".into())
}
