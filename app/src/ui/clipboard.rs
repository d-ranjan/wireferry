use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

/// Unicode text, as the clipboard calls it.
const CF_UNICODETEXT: u32 = 13;

pub fn set_text(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    // SAFETY: the clipboard is opened and closed here; the memory handed to
    // it is allocated as it requires and freed only if it wasn't taken.
    unsafe {
        if OpenClipboard(0) == 0 {
            log::warn!("couldn't open the clipboard");
            return;
        }
        EmptyClipboard();
        let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        if !memory.is_null() {
            let target = GlobalLock(memory) as *mut u16;
            if target.is_null() {
                GlobalFree(memory);
            } else {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
                GlobalUnlock(memory);
                if SetClipboardData(CF_UNICODETEXT, memory as isize) == 0 {
                    GlobalFree(memory);
                }
            }
        }
        CloseClipboard();
    }
}

/// Files and folders copied in Explorer, as the clipboard calls them.
const CF_HDROP: u32 = 15;

/// What was copied in Explorer (or another program that copies files), if
/// the clipboard holds files; empty otherwise.
pub fn files() -> Vec<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::DataExchange::{GetClipboardData, IsClipboardFormatAvailable};
    use windows_sys::Win32::UI::Shell::DragQueryFileW;

    let mut paths = Vec::new();
    // SAFETY: the clipboard is opened and closed here, and its handle is only
    // read while it is open; each buffer is as long as DragQueryFileW says.
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP) == 0 || OpenClipboard(0) == 0 {
            return paths;
        }
        let drop = GetClipboardData(CF_HDROP);
        if drop != 0 {
            let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
            for i in 0..count {
                let len = DragQueryFileW(drop, i, std::ptr::null_mut(), 0);
                let mut buf = vec![0u16; len as usize + 1];
                let got = DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32);
                if got > 0 {
                    buf.truncate(got as usize);
                    paths.push(std::ffi::OsString::from_wide(&buf).into());
                }
            }
        }
        CloseClipboard();
    }
    paths
}
