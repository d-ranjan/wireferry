//! One LANShare per profile. A second start doesn't open another window: it
//! asks the running LANShare to show its own, then exits.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW,
};

use crate::tray;

/// Become the running LANShare for this profile. `false` if one already runs.
/// The claim lasts until the process ends.
pub fn claim(profile: Option<&str>) -> bool {
    let name = match profile {
        Some(p) => format!("Local\\LANShare.{p}"),
        None => "Local\\LANShare".to_string(),
    };
    let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: creates (or opens) a named mutex. Its handle is deliberately
    // never closed, so the name stays taken while LANShare runs.
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        handle != 0 && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Ask the running LANShare to show its window. It may still be starting,
/// so its tray window is looked for during a few seconds.
pub fn show_running(profile: Option<&str>) -> bool {
    let class = wide(&tray::class_name(profile));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        // SAFETY: plain Win32 calls; the class name outlives them.
        unsafe {
            let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
            if hwnd != 0 {
                // We were just started by the user, so we may hand the
                // right to come to the front over to the running LANShare.
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                AllowSetForegroundWindow(pid);
                return PostMessageW(hwnd, tray::WM_SHOW, 0, 0) != 0;
            }
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
