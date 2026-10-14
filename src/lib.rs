//! LANShare's engine: discovery, transfers, history and the state the UI
//! shows. It knows nothing of the UI, so it can be tested headless.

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
pub mod util;
pub mod window;

use std::sync::Arc;

use model::Shared;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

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
