//! One AntarShare per profile and user: the first one listens on a Unix
//! socket in the abstract namespace (it disappears with the process, so
//! nothing is left behind after a crash); a second start connects to it and
//! asks it to show its window.

use std::io::{BufRead, BufReader, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::time::{Duration, Instant};

/// Abstract names are shared by every user of the computer.
fn address(profile: Option<&str>) -> Option<SocketAddr> {
    let uid = std::fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(0);
    let name = match profile {
        Some(p) => format!("antarshare.{uid}.{p}"),
        None => format!("antarshare.{uid}"),
    };
    SocketAddr::from_abstract_name(name.as_bytes()).ok()
}

/// `false` if one already runs for this profile. Lasts until the process ends.
pub fn claim(profile: Option<&str>) -> bool {
    let Some(addr) = address(profile) else {
        return true;
    };
    let listener = match UnixListener::bind_addr(&addr) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => return false,
        Err(e) => {
            log::warn!("couldn't make sure only one AntarShare runs: {e}");
            return true;
        }
    };
    let _ = std::thread::Builder::new()
        .name("instance".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                if BufReader::new(stream).read_line(&mut line).is_ok() && line.trim() == "show" {
                    crate::window::show();
                }
            }
        });
    true
}

/// Ask the running AntarShare to show its window. It may still be starting,
/// so this tries during a few seconds.
pub fn show_running(profile: Option<&str>) -> bool {
    let Some(addr) = address(profile) else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(mut s) = UnixStream::connect_addr(&addr) {
            return s.write_all(b"show\n").is_ok();
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
