#[cfg(windows)]
use std::collections::VecDeque;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(windows)]
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
#[cfg(windows)]
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent};

#[cfg(windows)]
const READONLY: u32 = 0x1;
#[cfg(windows)]
const REPARSE_POINT: u32 = 0x400;
/// `ERROR_SHARING_VIOLATION` and `ERROR_ACCESS_DENIED`: another program has the file open.
#[cfg(windows)]
const SHARING_VIOLATION: i32 = 32;
#[cfg(windows)]
const ACCESS_DENIED: i32 = 5;

/// Milliseconds since 1970.
pub fn mtime_ms(meta: &Metadata) -> i64 {
    meta.modified().map_or(0, to_ms)
}

pub fn to_ms(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(e) => -(e.duration().as_millis() as i64),
    }
}

pub fn from_ms(ms: i64) -> SystemTime {
    if ms >= 0 {
        UNIX_EPOCH + Duration::from_millis(ms as u64)
    } else {
        UNIX_EPOCH - Duration::from_millis(ms.unsigned_abs())
    }
}

pub fn now_ms() -> i64 {
    to_ms(SystemTime::now())
}

#[cfg(windows)]
pub fn is_reparse_point(meta: &Metadata) -> bool {
    meta.file_attributes() & REPARSE_POINT != 0
}

/// A link: of a `symlink_metadata`, which doesn't follow it.
#[cfg(unix)]
pub fn is_reparse_point(meta: &Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// BLAKE3, as hex.
pub fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

#[cfg(windows)]
pub fn is_locked(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(SHARING_VIOLATION) | Some(ACCESS_DENIED)
    )
}

/// It may be held back by the program still writing it.
pub fn can_read(path: &Path) -> bool {
    File::open(path).is_ok()
}

/// Linux doesn't stop other programs from reading a file that is open.
#[cfg(unix)]
pub fn is_locked(_: &io::Error) -> bool {
    false
}

/// It can't be opened without letting others write to it. That is how an
/// Office document being edited looks, and it tells one left behind by a
/// crashed Office from one really open.
#[cfg(windows)]
pub fn is_being_edited(path: &Path) -> bool {
    match OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
    {
        Ok(_) => false,
        Err(e) => is_locked(&e),
    }
}

/// Linux doesn't lock open files, so it can't tell: the office program's
/// file next to it is taken at its word.
#[cfg(unix)]
pub fn is_being_edited(_: &Path) -> bool {
    true
}

#[cfg(windows)]
pub fn is_readonly(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.file_attributes() & READONLY != 0)
}

#[cfg(unix)]
pub fn is_readonly(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.permissions().readonly())
}

pub fn set_readonly(path: &Path, readonly: bool) -> io::Result<()> {
    let mut perms = fs::metadata(path)?.permissions();
    if perms.readonly() != readonly {
        perms.set_readonly(readonly);
        fs::set_permissions(path, perms)?;
    }
    Ok(())
}

pub fn set_mtime(path: &Path, ms: i64) -> io::Result<()> {
    let file = OpenOptions::new().write(true).open(path)?;
    file.set_modified(from_ms(ms))
}

/// Names starting with a dot are hidden already.
#[cfg(unix)]
pub fn hide(_: &Path) {}

#[cfg(windows)]
pub fn hide(path: &Path) {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is a NUL-terminated path that lives through the call.
    unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
}

/// One `ReadDirectoryChangesW` request: its own buffer and OVERLAPPED.
#[cfg(windows)]
struct Request {
    overlapped: Box<OVERLAPPED>,
    buffer: Box<[u32]>,
    armed: bool,
}

// SAFETY: a request is only touched by the one thread that waits on it (it is
// armed on the starting thread first, and then handed over for good).
#[cfg(windows)]
unsafe impl Send for Request {}

#[cfg(windows)]
const BUFFER_UNITS: usize = 16 * 1024;
#[cfg(windows)]
const NOTIFY_FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
    | FILE_NOTIFY_CHANGE_DIR_NAME
    | FILE_NOTIFY_CHANGE_SIZE
    | FILE_NOTIFY_CHANGE_LAST_WRITE
    | FILE_NOTIFY_CHANGE_ATTRIBUTES;

#[cfg(windows)]
impl Request {
    fn new() -> io::Result<Request> {
        // SAFETY: a manual-reset event with no name or security attributes.
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OVERLAPPED is plain data; all zeroes is its idle state.
        let mut overlapped: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
        overlapped.hEvent = event;
        Ok(Request {
            overlapped,
            buffer: vec![0u32; BUFFER_UNITS].into_boxed_slice(),
            armed: false,
        })
    }

    fn arm(&mut self, dir: isize) -> bool {
        let event = self.overlapped.hEvent;
        // SAFETY: the OVERLAPPED and the buffer are boxed, so they keep their
        // addresses, and they outlive the request: `finish` waits for it.
        unsafe {
            *self.overlapped = std::mem::zeroed();
            self.overlapped.hEvent = event;
            ResetEvent(event);
            self.armed = ReadDirectoryChangesW(
                dir,
                self.buffer.as_mut_ptr().cast(),
                (self.buffer.len() * 4) as u32,
                1,
                NOTIFY_FILTER,
                std::ptr::null_mut(),
                &mut *self.overlapped,
                None,
            ) != 0;
        }
        self.armed
    }

    /// Wait until the request completes: the bytes written, or `None` when
    /// it failed (cancelled, or the folder is gone).
    fn wait(&mut self, dir: isize) -> Option<usize> {
        let mut bytes = 0u32;
        // SAFETY: waits for this request's own OVERLAPPED.
        let ok = unsafe { GetOverlappedResult(dir, &*self.overlapped, &mut bytes, 1) };
        self.armed = false;
        (ok != 0).then_some(bytes as usize)
    }

    fn paths(&self, bytes: usize) -> Vec<String> {
        let mut out = Vec::new();
        // SAFETY: Windows filled `bytes` bytes of the buffer with
        // FILE_NOTIFY_INFORMATION records chained by NextEntryOffset.
        unsafe {
            parse(
                self.buffer.as_ptr().cast(),
                bytes.min(self.buffer.len() * 4),
                &mut |p| out.push(p),
            )
        };
        out
    }

    /// Wait for a request that may still be pending (it was cancelled),
    /// then release its event.
    fn finish(mut self, dir: isize) {
        if self.armed {
            self.wait(dir);
        }
        // SAFETY: the event was created in `new` and is closed once, here.
        unsafe { CloseHandle(self.overlapped.hEvent) };
    }
}

/// Reports the relative path of everything that changes (`""`: events were
/// lost, look at everything). Stops when dropped.
///
/// Windows only reports changes to a pending request, so two are always
/// pending: while one is read, the other collects, and no change falls in a
/// gap even when the watcher thread is held up.
#[cfg(windows)]
pub struct Watcher {
    /// The directory handle, or 0 once the thread has closed it.
    handle: Arc<Mutex<isize>>,
    stop: Arc<AtomicBool>,
}

#[cfg(windows)]
impl Watcher {
    /// Changes made after this returns are reported.
    pub fn start(root: &Path, on_change: impl Fn(String) + Send + 'static) -> io::Result<Watcher> {
        use std::os::windows::ffi::OsStrExt;

        let wide: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `wide` is a NUL-terminated path; the handle is closed by the thread below.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                0,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut queue = VecDeque::new();
        for _ in 0..2 {
            let mut request = match Request::new() {
                Ok(r) => r,
                Err(e) => {
                    // SAFETY: the handle was opened above.
                    unsafe { CloseHandle(handle) };
                    return Err(e);
                }
            };
            if !request.arm(handle) {
                let e = io::Error::last_os_error();
                // SAFETY: the handle was opened above.
                unsafe { CloseHandle(handle) };
                return Err(e);
            }
            queue.push_back(request);
        }
        let handle_cell = Arc::new(Mutex::new(handle));
        let stop = Arc::new(AtomicBool::new(false));
        let (cell, flag) = (handle_cell.clone(), stop.clone());
        // What the caller does with a change (taking locks...) must never hold
        // up the thread that reads them, so it happens on another thread.
        let (events, pending) = std::sync::mpsc::channel::<String>();
        std::thread::Builder::new()
            .name("cowork-watch-events".into())
            .spawn(move || {
                while let Ok(rel) = pending.recv() {
                    on_change(rel);
                }
            })?;
        std::thread::Builder::new()
            .name("cowork-watch".into())
            .spawn(move || {
                let mut failures = 0u32;
                while !flag.load(Ordering::Relaxed) {
                    let Some(mut request) = queue.pop_front() else {
                        break;
                    };
                    if !request.armed && !request.arm(handle) {
                        // The folder went away: look again in a moment.
                        let _ = events.send(String::new());
                        std::thread::sleep(Duration::from_secs(1));
                        queue.push_front(request);
                        continue;
                    }
                    let result = request.wait(handle);
                    if flag.load(Ordering::Relaxed) {
                        queue.push_back(request);
                        break;
                    }
                    let changes = match result {
                        // More changes than the buffer holds, or a failure.
                        Some(0) | None => vec![String::new()],
                        Some(bytes) => request.paths(bytes),
                    };
                    failures = if result.is_none() { failures + 1 } else { 0 };
                    // Pending again before anything else, so there are two again.
                    request.arm(handle);
                    queue.push_back(request);
                    if failures >= 5 {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    for rel in changes {
                        let _ = events.send(rel);
                    }
                }
                // Under the lock, so a cancel in `drop` never hits a handle
                // that is closed (and perhaps reused).
                let mut held = cell.lock().unwrap_or_else(|e| e.into_inner());
                // SAFETY: cancels what is pending, so the requests can be finished.
                unsafe { CancelIoEx(handle, std::ptr::null()) };
                for request in queue {
                    request.finish(handle);
                }
                *held = 0;
                // SAFETY: the handle was opened in `start` and is closed once, here.
                unsafe { CloseHandle(handle) };
            })?;
        Ok(Watcher {
            handle: handle_cell,
            stop,
        })
    }
}

/// Walk the FILE_NOTIFY_INFORMATION records in `buf[..len]`.
///
/// # Safety
/// `buf` must point at `len` bytes of records as filled by `ReadDirectoryChangesW`.
#[cfg(windows)]
unsafe fn parse(buf: *const u8, len: usize, on_change: &mut impl FnMut(String)) {
    let mut offset = 0usize;
    loop {
        if offset + 12 > len {
            return;
        }
        // SAFETY: the record header (3 u32) lies inside the buffer.
        let (next, name_len) = unsafe {
            let head = buf.add(offset).cast::<u32>();
            (head.read_unaligned(), head.add(2).read_unaligned() as usize)
        };
        if offset + 12 + name_len > len {
            return;
        }
        // SAFETY: the name's `name_len` bytes lie inside the buffer.
        let name = unsafe {
            let units =
                std::slice::from_raw_parts(buf.add(offset + 12).cast::<u16>(), name_len / 2);
            String::from_utf16_lossy(units)
        };
        on_change(name.replace('\\', "/"));
        if next == 0 {
            return;
        }
        offset += next as usize;
    }
}

#[cfg(windows)]
impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let held = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        if *held != 0 {
            // SAFETY: the handle is still open (the thread closes it under
            // this lock); this wakes the thread's wait.
            unsafe { CancelIoEx(*held, std::ptr::null()) };
        }
    }
}

/// Reports the relative path of everything that changes (`""`: events were
/// lost, look at everything). Stops when dropped.
///
/// inotify watches one folder at a time, so every folder gets a watch of its
/// own, added as folders appear; what a new folder already holds is reported
/// too, since it may have been filled before its watch existed. When the
/// system's limit on watches is reached, some folders go unwatched: it says
/// `""` every minute then, so the whole folder is looked at.
#[cfg(target_os = "linux")]
pub struct Watcher {
    stop: Arc<AtomicBool>,
}

#[cfg(target_os = "linux")]
impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(target_os = "linux")]
impl Watcher {
    /// Changes made after this returns are reported.
    pub fn start(root: &Path, on_change: impl Fn(String) + Send + 'static) -> io::Result<Watcher> {
        let mut tree = inotify::Tree::new(root)?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        // As on Windows: what the caller does with a change never holds up
        // the thread that reads them.
        let (events, pending) = std::sync::mpsc::channel::<String>();
        std::thread::Builder::new()
            .name("cowork-watch-events".into())
            .spawn(move || {
                while let Ok(rel) = pending.recv() {
                    on_change(rel);
                }
            })?;
        std::thread::Builder::new()
            .name("cowork-watch".into())
            .spawn(move || {
                let mut buf = Box::new(inotify::Buffer([0; 64 * 1024]));
                let mut last_full = std::time::Instant::now();
                let mut send = |rel: String| {
                    let _ = events.send(rel);
                };
                while !flag.load(Ordering::Relaxed) {
                    if tree.wait(Duration::from_millis(250)) && !tree.read(&mut buf.0, &mut send) {
                        // The descriptor failed: look at everything now and then.
                        send(String::new());
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    if tree.incomplete && last_full.elapsed() > Duration::from_secs(60) {
                        last_full = std::time::Instant::now();
                        send(String::new());
                    }
                }
            })?;
        Ok(Watcher { stop })
    }
}

#[cfg(target_os = "linux")]
mod inotify {
    use std::collections::HashMap;
    use std::ffi::{CString, OsStr};
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use walkdir::WalkDir;

    use crate::cowork::paths::{self, META_DIR};

    const MASK: u32 = libc::IN_CREATE
        | libc::IN_DELETE
        | libc::IN_MODIFY
        | libc::IN_CLOSE_WRITE
        | libc::IN_MOVED_FROM
        | libc::IN_MOVED_TO
        | libc::IN_ATTRIB
        | libc::IN_DELETE_SELF
        | libc::IN_ONLYDIR
        | libc::IN_DONT_FOLLOW
        | libc::IN_EXCL_UNLINK;

    /// inotify_event records start on 4-byte boundaries.
    #[repr(align(8))]
    pub struct Buffer(pub [u8; 64 * 1024]);

    /// The watches of one shared folder.
    pub struct Tree {
        fd: i32,
        root: PathBuf,
        /// Watch → folder, relative (`""`: the shared folder).
        dirs: HashMap<i32, String>,
        /// Some folders have no watch: the system's limit was reached.
        pub incomplete: bool,
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            // SAFETY: the descriptor was opened in `new` and is closed once, here.
            unsafe { libc::close(self.fd) };
        }
    }

    impl Tree {
        pub fn new(root: &Path) -> io::Result<Tree> {
            // SAFETY: no pointers; a new descriptor or -1.
            let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut tree = Tree {
                fd,
                root: root.to_path_buf(),
                dirs: HashMap::new(),
                incomplete: false,
            };
            tree.add("")?;
            tree.add_below("", &mut |_| {});
            Ok(tree)
        }

        fn add(&mut self, rel: &str) -> io::Result<()> {
            let path = if rel.is_empty() {
                self.root.clone()
            } else {
                self.root.join(rel)
            };
            let c = CString::new(path.as_os_str().as_bytes())
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
            // SAFETY: `c` is a NUL-terminated path that lives through the call.
            let wd = unsafe { libc::inotify_add_watch(self.fd, c.as_ptr(), MASK) };
            if wd < 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(libc::ENOSPC) && !self.incomplete {
                    self.incomplete = true;
                    log::warn!(
                        "co-work: the system's limit on watched folders is reached; \
                         shared folders are looked at every minute (fs.inotify.max_user_watches)"
                    );
                }
                return Err(e);
            }
            // The same folder seen again (moved) keeps its watch.
            self.dirs.insert(wd, rel.to_string());
            Ok(())
        }

        /// Watches every folder below `rel`, and reports all that is in it.
        fn add_below(&mut self, rel: &str, report: &mut impl FnMut(String)) {
            let base = if rel.is_empty() {
                self.root.clone()
            } else {
                self.root.join(rel)
            };
            let root = self.root.clone();
            let walker = WalkDir::new(&base)
                .min_depth(1)
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| !is_meta(&root, e.path()));
            for entry in walker.flatten() {
                let Some(sub) = paths::relative(&self.root, entry.path()) else {
                    continue;
                };
                if entry.file_type().is_dir() {
                    let _ = self.add(&sub);
                }
                report(sub);
            }
        }

        /// A folder was moved away or deleted: its watches and those below.
        fn forget(&mut self, rel: &str) {
            let below = format!("{rel}/");
            let gone: Vec<i32> = self
                .dirs
                .iter()
                .filter(|(_, r)| *r == rel || r.starts_with(&below))
                .map(|(wd, _)| *wd)
                .collect();
            for wd in gone {
                self.dirs.remove(&wd);
                // SAFETY: a watch of this descriptor; a stale one only fails.
                unsafe { libc::inotify_rm_watch(self.fd, wd) };
            }
        }

        /// Whether events are waiting, after at most `timeout`.
        pub fn wait(&self, timeout: Duration) -> bool {
            let mut pfd = libc::pollfd {
                fd: self.fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one pollfd that lives through the call.
            unsafe { libc::poll(&mut pfd, 1, timeout.as_millis() as i32) > 0 }
        }

        /// Reads everything waiting; `false` when the descriptor failed.
        pub fn read(&mut self, buf: &mut [u8], report: &mut impl FnMut(String)) -> bool {
            loop {
                // SAFETY: reads at most `buf.len()` bytes into `buf`.
                let n = unsafe { libc::read(self.fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n < 0 {
                    let e = io::Error::last_os_error();
                    return matches!(e.raw_os_error(), Some(libc::EAGAIN) | Some(libc::EINTR));
                }
                if n == 0 {
                    return true;
                }
                self.handle(&buf[..n as usize], report);
            }
        }

        fn handle(&mut self, data: &[u8], report: &mut impl FnMut(String)) {
            const HEAD: usize = std::mem::size_of::<libc::inotify_event>();
            let mut offset = 0;
            while offset + HEAD <= data.len() {
                // SAFETY: a whole header lies inside `data`.
                let event: libc::inotify_event =
                    unsafe { std::ptr::read_unaligned(data.as_ptr().add(offset).cast()) };
                let name_end = (offset + HEAD + event.len as usize).min(data.len());
                let raw = &data[offset + HEAD..name_end];
                offset = name_end;
                let name = raw.split(|&b| b == 0).next().unwrap_or_default();
                self.event(event.wd, event.mask, name, report);
            }
        }

        fn event(&mut self, wd: i32, mask: u32, name: &[u8], report: &mut impl FnMut(String)) {
            if mask & libc::IN_Q_OVERFLOW != 0 {
                report(String::new());
                return;
            }
            if mask & libc::IN_IGNORED != 0 {
                if self.dirs.remove(&wd).is_some_and(|r| r.is_empty()) {
                    // The shared folder itself went away.
                    report(String::new());
                }
                return;
            }
            let Some(dir) = self.dirs.get(&wd).cloned() else {
                return;
            };
            if name.is_empty() {
                // About the folder itself: its parent reports it.
                if dir.is_empty() {
                    report(String::new());
                }
                return;
            }
            let name = OsStr::from_bytes(name).to_string_lossy();
            let rel = if dir.is_empty() {
                name.into_owned()
            } else {
                format!("{dir}/{name}")
            };
            if dir.is_empty() && rel.eq_ignore_ascii_case(META_DIR) {
                return;
            }
            if mask & libc::IN_ISDIR != 0 {
                if mask & (libc::IN_MOVED_FROM | libc::IN_DELETE) != 0 {
                    self.forget(&rel);
                } else if mask & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0
                    && self.add(&rel).is_ok()
                {
                    self.add_below(&rel, report);
                }
            }
            report(rel);
        }
    }

    /// WireFerry's own folder at the top: nothing in it is shared.
    fn is_meta(root: &Path, path: &Path) -> bool {
        path.parent() == Some(root)
            && path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(META_DIR))
    }
}

/// Reports the relative path of everything that changes (`""`: events were
/// lost, look at everything). Stops when dropped.
///
/// FSEvents watches the whole tree with one stream. It names a folder moved
/// in, or made with things already in it, but not what it holds, so that is
/// reported too, as on Linux.
#[cfg(target_os = "macos")]
pub struct Watcher {
    stop: Arc<AtomicBool>,
}

#[cfg(target_os = "macos")]
impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(target_os = "macos")]
impl Watcher {
    /// Changes made after this returns are reported.
    pub fn start(root: &Path, on_change: impl Fn(String) + Send + 'static) -> io::Result<Watcher> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        // As on Windows: what the caller does with a change never holds up
        // the thread that reads them.
        let (events, pending) = std::sync::mpsc::channel::<String>();
        std::thread::Builder::new()
            .name("cowork-watch-events".into())
            .spawn(move || {
                while let Ok(rel) = pending.recv() {
                    on_change(rel);
                }
            })?;
        let (ready, started) = std::sync::mpsc::sync_channel::<io::Result<()>>(1);
        let root = root.to_path_buf();
        std::thread::Builder::new()
            .name("cowork-watch".into())
            .spawn(move || fsevents::run(root, events, flag, ready))?;
        started
            .recv()
            .unwrap_or_else(|_| Err(io::Error::other("the watcher ended")))?;
        Ok(Watcher { stop })
    }
}

#[cfg(target_os = "macos")]
mod fsevents {
    use std::ffi::{CStr, OsStr, c_char, c_void};
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Sender, SyncSender};

    use walkdir::WalkDir;

    use crate::cowork::paths::{self, META_DIR};

    type CfRef = *const c_void;
    type StreamRef = *mut c_void;
    type Callback =
        extern "C" fn(StreamRef, *mut c_void, usize, *mut c_void, *const u32, *const u64);

    #[repr(C)]
    struct Context {
        version: isize,
        info: *mut c_void,
        retain: *const c_void,
        release: *const c_void,
        copy_description: *const c_void,
    }

    const SINCE_NOW: u64 = u64::MAX;
    const UTF8: u32 = 0x0800_0100;
    // FSEventStreamCreateFlags
    const NO_DEFER: u32 = 0x02;
    const WATCH_ROOT: u32 = 0x04;
    const FILE_EVENTS: u32 = 0x10;
    // FSEventStreamEventFlags
    const MUST_SCAN_SUBDIRS: u32 = 0x01;
    const USER_DROPPED: u32 = 0x02;
    const KERNEL_DROPPED: u32 = 0x04;
    const ROOT_CHANGED: u32 = 0x20;
    const ITEM_CREATED: u32 = 0x100;
    const ITEM_RENAMED: u32 = 0x800;
    const ITEM_IS_DIR: u32 = 0x2_0000;

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn FSEventStreamCreate(
            allocator: CfRef,
            callback: Callback,
            context: *const Context,
            paths: CfRef,
            since: u64,
            latency: f64,
            flags: u32,
        ) -> StreamRef;
        fn FSEventStreamScheduleWithRunLoop(stream: StreamRef, run_loop: CfRef, mode: CfRef);
        fn FSEventStreamStart(stream: StreamRef) -> u8;
        fn FSEventStreamStop(stream: StreamRef);
        fn FSEventStreamInvalidate(stream: StreamRef);
        fn FSEventStreamRelease(stream: StreamRef);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: CfRef;
        static kCFTypeArrayCallBacks: c_void;
        fn CFRunLoopGetCurrent() -> CfRef;
        fn CFRunLoopRunInMode(mode: CfRef, seconds: f64, return_after_source: u8) -> i32;
        fn CFStringCreateWithBytes(
            allocator: CfRef,
            bytes: *const u8,
            len: isize,
            encoding: u32,
            external: u8,
        ) -> CfRef;
        fn CFArrayCreate(
            allocator: CfRef,
            values: *const CfRef,
            count: isize,
            callbacks: *const c_void,
        ) -> CfRef;
        fn CFRelease(cf: CfRef);
    }

    /// What the callback needs; lives on the watch thread.
    struct State {
        /// As FSEvents writes paths: with links resolved (`/private/var/…`).
        real: PathBuf,
        root: PathBuf,
        events: Sender<String>,
    }

    impl State {
        fn relative(&self, path: &Path) -> Option<String> {
            paths::relative(&self.real, path).or_else(|| paths::relative(&self.root, path))
        }

        fn event(&self, path: &Path, flags: u32) {
            if flags & (MUST_SCAN_SUBDIRS | USER_DROPPED | KERNEL_DROPPED | ROOT_CHANGED) != 0 {
                let _ = self.events.send(String::new());
                return;
            }
            let Some(rel) = self.relative(path) else {
                return;
            };
            let top = rel.split('/').next().unwrap_or_default();
            if top.eq_ignore_ascii_case(META_DIR) {
                return;
            }
            // A folder made or moved in: what it already holds too.
            if flags & ITEM_IS_DIR != 0
                && flags & (ITEM_CREATED | ITEM_RENAMED) != 0
                && path.is_dir()
            {
                for entry in WalkDir::new(path)
                    .min_depth(1)
                    .follow_links(false)
                    .into_iter()
                    .flatten()
                {
                    if let Some(sub) = self.relative(entry.path()) {
                        let _ = self.events.send(sub);
                    }
                }
            }
            let _ = self.events.send(rel);
        }
    }

    extern "C" fn callback(
        _stream: StreamRef,
        info: *mut c_void,
        count: usize,
        paths: *mut c_void,
        flags: *const u32,
        _ids: *const u64,
    ) {
        // SAFETY: `info` is the `State` that `run` keeps alive while the
        // stream exists; without kFSEventStreamCreateFlagUseCFTypes `paths`
        // is an array of `count` C strings, and `flags` has `count` entries.
        let (state, paths, flags) = unsafe {
            (
                &*(info as *const State),
                std::slice::from_raw_parts(paths as *const *const c_char, count),
                std::slice::from_raw_parts(flags, count),
            )
        };
        for (&path, &flag) in paths.iter().zip(flags) {
            // SAFETY: each is a NUL-terminated string that lives through the call.
            let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
            let path = Path::new(OsStr::from_bytes(bytes));
            state.event(trim_slash(path), flag);
        }
    }

    /// Folders' events may end in `/`.
    fn trim_slash(path: &Path) -> &Path {
        match path.as_os_str().as_bytes().strip_suffix(b"/") {
            Some(b) if !b.is_empty() => Path::new(OsStr::from_bytes(b)),
            _ => path,
        }
    }

    /// Watches `root` until `stop`; says on `ready` whether it started.
    pub fn run(
        root: PathBuf,
        events: Sender<String>,
        stop: Arc<AtomicBool>,
        ready: SyncSender<io::Result<()>>,
    ) {
        let real = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let state = Box::new(State {
            real: real.clone(),
            root,
            events,
        });
        let bytes = real.as_os_str().as_bytes();
        let context = Context {
            version: 0,
            info: &*state as *const State as *mut c_void,
            retain: std::ptr::null(),
            release: std::ptr::null(),
            copy_description: std::ptr::null(),
        };
        // SAFETY: CoreFoundation objects made here are released here; the
        // stream copies the context, whose `info` (`state`) outlives the
        // stream; everything runs on this thread's run loop.
        unsafe {
            let path = CFStringCreateWithBytes(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                UTF8,
                0,
            );
            if path.is_null() {
                let _ = ready.send(Err(io::Error::other("the folder's name isn't UTF-8")));
                return;
            }
            let list = CFArrayCreate(
                std::ptr::null(),
                &path,
                1,
                &kCFTypeArrayCallBacks as *const c_void,
            );
            CFRelease(path);
            let stream = FSEventStreamCreate(
                std::ptr::null(),
                callback,
                &context,
                list,
                SINCE_NOW,
                0.05,
                NO_DEFER | WATCH_ROOT | FILE_EVENTS,
            );
            CFRelease(list);
            if stream.is_null() {
                let _ = ready.send(Err(io::Error::other("FSEvents refused the folder")));
                return;
            }
            FSEventStreamScheduleWithRunLoop(stream, CFRunLoopGetCurrent(), kCFRunLoopDefaultMode);
            if FSEventStreamStart(stream) == 0 {
                FSEventStreamInvalidate(stream);
                FSEventStreamRelease(stream);
                let _ = ready.send(Err(io::Error::other("FSEvents didn't start")));
                return;
            }
            let _ = ready.send(Ok(()));
            while !stop.load(Ordering::Relaxed) {
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.25, 0);
            }
            FSEventStreamStop(stream);
            FSEventStreamInvalidate(stream);
            FSEventStreamRelease(stream);
        }
        drop(state);
    }
}

/// Temporary files for incoming data.
pub fn incoming_dir(root: &Path) -> PathBuf {
    root.join(super::paths::META_DIR).join("incoming")
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Instant;

    use super::*;

    #[test]
    fn hashes_match_blake3_and_times_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        fs::write(&f, b"hello").unwrap();
        assert_eq!(
            hash_file(&f).unwrap(),
            blake3::hash(b"hello").to_hex().to_string()
        );
        set_mtime(&f, 1_700_000_000_123).unwrap();
        assert_eq!(mtime_ms(&fs::metadata(&f).unwrap()), 1_700_000_000_123);
        assert_eq!(from_ms(-5000), UNIX_EPOCH - Duration::from_secs(5));
    }

    #[cfg(windows)]
    #[test]
    fn readonly_marks_and_open_files_are_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        fs::write(&f, b"x").unwrap();
        assert!(!is_readonly(&f));
        set_readonly(&f, true).unwrap();
        assert!(is_readonly(&f));
        set_readonly(&f, false).unwrap();

        assert!(!is_being_edited(&f));
        // Open for writing the way an editor does: others may read, not write.
        let _editor = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ)
            .open(&f)
            .unwrap();
        assert!(is_being_edited(&f));
        assert!(can_read(&f));
        // Replacing a file somebody has open fails with a "locked" error.
        let other = dir.path().join("b.txt");
        fs::write(&other, b"y").unwrap();
        let err = fs::rename(&other, &f).unwrap_err();
        assert!(is_locked(&err), "{err:?}");
    }

    #[test]
    fn watcher_reports_changes_with_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = seen.clone();
        let watcher = Watcher::start(dir.path(), move |p| sink.lock().unwrap().push(p)).unwrap();
        fs::write(dir.path().join("sub").join("new.txt"), b"1").unwrap();
        let start = Instant::now();
        while !seen.lock().unwrap().iter().any(|p| p == "sub/new.txt") {
            assert!(start.elapsed() < Duration::from_secs(10), "no event");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(watcher);
    }

    /// Folders made or moved in after the start are watched too, and what
    /// they already hold is reported. (Windows reports a moved-in folder by
    /// its name only; the folder worker looks inside it.)
    #[cfg(unix)]
    #[test]
    fn watcher_follows_new_and_moved_folders() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = seen.clone();
        let watcher = Watcher::start(dir.path(), move |p| sink.lock().unwrap().push(p)).unwrap();
        let wait_for = |want: &str| {
            let start = Instant::now();
            while !seen.lock().unwrap().iter().any(|p| p == want) {
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "no event for {want}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        fs::create_dir_all(dir.path().join("a").join("b")).unwrap();
        fs::write(dir.path().join("a").join("b").join("c.txt"), b"1").unwrap();
        wait_for("a/b/c.txt");
        // Changes inside the new folder later on.
        fs::write(dir.path().join("a").join("b").join("d.txt"), b"2").unwrap();
        wait_for("a/b/d.txt");
        // A folder with files moved in from outside.
        fs::create_dir(outside.path().join("m")).unwrap();
        fs::write(outside.path().join("m").join("e.txt"), b"3").unwrap();
        fs::rename(outside.path().join("m"), dir.path().join("m")).unwrap();
        wait_for("m/e.txt");
        fs::write(dir.path().join("m").join("f.txt"), b"4").unwrap();
        wait_for("m/f.txt");
        // A folder renamed inside: changes are reported under its new name.
        fs::rename(dir.path().join("a"), dir.path().join("z")).unwrap();
        wait_for("z");
        fs::write(dir.path().join("z").join("b").join("g.txt"), b"5").unwrap();
        wait_for("z/b/g.txt");
        // WireFerry's own folder isn't reported.
        fs::create_dir(dir.path().join(crate::cowork::paths::META_DIR)).unwrap();
        fs::write(
            dir.path().join(crate::cowork::paths::META_DIR).join("x"),
            b"6",
        )
        .unwrap();
        fs::write(dir.path().join("last.txt"), b"7").unwrap();
        wait_for("last.txt");
        assert!(
            !seen
                .lock()
                .unwrap()
                .iter()
                .any(|p| p.starts_with(crate::cowork::paths::META_DIR)),
            "{:?}",
            seen.lock().unwrap()
        );
        drop(watcher);
    }
}
