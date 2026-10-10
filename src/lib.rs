//! LANShare - fast file sharing and messaging on your local network.
//!
//! The library holds everything except the UI: device discovery over UDP
//! broadcast, the multi-stream TCP transfer engine and the shared state the
//! UI renders from. Keeping it UI-agnostic lets the engine be tested headless.

#[cfg(not(windows))]
compile_error!("LANShare currently supports Windows only.");

pub mod autostart;
pub mod config;
pub mod cowork;
pub mod discovery;
pub mod firewall;
pub mod history;
pub mod icon;
pub mod instance;
pub mod logging;
pub mod model;
pub mod proto;
pub mod recv;
pub mod search;
pub mod secure;
pub mod send;
pub mod sound;
pub mod tray;
pub mod update;
pub mod util;
pub mod window;

use std::sync::Arc;

use model::Shared;

/// This LANShare's version, e.g. "0.1.0" (from Cargo.toml).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default UDP port for presence broadcasts.
pub const DISCOVERY_PORT: u16 = 41816;
/// Default TCP port for incoming transfers.
pub const TRANSFER_PORT: u16 = 41818;

/// Start discovery and the transfer listener on the configured ports, or move
/// them there after the ports were changed. Failures become user-visible warnings.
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
