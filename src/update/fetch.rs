//! Handing out and fetching an update (docs/updates.md#fetching-an-update):
//!
//! ```text
//! client -> "LANS" | u32 0xFFFFFFFF
//! master <- reply (0 = here it comes; 1 | u16 len | reason, e.g. "no update")
//!           | u32 len | description JSON | installer (size bytes)
//! ```
//!
//! Not encrypted: the installer isn't secret, and the master's signature
//! shows whether it arrived unchanged. This format never changes, so any
//! LANShare can update from a newer one.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use ed25519_dalek::VerifyingKey;

use super::store::{self, Package};
use super::{Release, Version};
use crate::model::Shared;
use crate::proto::{self, MAGIC, UPDATE_REQUEST};
use crate::util;

/// The biggest installer accepted.
const MAX_INSTALLER: u64 = 200 * 1024 * 1024;
/// The biggest description accepted.
const MAX_DESCRIPTION: u32 = 64 * 1024;
/// Waiting longer than this for the other PC means it is gone.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Answer a request for the update on `tcp` (its start has been read).
/// Only the update master has one to give.
pub fn serve(shared: &Shared, mut tcp: TcpStream, peer: SocketAddr) {
    let _ = tcp.set_write_timeout(Some(TIMEOUT));
    let offer = shared.update_master.get().and_then(|m| m.offer());
    let result = match &offer {
        Some(package) => send(&mut tcp, package),
        None => proto::write_reply(&mut tcp, Err("no update")),
    };
    match (offer, result) {
        (Some(p), Ok(())) => log::info!("handed LANShare {} to {peer}", p.release.version),
        (Some(p), Err(e)) => log::info!(
            "couldn't hand LANShare {} to {peer}: {e}",
            p.release.version
        ),
        (None, _) => {}
    }
}

fn send(tcp: &mut TcpStream, package: &Package) -> io::Result<()> {
    let file = File::open(&package.installer);
    let Ok(file) = file else {
        return proto::write_reply(tcp, Err("no update"));
    };
    proto::write_reply(tcp, Ok(()))?;
    let json = serde_json::to_vec(&package.release).expect("a release is plain data");
    let mut head = (json.len() as u32).to_be_bytes().to_vec();
    head.extend_from_slice(&json);
    tcp.write_all(&head)?;
    let sent = io::copy(&mut file.take(package.release.size), tcp)?;
    if sent != package.release.size {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the installer is shorter than published",
        ));
    }
    Ok(())
}

/// Fetch the update from the first of `addrs` that answers, if it is newer
/// than `newer_than` and signed with `trusted`, and keep it in `dir`.
pub fn fetch(
    addrs: &[SocketAddr],
    trusted: &VerifyingKey,
    newer_than: Version,
    dir: &Path,
) -> Result<Package, String> {
    let mut last = "no address".to_string();
    for &addr in addrs {
        match fetch_from(addr, trusted, newer_than, dir) {
            Ok(package) => return Ok(package),
            Err(e) => last = format!("{addr}: {e}"),
        }
    }
    Err(last)
}

fn fetch_from(
    addr: SocketAddr,
    trusted: &VerifyingKey,
    newer_than: Version,
    dir: &Path,
) -> Result<Package, String> {
    let tcp = util::connect(addr).map_err(|e| e.to_string())?;
    let _ = tcp.set_read_timeout(Some(TIMEOUT));
    let _ = tcp.set_write_timeout(Some(TIMEOUT));
    let mut start = MAGIC.to_vec();
    start.extend_from_slice(&UPDATE_REQUEST.to_be_bytes());
    (&tcp).write_all(&start).map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(tcp);
    proto::read_reply(&mut reader).map_err(|e| e.to_string())??;

    let mut len = [0u8; 4];
    reader.read_exact(&mut len).map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(len);
    if len > MAX_DESCRIPTION {
        return Err("description too long".into());
    }
    let mut json = vec![0u8; len as usize];
    reader.read_exact(&mut json).map_err(|e| e.to_string())?;
    let release: Release =
        serde_json::from_slice(&json).map_err(|_| "unreadable description".to_string())?;
    if !release.is_signed_by(trusted) {
        return Err("not signed by the update master".into());
    }
    let version = release.version().ok_or("no version")?;
    if version <= newer_than {
        return Err(format!("LANShare {version} isn't newer than {newer_than}"));
    }
    if release.size > MAX_INSTALLER {
        return Err(format!("installer too big ({} bytes)", release.size));
    }

    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let part = store::part_file(dir, &release.version);
    let received = File::create(&part).and_then(|mut file| {
        let n = io::copy(&mut (&mut reader).take(release.size), &mut file)?;
        file.flush()?;
        Ok(n)
    });
    match received {
        Ok(n) if n == release.size && release.describes(&part) => {}
        Ok(_) => {
            let _ = fs::remove_file(&part);
            return Err("the installer arrived damaged".into());
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
            return Err(e.to_string());
        }
    }
    store::store(dir, &release, &part).map_err(|e| e.to_string())
}
