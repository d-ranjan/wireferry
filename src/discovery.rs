//! Presence over UDP broadcast: every device announces itself periodically
//! (`announce_interval` in the config) on each interface's broadcast address
//! and listens for others.

use std::collections::HashSet;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};

use crate::model::Shared;

const APP: &str = "lanshare";

#[derive(Serialize, Deserialize)]
struct Announce {
    app: String,
    v: u32,
    uuid: String,
    name: String,
    os: String,
    port: u16,
}

/// Announce and listen on UDP `port` in the background.
pub fn start(shared: &Arc<Shared>, port: u16) -> io::Result<()> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // Several instances (or profiles) on one machine can share the port.
    socket.set_reuse_address(true)?;
    socket.set_broadcast(true)?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into())?;
    let socket: UdpSocket = socket.into();
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    shared.discovery_port.store(port, Ordering::Relaxed);
    // Threads stop once `restart` has moved discovery to another port.
    let replaced = move |sh: &Shared| sh.discovery_port.load(Ordering::Relaxed) != port;

    let tx = socket.try_clone()?;
    let sh = shared.clone();
    thread::Builder::new()
        .name("announce".into())
        .spawn(move || {
            while !replaced(&sh) {
                let msg = announcement(&sh);
                for target in broadcast_targets(port) {
                    let _ = tx.send_to(&msg, target);
                }
                // Read every round so a changed interval applies without a restart.
                thread::sleep(Duration::from_secs(
                    sh.config().announce_interval.clamp(1, 60),
                ));
            }
        })?;

    let sh = shared.clone();
    thread::Builder::new()
        .name("discover".into())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            while !replaced(&sh) {
                let Ok((n, src)) = socket.recv_from(&mut buf) else {
                    continue;
                };
                let Ok(a) = serde_json::from_slice::<Announce>(&buf[..n]) else {
                    continue;
                };
                if a.app != APP || a.port == 0 || a.uuid == sh.config().uuid {
                    continue;
                }
                let addr = SocketAddr::new(src.ip(), a.port);
                if sh.upsert_peer(&a.uuid, &a.name, &a.os, addr) {
                    // Answer a newcomer directly so it sees us without waiting a full interval.
                    let _ = socket.send_to(&announcement(&sh), SocketAddr::new(src.ip(), port));
                }
            }
        })?;
    Ok(())
}

/// Move discovery to `port`; the old port keeps working if the new one fails.
pub fn restart(shared: &Arc<Shared>, port: u16) -> io::Result<()> {
    if shared.discovery_port.load(Ordering::Relaxed) == port {
        return Ok(());
    }
    start(shared, port)
}

fn announcement(shared: &Shared) -> Vec<u8> {
    let config = shared.config();
    serde_json::to_vec(&Announce {
        app: APP.into(),
        v: 1,
        uuid: config.uuid,
        name: config.name,
        os: std::env::consts::OS.into(),
        port: shared.listen_port.load(Ordering::Relaxed),
    })
    .unwrap_or_default()
}

/// The limited broadcast address plus every interface's directed broadcast
/// (Windows only sends 255.255.255.255 out of one interface).
fn broadcast_targets(port: u16) -> Vec<SocketAddr> {
    let mut set = HashSet::new();
    set.insert(SocketAddr::from((Ipv4Addr::BROADCAST, port)));
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            if let if_addrs::IfAddr::V4(v4) = iface.addr
                && let Some(b) = v4.broadcast
            {
                set.insert(SocketAddr::from((b, port)));
            }
        }
    }
    set.into_iter().collect()
}

/// IPv4 addresses of this machine, for display.
pub fn local_ips() -> Vec<Ipv4Addr> {
    let mut ips: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => Some(v4.ip),
            _ => None,
        })
        .filter(|ip| !ip.is_link_local())
        .collect();
    ips.sort();
    ips.dedup();
    ips
}
