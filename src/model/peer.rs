//! A device on the network.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::proto::PROTOCOL;

#[derive(Clone, Debug)]
pub struct Peer {
    pub uuid: String,
    pub name: String,
    pub os: String,
    /// Where to reach it, most promising first (a PC can have several IPs).
    pub addrs: Vec<SocketAddr>,
    /// When it last announced itself; `None` for devices only known from history.
    pub last_seen: Option<Instant>,
    /// The protocol it speaks; `None` until it has announced itself.
    pub protocol: Option<u32>,
    /// Its LANShare version, e.g. "0.1.0" (empty for versions before 0.1.0's
    /// version check).
    pub version: Option<String>,
}

/// Whether two LANShares can exchange anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compat {
    /// Same protocol (or not known yet).
    Same,
    /// The other device has an older LANShare.
    Older,
    /// The other device has a newer LANShare.
    Newer,
}

impl Peer {
    /// Online if it announced itself within `timeout`.
    pub fn is_online(&self, timeout: Duration) -> bool {
        self.last_seen.is_some_and(|t| t.elapsed() < timeout)
    }

    pub fn compat(&self) -> Compat {
        match self.protocol {
            Some(p) if p < PROTOCOL => Compat::Older,
            Some(p) if p > PROTOCOL => Compat::Newer,
            _ => Compat::Same,
        }
    }
}
