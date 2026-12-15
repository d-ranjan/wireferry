//! One WireFerry per profile: the first one listens on a Unix socket in its
//! data folder (macOS has no abstract socket names); a second start connects
//! to it and asks it to show its window. A socket left behind by a crash
//! accepts no connection, so the next start takes its place.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// `instance.sock`, or `instance-<profile>.sock`, next to the config.
fn address(profile: Option<&str>) -> Option<PathBuf> {
    let dir = crate::config::app_data_dir()?;
    let name = match profile {
        Some(p) => format!("instance-{p}.sock"),
        None => "instance.sock".into(),
    };
    Some(dir.join(name))
}

/// `false` if one already runs for this profile. Lasts until the process ends.
pub fn claim(profile: Option<&str>) -> bool {
    let Some(path) = address(profile) else {
        return true;
    };
    if UnixStream::connect(&path).is_ok() {
        return false;
    }
    let _ = std::fs::remove_file(&path);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => return false,
        Err(e) => {
            log::warn!("couldn't make sure only one WireFerry runs: {e}");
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

/// Ask the running WireFerry to show its window. It may still be starting,
/// so this tries during a few seconds.
pub fn show_running(profile: Option<&str>) -> bool {
    let Some(path) = address(profile) else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(mut s) = UnixStream::connect(&path) {
            return s.write_all(b"show\n").is_ok();
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
