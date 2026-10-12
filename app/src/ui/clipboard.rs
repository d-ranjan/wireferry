//! Putting text on the Windows clipboard (Copy in a message's menu).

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
