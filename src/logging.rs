//! A small log file per profile, for finding out what happened on a PC:
//! `%APPDATA%\lanshare\logs\lanshare.log` (`lanshare-<profile>.log` for a
//! profile). At 1 MB it is renamed to `….old.log`, replacing the previous
//! one, so at most about 2 MB is kept.
//!
//! LANShare logs what it does (start, devices, transfers, failures); other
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

/// When the log is renamed and a new one started.
const MAX_SIZE: u64 = 1 << 20;

struct FileLog {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

/// The folder holding the log files.
pub fn dir() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("lanshare")
            .join("logs"),
    )
}

fn file_name(old: bool) -> String {
    let stem = match profile() {
        Some(p) => format!("lanshare-{p}"),
        None => "lanshare".to_string(),
    };
    if old {
        format!("{stem}.old.log")
    } else {
        format!("{stem}.log")
    }
}

/// The current log file.
pub fn path() -> Option<PathBuf> {
    Some(dir()?.join(file_name(false)))
}

/// Start writing the log. Later calls do nothing.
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
        if m.target().starts_with("lanshare") {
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
    }

    fn flush(&self) {
        if let Some(f) = lock(&self.file).as_mut() {
            let _ = f.flush();
        }
    }
}

/// Log every crash (a panic, on any thread) with where it happened. If it
/// happens on the thread named `ui_thread`, `on_ui_crash` runs too, with the
/// log file's path, to tell the user before the program ends.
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
        if name == ui_thread {
            on_ui_crash(path());
        }
    }));
}

/// Windows' name, version and build, e.g. "Windows 10 Pro 22H2 (build
/// 19045), 64-bit", for the log.
pub fn windows_version() -> String {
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
