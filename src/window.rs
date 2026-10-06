//! LANShare's main window at the Win32 level.
//!
//! Closing the window only hides it: LANShare keeps running in the tray and
//! quits from the tray menu ([`quit`]). The UI toolkit would exit on any
//! close request, so the close is caught first, by subclassing the window.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{RDW_INTERNALPAINT, RDW_INVALIDATE, RedrawWindow};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, EnumWindows, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
    GWLP_WNDPROC, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    PostMessageW, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow, WM_CLOSE,
    WM_ENDSESSION, WNDPROC,
};

/// The main window, once [`attach`] found it.
static HWND_MAIN: AtomicIsize = AtomicIsize::new(0);
/// The window procedure the subclass hands everything else to.
static NEXT_PROC: AtomicIsize = AtomicIsize::new(0);
/// Set by [`quit`]: the next close request really closes.
static QUITTING: AtomicBool = AtomicBool::new(false);
/// Run after closing the window hid it.
static ON_HIDDEN: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
/// Run when Windows is shutting down or the user signs out.
static ON_SESSION_END: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Find LANShare's window (this process's top-level window with this title)
/// and make closing it hide it instead; `on_hidden` runs after that.
/// `on_session_end` runs if Windows signs out or shuts down while LANShare
/// is running, since the program then ends without a normal quit.
pub fn attach(
    title: &str,
    on_hidden: impl Fn() + Send + Sync + 'static,
    on_session_end: impl Fn() + Send + Sync + 'static,
) -> bool {
    let Some(hwnd) = find(title) else {
        return false;
    };
    let _ = ON_HIDDEN.set(Box::new(on_hidden));
    let _ = ON_SESSION_END.set(Box::new(on_session_end));
    HWND_MAIN.store(hwnd, Ordering::Relaxed);
    // SAFETY: replaces the window procedure of our own window; the previous
    // one is kept and every message we don't handle is passed on to it.
    unsafe {
        let next = set_window_proc(hwnd, subclass as *const () as isize);
        NEXT_PROC.store(next, Ordering::Relaxed);
    }
    true
}

/// Show the window (restoring it if minimized) and bring it to the front.
pub fn show() {
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    // SAFETY: plain Win32 calls on our own window.
    unsafe {
        let how = if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindow(hwnd, how);
        SetForegroundWindow(hwnd);
        // A window that was hidden may have skipped frames; draw one now.
        RedrawWindow(
            hwnd,
            std::ptr::null(),
            0,
            RDW_INVALIDATE | RDW_INTERNALPAINT,
        );
    }
}

/// Hide the window and its taskbar button.
pub fn hide() {
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    if hwnd != 0 {
        // SAFETY: plain Win32 call on our own window.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

/// Whether the window is shown (minimized counts as shown).
pub fn is_visible() -> bool {
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    // SAFETY: plain Win32 query on our own window.
    hwnd != 0 && unsafe { IsWindowVisible(hwnd) } != 0
}

/// Close the window for real, which ends LANShare.
pub fn quit() {
    QUITTING.store(true, Ordering::Relaxed);
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    if hwnd != 0 {
        // SAFETY: posting a message to our own window.
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
}

/// Flash the taskbar button until the window is focused.
pub fn flash() {
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    if hwnd == 0 || !is_visible() {
        return;
    }
    let info = FLASHWINFO {
        cbSize: size_of::<FLASHWINFO>() as u32,
        hwnd,
        dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
        uCount: 0,
        dwTimeout: 0,
    };
    // SAFETY: plain Win32 call on our own window.
    unsafe { FlashWindowEx(&info) };
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE if !QUITTING.load(Ordering::Relaxed) => {
            // SAFETY: plain Win32 call on the window this procedure belongs to.
            unsafe { ShowWindow(hwnd, SW_HIDE) };
            if let Some(f) = ON_HIDDEN.get() {
                f();
            }
            return 0;
        }
        WM_ENDSESSION if wparam != 0 => {
            if let Some(f) = ON_SESSION_END.get() {
                f();
            }
        }
        _ => {}
    }
    // SAFETY: NEXT_PROC holds the window procedure that `attach` replaced.
    unsafe {
        let next: WNDPROC = std::mem::transmute(NEXT_PROC.load(Ordering::Relaxed));
        CallWindowProcW(next, hwnd, msg, wparam, lparam)
    }
}

#[cfg(target_pointer_width = "64")]
unsafe fn set_window_proc(hwnd: HWND, proc_: isize) -> isize {
    // SAFETY: the caller passes a valid window and window procedure.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(hwnd, GWLP_WNDPROC, proc_)
    }
}

#[cfg(target_pointer_width = "32")]
unsafe fn set_window_proc(hwnd: HWND, proc_: isize) -> isize {
    // SAFETY: the caller passes a valid window and window procedure.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongW(
            hwnd,
            GWLP_WNDPROC,
            proc_ as i32,
        ) as isize
    }
}

/// This process's top-level window with exactly this title (matching on the
/// title alone could hit an Explorer window showing a folder of that name).
fn find(title: &str) -> Option<HWND> {
    struct Search {
        title: Vec<u16>,
        found: HWND,
    }
    unsafe extern "system" fn visit(hwnd: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` points to the Search below, alive during EnumWindows.
        let search = unsafe { &mut *(search as *mut Search) };
        let mut pid = 0;
        let mut buf = [0u16; 256];
        // SAFETY: plain Win32 queries on a window handle supplied by EnumWindows.
        let len = unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != GetCurrentProcessId() {
                return 1;
            }
            GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32)
        };
        if buf[..len.max(0) as usize] == search.title[..] {
            search.found = hwnd;
            return 0; // stop
        }
        1
    }
    let mut search = Search {
        title: title.encode_utf16().collect(),
        found: 0,
    };
    // SAFETY: the callback only uses `search`, which outlives the call.
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    (search.found != 0).then_some(search.found)
}
