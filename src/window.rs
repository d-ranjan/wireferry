//! LANShare's main window at the Win32 level.
//!
//! The window is created hidden and shown by [`show`] once [`center`] has
//! placed it. Closing it only hides it ([`hide_on_close`]): LANShare keeps
//! running in the tray and quits from the tray menu ([`quit`]). The UI
//! toolkit would exit on any close request, so the close is caught first, by
//! subclassing the window.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow, RDW_INTERNALPAINT,
    RDW_INVALIDATE, RedrawWindow,
};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, EnumWindows, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
    GWLP_WNDPROC, GetClassNameW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, ICON_BIG,
    ICON_SMALL, IsIconic, IsWindowVisible, PostMessageW, SM_CXICON, SM_CXSMICON, SW_HIDE,
    SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetForegroundWindow,
    SetWindowPos, ShowWindow, WM_CLOSE, WM_ENDSESSION, WM_SETICON, WNDPROC,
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
/// What [`show`] and [`quit`] do while there is no window yet.
static BEFORE_WINDOW: OnceLock<BeforeWindow> = OnceLock::new();

struct BeforeWindow {
    show: Box<dyn Fn() + Send + Sync>,
    quit: Box<dyn Fn() + Send + Sync>,
}

/// For a UI that creates its window only when it is first shown (the Slint
/// build, started in the tray): what [`show`] and [`quit`] do until
/// [`attach`] has found the window. Both may be called from any thread.
pub fn before_window(
    show: impl Fn() + Send + Sync + 'static,
    quit: impl Fn() + Send + Sync + 'static,
) {
    let _ = BEFORE_WINDOW.set(BeforeWindow {
        show: Box::new(show),
        quit: Box::new(quit),
    });
}

/// Find LANShare's window: this process's top-level window with this title.
/// The other functions here act on it once found.
pub fn attach(title: &str) -> bool {
    let Some(hwnd) = find(title) else {
        return false;
    };
    HWND_MAIN.store(hwnd, Ordering::Relaxed);
    set_icon(hwnd);
    true
}

/// LANShare's icon in the title bar, Alt+Tab and the taskbar button.
fn set_icon(hwnd: HWND) {
    // SAFETY: icons made once for our own window, which keeps using them.
    unsafe {
        for (which, metric, fallback) in [(ICON_SMALL, SM_CXSMICON, 16), (ICON_BIG, SM_CXICON, 32)]
        {
            let icon = crate::tray::make_icon(crate::tray::system_size(metric, fallback));
            if icon != 0 {
                SendMessageW(hwnd, WM_SETICON, which as WPARAM, icon as LPARAM);
            }
        }
    }
}

/// Make closing the window hide it instead; `on_hidden` runs after that.
/// `on_session_end` runs if Windows signs out or shuts down while LANShare
/// is running, since the program then ends without a normal quit.
pub fn hide_on_close(
    on_hidden: impl Fn() + Send + Sync + 'static,
    on_session_end: impl Fn() + Send + Sync + 'static,
) {
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    let _ = ON_HIDDEN.set(Box::new(on_hidden));
    let _ = ON_SESSION_END.set(Box::new(on_session_end));
    // SAFETY: replaces the window procedure of our own window; the previous
    // one is kept and every message we don't handle is passed on to it.
    unsafe {
        let next = set_window_proc(hwnd, subclass as *const () as isize);
        NEXT_PROC.store(next, Ordering::Relaxed);
    }
}

/// Place the window in the middle of its screen's work area (the screen
/// without the taskbar), made smaller if it doesn't fit.
pub fn center() {
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    // SAFETY: plain Win32 queries and a move of our own window.
    unsafe {
        let mut window: RECT = std::mem::zeroed();
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        if GetWindowRect(hwnd, &mut window) == 0 || GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let work = info.rcWork;
        let (area_w, area_h) = (work.right - work.left, work.bottom - work.top);
        let w = (window.right - window.left).min(area_w);
        let h = (window.bottom - window.top).min(area_h);
        SetWindowPos(
            hwnd,
            0,
            work.left + (area_w - w) / 2,
            work.top + (area_h - h) / 2,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Show the window (restoring it if minimized) and bring it to the front.
pub fn show() {
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    if hwnd == 0 {
        if let Some(before) = BEFORE_WINDOW.get() {
            (before.show)();
        }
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

/// Whether someone can see the window: shown, and not minimized.
pub fn is_on_screen() -> bool {
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    // SAFETY: plain Win32 queries on our own window.
    hwnd != 0 && unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 }
}

/// Close the window for real, which ends LANShare.
pub fn quit() {
    log::info!("quitting");
    QUITTING.store(true, Ordering::Relaxed);
    let hwnd = HWND_MAIN.load(Ordering::Relaxed);
    if hwnd != 0 {
        // SAFETY: posting a message to our own window.
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    } else if let Some(before) = BEFORE_WINDOW.get() {
        (before.quit)();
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
            log::info!("Windows is signing out or shutting down");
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
/// title alone could hit an Explorer window showing a folder of that name),
/// or else its window of the toolkit's window class.
fn find(title: &str) -> Option<HWND> {
    struct Search {
        title: Vec<u16>,
        class: Vec<u16>,
        by_title: HWND,
        by_class: HWND,
    }
    unsafe extern "system" fn visit(hwnd: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` points to the Search below, alive during EnumWindows.
        let search = unsafe { &mut *(search as *mut Search) };
        let mut pid = 0;
        let mut text = [0u16; 256];
        let mut class = [0u16; 256];
        // SAFETY: plain Win32 queries on a window handle supplied by EnumWindows.
        let (text_len, class_len) = unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != GetCurrentProcessId() {
                return 1;
            }
            (
                GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32),
                GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32),
            )
        };
        if text[..text_len.max(0) as usize] == search.title[..] {
            search.by_title = hwnd;
            return 0; // stop
        }
        if search.by_class == 0 && class[..class_len.max(0) as usize] == search.class[..] {
            search.by_class = hwnd;
        }
        1
    }
    let mut search = Search {
        title: title.encode_utf16().collect(),
        // winit's window class on Windows.
        class: "Window Class".encode_utf16().collect(),
        by_title: 0,
        by_class: 0,
    };
    // SAFETY: the callback only uses `search`, which outlives the call.
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    [search.by_title, search.by_class]
        .into_iter()
        .find(|&h| h != 0)
}
