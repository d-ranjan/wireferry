use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use socket2::SockRef;

/// Socket buffer size; large enough for 10 GbE LAN bandwidth-delay products.
const SOCKET_BUFFER: usize = 4 << 20;

/// Tune a transfer socket for throughput.
pub fn tune_socket(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let sock = SockRef::from(stream);
    let _ = sock.set_send_buffer_size(SOCKET_BUFFER);
    let _ = sock.set_recv_buffer_size(SOCKET_BUFFER);
    let _ = sock.set_keepalive(true);
}

pub fn connect(addr: SocketAddr) -> std::io::Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    tune_socket(&stream);
    Ok(stream)
}

/// Connect to the first of `addrs` that answers. A PC can have several IPs,
/// only some of which are reachable from here; the list is best-first.
pub fn connect_any(addrs: &[SocketAddr]) -> std::io::Result<(TcpStream, SocketAddr)> {
    let mut last = std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "no address");
    for &addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
            Ok(stream) => {
                tune_socket(&stream);
                return Ok((stream, addr));
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Bytes free for this user on the drive holding `path` (or its nearest
/// existing parent); `None` when Windows can't tell.
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let dir = path.ancestors().find(|p| p.is_dir())?;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated and outlives the call; the other
    // results aren't asked for.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

/// A file mapped read-only for the rest of the program, instead of read
/// into memory: its pages count as shared file memory, not LANShare's own.
/// For files that don't change while Windows runs, like the system fonts.
pub fn map_file(path: &Path) -> Option<&'static [u8]> {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
    };
    let file = std::fs::File::open(path).ok()?;
    let len = usize::try_from(file.metadata().ok()?.len())
        .ok()
        .filter(|&len| len > 0)?;
    // SAFETY: the file handle is open for the calls; the mapping handle is
    // closed once the view exists, and the view is never unmapped, so the
    // slice stays valid. A mapped file can't be truncated.
    unsafe {
        let mapping = CreateFileMappingW(
            file.as_raw_handle() as _,
            std::ptr::null(),
            PAGE_READONLY,
            0,
            0,
            std::ptr::null(),
        );
        if mapping == 0 {
            return None;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(mapping);
        if view.Value.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(view.Value as *const u8, len))
    }
}

/// A device's name as a folder name: no characters Windows doesn't allow in
/// one, no dots or spaces at the end, no reserved names.
pub fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
        .take(60)
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    let stem = cleaned.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|n| matches!(n.as_bytes(), [b'0'..=b'9']))
        });
    match cleaned {
        c if c.is_empty() => "Device".into(),
        c if reserved => format!("{c}_"),
        c => c,
    }
}

/// `report.pdf` + 2 -> `report (2).pdf`
pub fn with_suffix(name: &str, n: u32) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{} ({n}){}", &name[..dot], &name[dot..]),
        _ => format!("{name} ({n})"),
    }
}

pub fn format_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if v < 10.0 {
        format!("{v:.2} {}", UNITS[unit])
    } else if v < 100.0 {
        format!("{v:.1} {}", UNITS[unit])
    } else {
        format!("{v:.0} {}", UNITS[unit])
    }
}

pub fn format_rate(bytes_per_sec: f64) -> String {
    format!("{}/s", format_bytes(bytes_per_sec.max(0.0) as u64))
}

pub fn format_duration(d: Duration) -> String {
    let s = d.as_secs();
    if s == 0 {
        format!("{:.1}s", d.as_secs_f64())
    } else if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    }
}

pub fn os_label(os: &str) -> &str {
    match os {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        "android" => "Android",
        "ios" => "iOS",
        "" => "Unknown",
        other => other,
    }
}

/// Whether a file is of a kind that is safe to open with a click: documents,
/// pictures, sound and video. Programs, scripts, archives, disk images,
/// shortcuts and anything unknown are only shown in their folder.
pub fn opens_safely(path: &Path) -> bool {
    const SAFE: &[&str] = &[
        "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt",
        "md", "csv", "log", "png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "tif", "tiff",
        "mp3", "wav", "flac", "ogg", "m4a", "aac", "wma", "mp4", "mkv", "avi", "mov", "wmv",
        "webm", "m4v",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SAFE.iter().any(|s| e.eq_ignore_ascii_case(s)))
}

/// Open a file with its default application.
pub fn open(path: &Path) {
    let _ = Command::new("explorer").arg(path).spawn();
}

/// Show a file selected in Explorer.
pub fn reveal(path: &Path) {
    use std::os::windows::process::CommandExt;
    // explorer needs `/select,"path"` verbatim; normal argument quoting breaks it.
    let _ = Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names_become_folder_names() {
        assert_eq!(folder_name("Office PC"), "Office PC");
        assert_eq!(folder_name(r"a/b\c:d*e?"), "abcde");
        assert_eq!(folder_name("  Dipu's PC...  "), "Dipu's PC");
        assert_eq!(folder_name("..."), "Device");
        assert_eq!(folder_name("NUL"), "NUL_");
        assert_eq!(folder_name("com1.txt"), "com1.txt_");
        assert_eq!(folder_name(&"x".repeat(100)).len(), 60);
    }

    #[test]
    fn only_documents_and_media_open_with_a_click() {
        for ok in ["a.pdf", "B.DOCX", "x.y.png", "c:/t/song.mp3", "v.MKV"] {
            assert!(opens_safely(Path::new(ok)), "{ok}");
        }
        for not in [
            "setup.exe",
            "a.rar",
            "disk.iso",
            "a.zip",
            "run.bat",
            "x.ps1",
            "m.msi",
            "l.lnk",
            "page.html",
            "macro.docm",
            "noext",
            "a.pdf.exe",
            "a.js",
            "a.svg",
            ".pdf",
        ] {
            assert!(!opens_safely(Path::new(not)), "{not}");
        }
    }

    #[test]
    fn suffix_keeps_extension() {
        assert_eq!(with_suffix("a.pdf", 1), "a (1).pdf");
        assert_eq!(with_suffix("folder", 2), "folder (2)");
        assert_eq!(with_suffix(".bashrc", 1), ".bashrc (1)");
    }

    #[test]
    fn bytes_are_human() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.50 KB");
        assert_eq!(format_bytes(250 << 20), "250 MB");
    }
}
