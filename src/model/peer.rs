use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::proto::PROTOCOL;

#[derive(Clone, Debug)]
pub struct Peer {
    pub uuid: String,
    pub name: String,
    pub os: String,
    /// Best first (a PC can have several IPs).
    pub addrs: Vec<SocketAddr>,
    /// `None` for devices only known from history.
    pub last_seen: Option<Instant>,
    /// `None` until it has announced itself.
    pub protocol: Option<u32>,
    /// `None` from AntarShare installs before 0.1.0.
    pub version: Option<String>,
}

/// Whether two AntarShare installs can exchange anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compat {
    /// Same protocol, or not known yet.
    Same,
    Older,
    Newer,
}

impl Peer {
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
