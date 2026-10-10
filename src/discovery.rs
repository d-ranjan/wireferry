//! Presence over UDP broadcast: every device announces itself periodically
//! (`announce_interval` in the config) on each interface's broadcast address
//! and listens for others.
//!
//! A hidden PC (Settings > Privacy: only contacts) still listens to everyone,
//! but sends its announcement only to its contacts' addresses, one by one,
//! and answers no newcomer that isn't one.
//!
//! A PC may have several IPv4 addresses (e.g. one per "IP series" on a flat
//! switched network). Announcements list all of them, and the receiver ranks
//! them so that addresses in a subnet it shares come first: the packet's
//! source address alone may be one this PC cannot reach.

use std::collections::HashSet;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};

use crate::model::{Shared, lock};
use crate::proto::PROTOCOL;

const APP: &str = "lanshare";

#[derive(Serialize, Deserialize)]
struct Announce {
    app: String,
    v: u32,
    uuid: String,
    name: String,
    os: String,
    port: u16,
    /// Every IPv4 address of the sender (absent from older versions).
    #[serde(default)]
    ips: Vec<Ipv4Addr>,
    /// The sender's LANShare version (absent before version checks).
    #[serde(default)]
    version: String,
    /// The update the sender hands out: only the update master has one
    /// (absent everywhere else, and from older versions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    update: Option<String>,
}

/// A UDP socket made without `WSA_FLAG_NO_HANDLE_INHERIT`, which `Socket::new`
/// always asks for: Windows 7 without SP1 refuses it ("invalid argument").
fn new_udp_socket() -> io::Result<Socket> {
    use std::os::windows::io::FromRawSocket;

    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, INVALID_SOCKET, IPPROTO_UDP, SOCK_DGRAM, WSA_FLAG_OVERLAPPED, WSASocketW,
    };
    // SAFETY: a plain socket call; on success the new handle is owned by the `Socket`.
    unsafe {
        let raw = WSASocketW(
            AF_INET as i32,
            SOCK_DGRAM,
            IPPROTO_UDP,
            std::ptr::null(),
            0,
            WSA_FLAG_OVERLAPPED,
        );
        if raw == INVALID_SOCKET {
            // Winsock isn't started yet (nothing else has used it): let
            // socket2 start it, which also covers any other failure.
            return Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP));
        }
        Ok(Socket::from_raw_socket(raw as _))
    }
}

/// Announce and listen on UDP `port` in the background.
pub fn start(shared: &Arc<Shared>, port: u16) -> io::Result<()> {
    let socket = new_udp_socket()?;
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
                for target in announce_targets(&sh, port) {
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
                if a.app != APP || a.port == 0 || a.uuid == lock(&sh.config).uuid {
                    continue;
                }
                let addrs: Vec<SocketAddr> = rank_addresses(&a.ips, src.ip(), &interfaces())
                    .into_iter()
                    .map(|ip| SocketAddr::new(ip, a.port))
                    .collect();
                let best = addrs[0].ip();
                let shown: Vec<String> = addrs.iter().map(|a| a.to_string()).collect();
                let ips: Vec<IpAddr> = addrs.iter().map(|a| a.ip()).collect();
                sh.trust.note_ips(&a.uuid, &ips);
                let new = sh.upsert_peer(&a.uuid, &a.name, &a.os, addrs.clone());
                // `v` is the protocol. Pre-release builds announced `v: 1` too, but
                // spoke an incompatible format; they are told apart by sending no
                // version, and treated as older.
                let protocol = if a.version.is_empty() { 0 } else { a.v };
                sh.set_peer_version(&a.uuid, protocol, &a.version);
                if let Some(update) = &a.update {
                    crate::update::noticed(&sh, update, addrs.clone());
                }
                if new {
                    log::info!(
                        "{} is online: LANShare {} (protocol {}), at {}",
                        a.name,
                        if a.version.is_empty() { "older" } else { &a.version },
                        protocol,
                        shown.join(", ")
                    );
                    if protocol != PROTOCOL {
                        log::warn!(
                            "{} speaks protocol {} and this LANShare {PROTOCOL}: they can't exchange anything",
                            a.name,
                            protocol
                        );
                    }
                    // Answer a newcomer directly so it sees us without waiting a full
                    // interval (when hidden, only one that may see this PC).
                    if !sh.hidden() || sh.may_reach(&a.uuid) {
                        let _ = socket.send_to(&announcement(&sh), SocketAddr::new(best, port));
                    }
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
        v: PROTOCOL,
        uuid: config.uuid,
        name: config.name,
        os: std::env::consts::OS.into(),
        port: shared.listen_port.load(Ordering::Relaxed),
        ips: interfaces().into_iter().map(|(ip, _)| ip).collect(),
        version: crate::VERSION.into(),
        update: shared
            .update_master
            .get()
            .and_then(|m| m.offer())
            .map(|p| p.release.version),
    })
    .unwrap_or_default()
}

/// The network adapters, read again at most every few seconds: every
/// announcement and every one received needs them.
fn adapters() -> Vec<if_addrs::Interface> {
    static CACHE: Mutex<Option<(Instant, Vec<if_addrs::Interface>)>> = Mutex::new(None);
    let mut cache = lock(&CACHE);
    match &*cache {
        Some((at, list)) if at.elapsed() < Duration::from_secs(5) => list.clone(),
        _ => {
            let list = if_addrs::get_if_addrs().unwrap_or_default();
            *cache = Some((Instant::now(), list.clone()));
            list
        }
    }
}

/// This PC's IPv4 addresses with their subnet masks (including 169.254.x.x,
/// which some networks use deliberately), sorted and without loopback.
pub fn interfaces() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    let mut list: Vec<(Ipv4Addr, Ipv4Addr)> = adapters()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => Some((v4.ip, v4.netmask)),
            _ => None,
        })
        .collect();
    list.sort();
    list.dedup();
    list
}

/// Order a peer's addresses by how likely they are to be reachable from here:
/// first those in a subnet one of `mine` (address, mask) belongs to, then the
/// rest. Older peers don't list their addresses; then the packet source is used.
/// The order doesn't depend on `src`, so it stays stable between announcements.
pub fn rank_addresses(
    peer_ips: &[Ipv4Addr],
    src: IpAddr,
    mine: &[(Ipv4Addr, Ipv4Addr)],
) -> Vec<IpAddr> {
    let usable = |ip: &Ipv4Addr| !(ip.is_loopback() || ip.is_unspecified() || ip.is_broadcast());
    let mut ips: Vec<Ipv4Addr> = peer_ips.iter().copied().filter(usable).collect();
    match src {
        IpAddr::V4(v4) if ips.is_empty() || !ips.contains(&v4) => ips.push(v4),
        IpAddr::V6(_) if ips.is_empty() => return vec![src],
        _ => {}
    }
    let shared = |ip: &Ipv4Addr| {
        mine.iter().any(|(own, mask)| {
            let m = u32::from(*mask);
            m != 0 && u32::from(*own) & m == u32::from(*ip) & m
        })
    };
    // Stable sort: within each group the peer's own (sorted) order is kept.
    ips.sort_by_key(|ip| !shared(ip));
    ips.into_iter().map(IpAddr::V4).collect()
}

/// Where to announce this PC: everyone, or only those who may see it.
fn announce_targets(shared: &Shared, port: u16) -> Vec<SocketAddr> {
    if shared.hidden() {
        shared
            .hidden_targets()
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect()
    } else {
        broadcast_targets(port)
    }
}

/// The limited broadcast address plus every interface's directed broadcast
/// (Windows only sends 255.255.255.255 out of one interface).
fn broadcast_targets(port: u16) -> Vec<SocketAddr> {
    let mut set = HashSet::new();
    set.insert(SocketAddr::from((Ipv4Addr::BROADCAST, port)));
    for iface in adapters() {
        if iface.is_loopback() {
            continue;
        }
        if let if_addrs::IfAddr::V4(v4) = iface.addr
            && let Some(b) = v4.broadcast
        {
            set.insert(SocketAddr::from((b, port)));
        }
    }
    set.into_iter().collect()
}

/// IPv4 addresses of this machine (used to tell whether it's on a network).
pub fn local_ips() -> Vec<Ipv4Addr> {
    let mut ips: Vec<Ipv4Addr> = interfaces().into_iter().map(|(ip, _)| ip).collect();
    ips.dedup();
    ips
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn shared_subnet_comes_first_whatever_the_source() {
        // This PC is only in the 10.10 and 172.16 series.
        let mine = [
            (v4("10.10.0.7"), v4("255.255.0.0")),
            (v4("172.16.4.7"), v4("255.255.255.0")),
        ];
        // The peer is in 169.254, 192.168 and 10.10; its broadcast came from 192.168.
        let peer = [v4("10.10.3.5"), v4("169.254.9.5"), v4("192.168.1.5")];
        for src in ["192.168.1.5", "169.254.9.5", "10.10.3.5"] {
            let ranked = rank_addresses(&peer, IpAddr::V4(v4(src)), &mine);
            assert_eq!(ranked[0], IpAddr::V4(v4("10.10.3.5")), "src {src}");
            assert_eq!(ranked.len(), 3);
        }
    }

    #[test]
    fn only_the_update_master_announces_an_update() {
        use crate::config::Config;
        use crate::update::{Master, Version, generate_key};

        let field = |shared: &Shared| {
            let json: serde_json::Value = serde_json::from_slice(&announcement(shared)).unwrap();
            json.get("update").cloned()
        };
        let shared = Shared::new(Config::default());
        assert_eq!(field(&shared), None);

        // The master, before and after publishing.
        let master = Master::new(generate_key());
        let dir = tempfile::tempdir().unwrap();
        let installer = dir.path().join("setup.exe");
        std::fs::write(&installer, b"setup").unwrap();
        assert!(shared.update_master.set(master).is_ok());
        assert_eq!(field(&shared), None);
        let master = shared.update_master.get().unwrap();
        let version = Version::parse("99.0.1").unwrap();
        master
            .publish_in(&dir.path().join("update"), &installer, version)
            .unwrap();
        assert_eq!(field(&shared), Some("99.0.1".into()));
    }

    #[test]
    fn a_hidden_pc_announces_itself_only_to_contacts() {
        use crate::config::{Config, Visibility};
        use crate::secure::Identity;

        let shared = Shared::new(Config::default());
        let addr = |n: u8| vec![SocketAddr::from(([192, 168, 1, n], 41818))];
        shared.upsert_peer("ana", "Ana", "windows", addr(2));
        shared.upsert_peer("ben", "Ben", "windows", addr(3));
        assert!(!announce_targets(&shared, 41816).is_empty(), "broadcasts");
        assert!(
            announce_targets(&shared, 41816)
                .iter()
                .all(|t| t.ip() != IpAddr::V4(v4("192.168.1.2")))
        );

        lock(&shared.config).visible_to = Visibility::Contacts;
        assert!(shared.hidden());
        assert!(announce_targets(&shared, 41816).is_empty());
        shared
            .trust
            .add_contact("ana", &Identity::generate().public);
        // A contact last seen elsewhere (remembered from before a restart).
        shared.trust.note_ips("ana", &[IpAddr::V4(v4("10.0.0.2"))]);
        let targets = announce_targets(&shared, 41816);
        assert_eq!(
            targets,
            [
                SocketAddr::from(([10, 0, 0, 2], 41816)),
                SocketAddr::from(([192, 168, 1, 2], 41816)),
            ]
        );

        // "Let people find me" announces to everyone again.
        shared.let_people_find();
        assert!(!shared.hidden());
        assert_ne!(announce_targets(&shared, 41816), targets);
        shared.stop_findable();
        assert!(shared.hidden());
    }

    #[test]
    fn old_peers_fall_back_to_the_source() {
        let mine = [(v4("192.168.1.2"), v4("255.255.255.0"))];
        let ranked = rank_addresses(&[], IpAddr::V4(v4("192.168.1.9")), &mine);
        assert_eq!(ranked, [IpAddr::V4(v4("192.168.1.9"))]);
    }

    #[test]
    fn link_local_counts_as_a_shared_subnet() {
        let mine = [(v4("169.254.1.1"), v4("255.255.0.0"))];
        let peer = [v4("10.10.0.5"), v4("169.254.200.3")];
        let ranked = rank_addresses(&peer, IpAddr::V4(v4("10.10.0.5")), &mine);
        assert_eq!(ranked[0], IpAddr::V4(v4("169.254.200.3")));
    }
}
