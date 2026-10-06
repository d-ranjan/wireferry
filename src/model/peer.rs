//! A device on the network.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Peer {
    pub uuid: String,
    pub name: String,
    pub os: String,
    /// Where to reach it, most promising first (a PC can have several IPs).
    pub addrs: Vec<SocketAddr>,
    /// When it last announced itself; `None` for devices only known from history.
    pub last_seen: Option<Instant>,
}

impl Peer {
    /// Online if it announced itself within `timeout`.
    pub fn is_online(&self, timeout: Duration) -> bool {
        self.last_seen.is_some_and(|t| t.elapsed() < timeout)
    }
}
