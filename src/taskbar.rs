//! The taskbar button of LANShare's window.

/// Flash LANShare's taskbar button until the window is focused.
pub fn flash() {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
        GetWindowThreadProcessId, IsWindowVisible,
    };

    // Our own top-level window (matching by title could hit e.g. an Explorer
    // window showing a folder that is also called "LANShare").
    unsafe extern "system" fn own_window(hwnd: HWND, found: LPARAM) -> BOOL {
        let mut pid = 0;
        // SAFETY: plain Win32 queries on a window handle supplied by EnumWindows.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == GetCurrentProcessId() && IsWindowVisible(hwnd) != 0 {
                *(found as *mut HWND) = hwnd;
                return 0; // stop enumerating
            }
        }
        1
    }

    let mut hwnd: HWND = 0;
    // SAFETY: the callback only writes through the pointer to `hwnd`, which outlives the call.
    unsafe {
        EnumWindows(Some(own_window), &mut hwnd as *mut HWND as LPARAM);
        if hwnd != 0 {
            let info = FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd,
                dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
                uCount: 0,
                dwTimeout: 0,
            };
            FlashWindowEx(&info);
        }
    }
}
