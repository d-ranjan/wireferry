//! WireFerry's engine: discovery, transfers, history and the state the UI
//! shows. It knows nothing of the UI, so it can be tested headless.

#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
)))]
compile_error!("WireFerry supports Windows, Linux and macOS, and Android for the phone app.");

// Desktop only: the phone app has none of these (see docs/android.md). The
// Linux versions, in `linux/`, and the Mac ones, in `macos/`, offer the same
// functions (see docs/linux.md and docs/mac.md). The window is the app's own
// on both, so they share Linux's window module.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod announce;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[cfg_attr(target_os = "linux", path = "linux/autostart.rs")]
#[cfg_attr(target_os = "macos", path = "macos/autostart.rs")]
pub mod autostart;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod cowork;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[cfg_attr(target_os = "linux", path = "linux/firewall.rs")]
#[cfg_attr(target_os = "macos", path = "macos/firewall.rs")]
pub mod firewall;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[cfg_attr(target_os = "linux", path = "linux/instance.rs")]
#[cfg_attr(target_os = "macos", path = "macos/instance.rs")]
pub mod instance;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod sound;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[cfg_attr(target_os = "linux", path = "linux/tray.rs")]
#[cfg_attr(target_os = "macos", path = "macos/tray.rs")]
pub mod tray;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[cfg_attr(
    any(target_os = "linux", target_os = "macos"),
    path = "linux/window.rs"
)]
pub mod window;

#[cfg(target_os = "android")]
pub mod platform;

pub mod config;
pub mod discovery;
pub mod history;
pub mod icon;
pub mod logging;
pub mod media_list;
pub mod model;
pub mod picked;
pub mod proto;
pub mod recv;
pub mod search;
pub mod secure;
pub mod send;
pub mod util;
pub mod view;

use std::sync::Arc;

use model::Shared;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The app's name as people see it: WireFerry, or the name in the
/// `WIREFERRY_NAME` environment variable when it was built (see
/// `docs/building.md#another-name`). Only what people read uses it; files,
/// folders, the wire and Windows' own names for the app (firewall rules,
/// start at sign-in, the tray class) stay the same.
pub const NAME: &str = match option_env!("WIREFERRY_NAME") {
    Some(name) if !name.is_empty() => name,
    _ => "WireFerry",
};

/// Default UDP port.
pub const DISCOVERY_PORT: u16 = 41816;
/// Default TCP port.
pub const TRANSFER_PORT: u16 = 41818;

/// (Re)start discovery and the listener on the configured ports. A port that
/// can't be bound becomes a warning.
pub fn apply_ports(shared: &Arc<Shared>) {
    let config = shared.config();
    match recv::restart(shared, config.transfer_port) {
        Ok(_) => {
            log::info!("receiving on TCP port {}", config.transfer_port);
            shared.clear_warning("transfer")
        }
        Err(e) => {
            log::warn!("transfer port {}: {e}", config.transfer_port);
            shared.warn(
                "transfer",
                format!(
                    "Can't receive files on port {}. Choose another port in Settings.",
                    config.transfer_port
                ),
            );
        }
    }
    match discovery::restart(shared, config.discovery_port) {
        Ok(()) => {
            log::info!("discovery on UDP port {}", config.discovery_port);
            shared.clear_warning("discovery")
        }
        Err(e) => {
            log::warn!("discovery port {}: {e}", config.discovery_port);
            shared.warn(
                "discovery",
                format!(
                    "Can't find devices on port {}. Choose another port in Settings.",
                    config.discovery_port
                ),
            );
        }
    }
}
