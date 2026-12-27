//! A small log file per profile, for finding out what happened on a PC:
//! `%APPDATA%\WireFerry\logs\wireferry.log` (`wireferry-<profile>.log` for a
//! profile). At 1 MB it is renamed to `….old.log`, replacing the previous
//! one, so at most about 2 MB is kept.
//!
//! WireFerry logs what it does (start, devices, transfers, failures); other
//! libraries only their warnings and errors. Message texts and file contents
//! are never logged. Crashes are logged with where they happened.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use chrono::Local;
use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::config::profile;
use crate::model::lock;

const MAX_SIZE: u64 = 1 << 20;

struct FileLog {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

#[cfg(target_os = "android")]
pub fn dir() -> Option<PathBuf> {
    Some(crate::platform::paths()?.logs.clone())
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub fn dir() -> Option<PathBuf> {
    Some(crate::config::app_data_dir()?.join("logs"))
}

fn file_name(old: bool) -> String {
    let stem = match profile() {
        Some(p) => format!("wireferry-{p}"),
        None => "wireferry".to_string(),
    };
    if old {
        format!("{stem}.old.log")
    } else {
        format!("{stem}.log")
    }
}

pub fn path() -> Option<PathBuf> {
    Some(dir()?.join(file_name(false)))
}

/// Later calls do nothing.
pub fn init() {
    let Some(path) = path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let logger = FileLog {
        file: Mutex::new(open(&path)),
        path,
    };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
}

fn open(path: &PathBuf) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(path).ok()
}

impl Log for FileLog {
    fn enabled(&self, m: &Metadata) -> bool {
        if m.target().starts_with("wireferry") {
            m.level() <= Level::Info
        } else {
            m.level() <= Level::Warn
        }
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let thread = std::thread::current();
        let line = format!(
            "{} {:<5} [{}] {}\r\n",
            Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            record.level(),
            thread.name().unwrap_or("?"),
            record.args()
        );
        let mut file = lock(&self.file);
        let too_big = file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .is_some_and(|m| m.len() >= MAX_SIZE);
        if too_big {
            *file = None; // close it before renaming
            let old = self.path.with_file_name(file_name(true));
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::rename(&self.path, &old);
            *file = open(&self.path);
        }
        if let Some(f) = file.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
        #[cfg(target_os = "android")]
        logcat::write(record.level(), &line);
    }

    fn flush(&self) {
        if let Some(f) = lock(&self.file).as_mut() {
            let _ = f.flush();
        }
    }
}

/// Log every panic with where it happened, and print it for who started
/// WireFerry in a terminal. On the thread named `ui_thread`,
/// `on_ui_crash` also gets the log's path, to tell the user before exiting.
pub fn log_crashes(
    ui_thread: &'static str,
    on_ui_crash: impl Fn(Option<PathBuf>) + Send + Sync + 'static,
) {
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("?");
        let trace = std::backtrace::Backtrace::force_capture();
        log::error!("crash in thread {name}: {info}\n{trace}");
        log::logger().flush();
        let _ = writeln!(std::io::stderr(), "{}: {info}", crate::NAME);
        if name == ui_thread {
            on_ui_crash(path());
        }
    }));
}

/// Also in logcat, for `adb logcat -s WireFerry`.
#[cfg(target_os = "android")]
mod logcat {
    use std::ffi::{CString, c_char, c_int};

    use log::Level;

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    pub fn write(level: Level, line: &str) {
        // android/log.h: DEBUG 3, INFO 4, WARN 5, ERROR 6.
        let prio = match level {
            Level::Error => 6,
            Level::Warn => 5,
            Level::Info => 4,
            Level::Debug | Level::Trace => 3,
        };
        let Ok(text) = CString::new(line.trim_end().replace('\0', " ")) else {
            return;
        };
        // SAFETY: both are NUL-terminated and outlive the call.
        unsafe {
            __android_log_write(prio, c"WireFerry".as_ptr(), text.as_ptr());
        }
    }
}

/// E.g. "Fedora Linux 41 (Workstation Edition), kernel 6.11.4, wayland GNOME".
#[cfg(target_os = "linux")]
pub fn os_version() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = release
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim_matches('"').to_string())
        .unwrap_or_else(|| "Linux".into());
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    format!("{name}, kernel {}, {session} {desktop}", kernel.trim())
}

/// E.g. "macOS 15.2 (24C101), arm64".
#[cfg(target_os = "macos")]
pub fn os_version() -> String {
    let run = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    format!(
        "macOS {} ({}), {}",
        run("sw_vers", &["-productVersion"]),
        run("sw_vers", &["-buildVersion"]),
        run("uname", &["-m"])
    )
}

/// E.g. "Windows 10 Pro 22H2 (build 19045), 64-bit".
#[cfg(windows)]
pub fn os_version() -> String {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let get = |name: &str| {
        key.as_ref()
            .ok()
            .and_then(|k| k.get_value::<String, _>(name).ok())
            .unwrap_or_default()
    };
    let mut product = get("ProductName");
    let build = get("CurrentBuild");
    // Windows 11 still calls itself "Windows 10" here; its builds start at 22000.
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
        product = product.replace("Windows 10", "Windows 11");
    }
    let release = get("DisplayVersion");
    let bits = if cfg!(target_pointer_width = "64") {
        "64-bit program"
    } else {
        "32-bit program"
    };
    format!("{product} {release} (build {build}), {bits}").replace("  ", " ")
}
