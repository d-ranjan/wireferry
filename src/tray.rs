//! LANShare's icon in the notification area (the tray).
//!
//! Clicking it opens the window; its menu has Open and Quit, with icons. While the window
//! is hidden, new incoming requests and messages show as notifications from
//! the icon; clicking one opens that conversation. The icon belongs to a
//! hidden window on its own thread, which is also how a second LANShare
//! asks this one to show itself (see `instance`).

use std::collections::HashSet;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;

use chrono::{DateTime, Local};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, COLOR_MENUTEXT, CreateBitmap, CreateDIBSection,
    DIB_RGB_COLORS, DeleteObject, GetSysColor, HBITMAP,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICON_VERSION_4,
    NOTIFYICONDATAW, NOTIFYICONDATAW_0, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, HICON, ICONINFO, IDYES,
    MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO, MENUINFO, MENUITEMINFOW,
    MF_SEPARATOR, MF_STRING, MIIM_BITMAP, MIM_STYLE, MNS_CHECKORBMP, MSG, MessageBoxW,
    PostMessageW, RegisterClassW, RegisterWindowMessageW, SM_CXICON, SM_CXSMICON,
    SetForegroundWindow, SetMenuDefaultItem, SetMenuInfo, SetMenuItemInfoW, SetTimer,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CONTEXTMENU,
    WM_NULL, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::model::{Direction, Shared, Status, lock};
use crate::{icon, window};

/// Sent by the tray icon (mouse and notification events).
const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second LANShare: show the window.
pub const WM_SHOW: u32 = WM_APP + 2;
/// Sent by the installer before it replaces or removes LANShare: quit
/// without asking.
pub const WM_QUIT_APP: u32 = WM_APP + 3;
const ICON_ID: u32 = 1;
const MENU_OPEN: usize = 1;
const MENU_QUIT: usize = 2;
/// Keyboard selection of the icon (`NIN_SELECT | NINF_KEY`).
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

/// Class of the tray's hidden window; one per profile, so a second LANShare
/// with the same profile can find it.
pub fn class_name(profile: Option<&str>) -> String {
    match profile {
        Some(p) => format!("LANShare.Tray.{p}"),
        None => "LANShare.Tray".to_string(),
    }
}

/// The tray icon. It is removed when this is dropped.
pub struct Tray {
    hwnd: HWND,
}

impl Drop for Tray {
    fn drop(&mut self) {
        let mut nid = notify_data(self.hwnd);
        nid.uFlags = 0;
        // SAFETY: removes the icon this tray added.
        unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
    }
}

struct State {
    shared: Arc<Shared>,
    tip: String,
    small_icon: HICON,
    large_icon: HICON,
    /// Items already announced (or seen while the window was shown).
    known: Mutex<HashSet<String>>,
    /// Messages older than this are from history and never announced.
    started: DateTime<Local>,
    /// Device of the last notification, opened when it is clicked.
    last_peer: Mutex<Option<String>>,
}

static STATE: OnceLock<State> = OnceLock::new();
/// The tray's window, once it exists.
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
/// Sent to every top-level window when Explorer (re)starts.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Add the tray icon. `tip` shows when hovering it.
pub fn start(shared: Arc<Shared>, profile: Option<&str>, tip: &str) -> Option<Tray> {
    let class = class_name(profile);
    let tip = tip.to_string();
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            // SAFETY: the window is created and used on this thread only;
            // the state it reads is set before any message can arrive.
            unsafe {
                let small = system_size(SM_CXSMICON, 16);
                let large = system_size(SM_CXICON, 32);
                let _ = STATE.set(State {
                    shared,
                    tip,
                    small_icon: make_icon(small),
                    large_icon: make_icon(large),
                    known: Mutex::new(HashSet::new()),
                    started: Local::now(),
                    last_peer: Mutex::new(None),
                });
                let hwnd = create_window(&class);
                if hwnd == 0 {
                    let _ = tx.send(0);
                    return;
                }
                TASKBAR_CREATED.store(
                    RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                    Ordering::Relaxed,
                );
                add_icon(hwnd);
                TRAY_HWND.store(hwnd, Ordering::Relaxed);
                SetTimer(hwnd, 1, 1000, None);
                let _ = tx.send(hwnd);
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        })
        .ok()?;
    let hwnd = rx.recv().ok()?;
    (hwnd != 0).then_some(Tray { hwnd })
}

unsafe fn create_window(class: &str) -> HWND {
    let class = wide(class);
    // SAFETY: registers and creates a plain hidden window with our procedure.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        // A hidden top-level window rather than a message-only one: only
        // top-level windows hear that Explorer restarted.
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            0,
            0,
            instance,
            std::ptr::null(),
        )
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY => match (lparam & 0xffff) as u32 {
            NIN_SELECT | NIN_KEYSELECT => window::show(),
            WM_CONTEXTMENU => {
                // SAFETY: a menu owned by this window, on its thread.
                unsafe { show_menu(hwnd) };
            }
            NIN_BALLOONUSERCLICK => {
                if let Some(state) = STATE.get() {
                    let peer = lock(&state.last_peer).clone();
                    if let Some(peer) = peer {
                        *lock(&state.shared.open_conversation) = Some(peer);
                    }
                }
                window::show();
            }
            _ => {}
        },
        WM_SHOW => window::show(),
        WM_QUIT_APP => window::quit(),
        WM_TIMER => {
            // SAFETY: modifies the icon this window added.
            unsafe { announce(hwnd) };
        }
        _ if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            // Explorer restarted and forgot every icon.
            // SAFETY: adds the icon for this window.
            unsafe { add_icon(hwnd) };
        }
        _ => {}
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Open / Quit, at the mouse, each with its icon: the app's for Open, a power
/// symbol (like the window's quit button) for Quit.
unsafe fn show_menu(hwnd: HWND) {
    // SAFETY: standard tray menu sequence on this window's thread. The window
    // must be in the foreground for the menu to close when clicking elsewhere.
    // The bitmaps are deleted after the menu that shows them.
    unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, MENU_OPEN, wide("Open").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, MENU_QUIT, wide("Quit").as_ptr());
        SetMenuDefaultItem(menu, MENU_OPEN as u32, 0);
        // The icons take the place of tick marks, so there is one column for
        // both instead of an empty one beside the icons.
        let style = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_STYLE,
            dwStyle: MNS_CHECKORBMP,
            ..std::mem::zeroed()
        };
        SetMenuInfo(menu, &style);
        let size = system_size(SM_CXSMICON, 16);
        // GetSysColor is 0x00BBGGRR.
        let text = GetSysColor(COLOR_MENUTEXT);
        let text = (text & 0xff) << 16 | (text & 0xff00) | (text >> 16 & 0xff);
        let bitmaps = [
            (MENU_OPEN, bitmap(size, &icon::rgba(size as usize))),
            (
                MENU_QUIT,
                bitmap(size, &icon::power_rgba(size as usize, text)),
            ),
        ];
        for (id, bmp) in bitmaps {
            let item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_BITMAP,
                hbmpItem: bmp,
                ..std::mem::zeroed()
            };
            SetMenuItemInfoW(menu, id as u32, 0, &item);
        }
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            0,
            hwnd,
            std::ptr::null(),
        ) as usize;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        for (_, bmp) in bitmaps {
            DeleteObject(bmp);
        }
        match chosen {
            MENU_OPEN => window::show(),
            MENU_QUIT => quit(),
            _ => {}
        }
    }
}

/// Quit, after asking if transfers are still running.
fn quit() {
    let running = STATE.get().map_or(0, |s| s.shared.running_transfers());
    if running > 0 {
        let text = if running == 1 {
            "A transfer is still running. Quit anyway? It will be stopped.".to_string()
        } else {
            format!("{running} transfers are still running. Quit anyway? They will be stopped.")
        };
        // SAFETY: a plain message box; the strings outlive the call.
        let answer = unsafe {
            MessageBoxW(
                0,
                wide(&text).as_ptr(),
                wide("LANShare").as_ptr(),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
            )
        };
        if answer != IDYES {
            return;
        }
    }
    window::quit();
}

/// Show a notification for new incoming requests and messages while the
/// window is hidden. Items that arrive while it is shown are left to the UI.
unsafe fn announce(hwnd: HWND) {
    let Some(state) = STATE.get() else {
        return;
    };
    let shared = &state.shared;
    let name = |uuid: &str| {
        lock(&shared.peers)
            .get(uuid)
            .map_or_else(|| "A device".to_string(), |p| p.name.clone())
    };
    // (device, text), oldest first.
    let mut fresh: Vec<(String, String)> = Vec::new();
    {
        let mut known = lock(&state.known);
        for t in lock(&shared.transfers).iter() {
            if t.status() == Status::Pending && known.insert(t.id.clone()) {
                let s = t.snapshot();
                let what = if s.files > 1 {
                    format!("{} ({} files)", s.title, s.files)
                } else {
                    s.title
                };
                fresh.push((t.peer_uuid.clone(), format!("wants to send you {what}")));
            }
        }
        for p in lock(&shared.pairings).values() {
            if p.incoming && p.state().is_open() && known.insert(p.id.clone()) {
                fresh.push((p.peer_uuid.clone(), "wants to confirm this PC".into()));
            }
        }
        for (peer, r) in lock(&shared.contact_requests).iter() {
            if r.incoming && known.insert(r.id.clone()) {
                fresh.push((peer.clone(), "wants to add you to contacts".into()));
            }
        }
        if let Some(engine) = shared.cowork.get() {
            for (peer, request) in engine.all_requests() {
                if known.insert(request.id.clone()) {
                    fresh.push((peer, format!("wants to work on {} together", request.name)));
                }
            }
            for folder in engine.all_folders() {
                for attention in folder.view().attention {
                    if let crate::cowork::Attention::Conflict { path, copy } = attention
                        && known.insert(format!("{}:{copy}", folder.id))
                    {
                        let file = path.rsplit('/').next().unwrap_or(&path);
                        fresh.push((
                            folder.peer.clone(),
                            format!("You both changed {file}. Your version was saved as a copy."),
                        ));
                    }
                }
            }
        }
        for m in lock(&shared.messages).iter() {
            if m.direction == Direction::Incoming
                && !m.is_seen()
                && m.created >= state.started
                && known.insert(m.id.clone())
            {
                let text = m.text();
                let text = text.lines().next().unwrap_or_default();
                fresh.push((m.peer_uuid.clone(), text.to_string()));
            }
        }
    }
    if fresh.is_empty() || window::is_visible() {
        return;
    }
    let count = fresh.len();
    let (peer, mut text) = fresh.pop().unwrap_or_default();
    if count > 1 {
        text = format!("{text}\n+{} more", count - 1);
    }
    // SAFETY: modifies the icon this window added.
    unsafe { show_notification(hwnd, &name(&peer), &text, Some(peer)) };
}

/// Show a notification from the tray icon. Clicking it opens the window.
pub fn notify(title: &str, text: &str) {
    let hwnd = TRAY_HWND.load(Ordering::Relaxed);
    if hwnd != 0 {
        // SAFETY: modifies the icon of the tray window.
        unsafe { show_notification(hwnd, title, text, None) };
    }
}

/// A notification from the icon; clicking it opens `peer`'s conversation,
/// or just the window.
unsafe fn show_notification(hwnd: HWND, title: &str, text: &str, peer: Option<String>) {
    let Some(state) = STATE.get() else {
        return;
    };
    *lock(&state.last_peer) = peer;
    let mut nid = notify_data(hwnd);
    nid.uFlags = NIF_INFO;
    nid.szInfoTitle = fixed(title);
    nid.szInfo = fixed(text);
    nid.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
    nid.hBalloonIcon = state.large_icon;
    // SAFETY: modifies the icon `hwnd` added.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

unsafe fn add_icon(hwnd: HWND) {
    let Some(state) = STATE.get() else {
        return;
    };
    let mut nid = notify_data(hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = state.small_icon;
    nid.szTip = fixed(&state.tip);
    // SAFETY: adds an icon for this window, then asks for the current
    // (Vista and later) behaviour: NIN_SELECT clicks and WM_CONTEXTMENU.
    unsafe {
        Shell_NotifyIconW(NIM_ADD, &nid);
        nid.Anonymous = NOTIFYICONDATAW_0 {
            uVersion: NOTIFYICON_VERSION_4,
        };
        Shell_NotifyIconW(NIM_SETVERSION, &nid);
    }
}

fn notify_data(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: all-zero is a valid NOTIFYICONDATAW (no pointers inside).
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = ICON_ID;
    nid
}

/// The icon at `size`×`size` pixels, with transparency.
pub(crate) unsafe fn make_icon(size: i32) -> HICON {
    // SAFETY: the bitmaps are deleted once the icon has copied them.
    unsafe {
        let color = bitmap(size, &icon::rgba(size as usize));
        if color == 0 {
            return 0;
        }
        let mask = CreateBitmap(size, size, 1, 1, std::ptr::null());
        let icon_info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&icon_info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

/// A 32-bit bitmap with alpha of `size`×`size` RGBA pixels (rows top to
/// bottom), or 0. The caller deletes it.
unsafe fn bitmap(size: i32, rgba: &[u8]) -> HBITMAP {
    debug_assert_eq!(rgba.len(), (size * size * 4) as usize);
    // SAFETY: a 32-bit top-down DIB of exactly size×size pixels is filled
    // from `rgba`, which has that many.
    unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(0, &info, DIB_RGB_COLORS, &mut bits, 0, 0);
        if color == 0 || bits.is_null() {
            return 0;
        }
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, rgba.len());
        for (dst, src) in pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(rgba.as_chunks::<4>().0)
        {
            // BGRA, premultiplied by alpha.
            let a = src[3] as u32;
            let pm = |c: u8| ((c as u32 * a + 127) / 255) as u8;
            dst.copy_from_slice(&[pm(src[2]), pm(src[1]), pm(src[0]), src[3]]);
        }
        color
    }
}

pub(crate) fn system_size(metric: i32, fallback: i32) -> i32 {
    // SAFETY: a plain query.
    let size = unsafe { GetSystemMetrics(metric) };
    if size > 0 { size } else { fallback }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// `s` as a zero-terminated UTF-16 field of N units, cut to fit.
fn fixed<const N: usize>(s: &str) -> [u16; N] {
    let mut out = [0u16; N];
    for (slot, unit) in out.iter_mut().zip(s.encode_utf16().take(N - 1)) {
        *slot = unit;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_fields_are_cut_and_terminated() {
        let f: [u16; 4] = fixed("LANShare");
        assert_eq!(f, ['L' as u16, 'A' as u16, 'N' as u16, 0]);
        let f: [u16; 8] = fixed("ab");
        assert_eq!(&f[..3], &['a' as u16, 'b' as u16, 0]);
    }

    #[test]
    fn each_profile_has_its_own_tray_window() {
        assert_eq!(class_name(None), "LANShare.Tray");
        assert_eq!(class_name(Some("b")), "LANShare.Tray.b");
    }
}
