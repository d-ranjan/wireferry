//! See `docs/architecture.md#how-the-ui-is-organised`.

mod app;
mod background;
mod chat;
#[cfg_attr(
    any(target_os = "linux", target_os = "macos"),
    path = "clipboard_linux.rs"
)]
mod clipboard;
mod cowork;
mod draft;
mod icons;
mod many;
mod palette;
mod refresh;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{CloseRequestResponse, ComponentHandle};
use wireferry::model::Shared;
use wireferry::{icon, tray, window};

use app::{App, Picker};

pub use wireferry_ui::*;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// What the window reported, waiting to be carried out.
    static PENDING: RefCell<VecDeque<(String, String, String)>> = const { RefCell::new(VecDeque::new()) };
    /// [`act`] is working through `PENDING` (maybe showing a file picker).
    static DRAINING: Cell<bool> = const { Cell::new(false) };
    /// Files dropped on the window, one event each, handled together.
    static DROPPED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    /// The refresh timer: often while something moves, rarely otherwise.
    static TIMER: RefCell<Option<(slint::Timer, bool)>> = const { RefCell::new(None) };
    /// The window has been shown once (it is created hidden in the tray).
    static SHOWN: Cell<bool> = const { Cell::new(false) };
}

/// A refresh is already on its way to the UI thread.
static WAKE_QUEUED: AtomicBool = AtomicBool::new(false);

/// Until WireFerry quits.
pub fn run(
    shared: Arc<Shared>,
    title: &str,
    in_tray: bool,
    has_tray: bool,
) -> Result<(), slint::PlatformError> {
    // Everything is drawn on the CPU and shown through GDI: no GPU, graphics
    // driver, DirectX or OpenGL needed, which also keeps Windows 7 working.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;

    // Matches wireferry.desktop, so the desktop shows the right icon and
    // name for the window (Wayland has no other way to set them).
    #[cfg(target_os = "linux")]
    slint::set_xdg_app_id("wireferry")?;
    let ui = AppWindow::new()?;
    add_font_fallbacks();
    ui.set_window_title(title.into());
    #[cfg(target_os = "linux")]
    ui.global::<Store>()
        .set_appearance_note("System follows the desktop's light/dark setting.".into());
    #[cfg(target_os = "macos")]
    ui.global::<Store>()
        .set_appearance_note("System follows the Mac's light/dark setting.".into());

    let wake: background::Wake = Arc::new(|| {
        if !WAKE_QUEUED.swap(true, Ordering::AcqRel) {
            let _ = slint::invoke_from_event_loop(|| {
                WAKE_QUEUED.store(false, Ordering::Release);
                refresh();
            });
        }
    });
    shared.set_notifier({
        let wake = wake.clone();
        move || wake()
    });
    APP.with(|a| *a.borrow_mut() = Some(App::new(ui.clone_strong(), shared.clone(), wake)));

    ui.global::<Store>()
        .on_act(|kind, a, b| act(kind.to_string(), a.to_string(), b.to_string()));
    ui.global::<Store>()
        .on_clipboard_has_files(|| !clipboard::files().is_empty());

    // A close request that gets here is meant to end WireFerry: with a tray,
    // closing the window only hides it (`window::hide_on_close`).
    #[cfg(windows)]
    ui.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        CloseRequestResponse::HideWindow
    });
    // On Linux and macOS every close request comes here: the window module
    // says whether there is a tray to hide to, or to minimize without one.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let weak = ui.as_weak();
        ui.window()
            .on_close_requested(move || match window::on_close() {
                window::Close::Hide => CloseRequestResponse::HideWindow,
                window::Close::Minimize => {
                    if let Some(ui) = weak.upgrade() {
                        ui.window().set_minimized(true);
                    }
                    CloseRequestResponse::KeepWindowShown
                }
                window::Close::Quit => {
                    let _ = slint::quit_event_loop();
                    CloseRequestResponse::HideWindow
                }
            });
    }

    // Files dragged over and dropped on the window, and its focus.
    ui.window().on_winit_window_event(|_window, event| {
        match event {
            WindowEvent::HoveredFile(_) => set_drag_hover(true),
            WindowEvent::HoveredFileCancelled => set_drag_hover(false),
            WindowEvent::DroppedFile(path) => {
                let first = DROPPED.with(|d| {
                    let mut d = d.borrow_mut();
                    d.push(path.clone());
                    d.len() == 1
                });
                // Each file is its own event: take them all at once.
                if first {
                    slint::Timer::single_shot(Duration::ZERO, || {
                        let paths = DROPPED.with(|d| std::mem::take(&mut *d.borrow_mut()));
                        with_app(|app| {
                            app.drag_hover = false;
                            app.dropped(paths);
                        });
                        refresh();
                    });
                }
            }
            WindowEvent::Focused(focused) => {
                let focused = *focused;
                with_app(|app| app.focused = focused);
                // Back from being minimized (Linux can't tell otherwise).
                // Wayland doesn't report that either, so Slint still takes it
                // for minimized and would ignore the next close's minimizing.
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if focused {
                    if window::is_minimized() {
                        _window.set_minimized(false);
                    }
                    window::set_visible(true);
                }
                // Back from the tray or the taskbar: what is now seen is read.
                if focused {
                    refresh();
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });

    // Until the window has been shown, the tray's Open and Quit act here.
    window::before_window(
        || {
            let _ = slint::invoke_from_event_loop(show_window);
        },
        || {
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        },
    );
    // The window is Slint's on Linux and macOS: showing it and asking to quit
    // go through the event loop (the tray calls them from its own thread).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    window::set_handlers(window::Handlers {
        show: Box::new(|| {
            let _ = slint::invoke_from_event_loop(show_window);
        }),
        ask_quit: Box::new(|| {
            let _ = slint::invoke_from_event_loop(|| {
                show_window();
                act("quit".into(), String::new(), String::new());
            });
        }),
    });

    refresh();
    let title = title.to_string();
    if !in_tray {
        show_window_titled(&title, has_tray);
    }
    TITLE.with(|t| *t.borrow_mut() = Some((title, has_tray)));
    // macOS makes the menu-bar icon only once the event loop runs.
    #[cfg(target_os = "macos")]
    slint::Timer::single_shot(Duration::ZERO, tray::show_icon);
    slint::run_event_loop_until_quit()?;
    TIMER.with(|t| t.borrow_mut().take());
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}

thread_local! {
    /// The window title and whether there is a tray, for [`show_window`].
    static TITLE: RefCell<Option<(String, bool)>> = const { RefCell::new(None) };
}

/// Creating it the first time.
fn show_window() {
    if let Some((title, has_tray)) = TITLE.with(|t| t.borrow().clone()) {
        show_window_titled(&title, has_tray);
    }
}

fn show_window_titled(title: &str, has_tray: bool) {
    if SHOWN.with(|s| s.replace(true)) {
        #[cfg(windows)]
        window::show();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(ui) = with_app(|app| app.ui.clone_strong()) {
            // Wayland can't bring back a minimized window: make it again.
            if window::is_minimized() {
                ui.window().set_minimized(false);
                let _ = ui.hide();
            }
            match ui.show() {
                Ok(()) => window::set_visible(true),
                Err(e) => log::error!("couldn't show the window: {e}"),
            }
        }
        return;
    }
    let Some(ui) = with_app(|app| app.ui.clone_strong()) else {
        return;
    };
    // Placed in the middle of the screen before it appears.
    if let Some((x, y)) = centered_position(1100, 720) {
        ui.window().set_position(slint::PhysicalPosition::new(x, y));
    }
    if let Err(e) = ui.show() {
        log::error!("couldn't show the window: {e}");
        return;
    }
    #[cfg(target_os = "linux")]
    fit_screen(&ui);
    let title = title.to_string();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    window::set_visible(true);
    // The native window exists once the event loop has created it.
    attach_when_created(title, has_tray, 0);
}

/// And make closing it hide it.
fn attach_when_created(title: String, has_tray: bool, tries: u32) {
    if !window::attach(&title) {
        if tries < 200 {
            slint::Timer::single_shot(Duration::from_millis(10), move || {
                attach_when_created(title, has_tray, tries + 1)
            });
        }
        return;
    }
    // Shrinks it if it doesn't fit the screen.
    window::center();
    if has_tray {
        let flushing = with_app(|app| app.shared.clone());
        window::hide_on_close(
            // Every time, say where WireFerry went.
            move || {
                tray::notify(
                    &format!("{} is still running", wireferry::NAME),
                    "It keeps receiving files. Click its icon here to open it again.",
                )
            },
            move || {
                if let Some(history) = flushing.as_ref().and_then(|s| s.history.get()) {
                    history.flush();
                }
            },
        );
    }
    // Without a tray (GNOME) closing minimizes, so the window stays listed
    // and WireFerry keeps receiving; the power button quits.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if !has_tray {
        window::minimize_on_close();
    }
    #[cfg(windows)]
    window::show();
}

/// Makes the window smaller where the screen has no room for it. Windows does
/// this in `window::center` and macOS by itself, but Linux desktops may leave
/// part of the window outside the screen.
#[cfg(target_os = "linux")]
fn fit_screen(ui: &AppWindow) {
    let ui = ui.clone_strong();
    // The screens are only known once the event loop has made the window.
    let fit = slint::spawn_local(async move {
        let Ok(winit) = ui.window().winit_window().await else {
            return;
        };
        // Wayland doesn't say which screen the window opens on.
        let screens: Vec<(f32, f32)> = winit
            .available_monitors()
            .map(|m| m.size().to_logical::<f32>(m.scale_factor()).into())
            .collect();
        if let Some(opening) = opening_size(&screens) {
            let (width, height) = opening.size;
            ui.window().set_size(slint::LogicalSize::new(width, height));
            if opening.maximized {
                ui.window().set_maximized(true);
            }
        }
    });
    if let Err(e) = fit {
        log::warn!("couldn't fit the window to the screen: {e}");
    }
}

/// How the window opens where its usual size doesn't fit.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq)]
struct Opening {
    size: (f32, f32),
    /// On a small screen every pixel counts.
    maximized: bool,
}

/// `None` when a screen has room for the usual size (`app.slint`), or none is
/// known. Sizes are logical pixels.
#[cfg(any(target_os = "linux", test))]
fn opening_size(screens: &[(f32, f32)]) -> Option<Opening> {
    const USUAL: (f32, f32) = (1100.0, 720.0);
    /// For the desktop's panel and the window's title bar.
    const BARS: f32 = 80.0;
    let (width, height) = screens
        .iter()
        .map(|&(w, h)| (w.min(USUAL.0), (h - BARS).min(USUAL.1)))
        .max_by(|a, b| (a.0 * a.1).total_cmp(&(b.0 * b.1)))?;
    ((width, height) != USUAL).then_some(Opening {
        size: (width, height),
        maximized: width < 900.0 || height < 600.0,
    })
}

/// The desktop places windows on Linux (Wayland doesn't let programs), and
/// macOS puts a new window in the middle itself.
#[cfg(not(windows))]
fn centered_position(_: i32, _: i32) -> Option<(i32, i32)> {
    None
}

/// Where a window of `width`×`height` (96 DPI pixels) is in the middle of
/// the primary screen's work area, in physical pixels.
#[cfg(windows)]
fn centered_position(width: i32, height: i32) -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, LOGPIXELSX, ReleaseDC};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
    // SAFETY: plain Win32 queries.
    unsafe {
        let mut work: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut RECT as *mut _, 0) == 0 {
            return None;
        }
        let dc = GetDC(0);
        let dpi = GetDeviceCaps(dc, LOGPIXELSX as i32).max(96);
        ReleaseDC(0, dc);
        let (w, h) = (width * dpi / 96, height * dpi / 96);
        let (area_w, area_h) = (work.right - work.left, work.bottom - work.top);
        Some((
            work.left + ((area_w - w) / 2).max(0),
            work.top + ((area_h - h) / 2).max(0),
        ))
    }
}

fn set_drag_hover(on: bool) {
    with_app(|app| app.drag_hover = on);
    refresh();
}

/// Run `f` on the App, unless it is in use further up the stack.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| {
        let mut a = a.try_borrow_mut().ok()?;
        a.as_mut().map(f)
    })
}

/// And set the timer for the next time.
fn refresh() {
    let Some(busy) = with_app(|app| {
        app.refresh();
        app.busy
    }) else {
        return;
    };
    TIMER.with(|t| {
        let mut t = t.borrow_mut();
        if t.as_ref().is_some_and(|(_, fast)| *fast == busy) {
            return;
        }
        let timer = slint::Timer::default();
        let interval = Duration::from_millis(if busy { 100 } else { 1000 });
        timer.start(slint::TimerMode::Repeated, interval, refresh);
        *t = Some((timer, busy));
    });
}

/// What the window reported: carried out in order. A file picker shown on
/// the way runs its own message loop, during which more may be reported;
/// that waits in `PENDING`.
fn act(kind: String, a: String, b: String) {
    PENDING.with(|p| p.borrow_mut().push_back((kind, a, b)));
    if DRAINING.with(|d| d.replace(true)) {
        return;
    }
    while let Some((kind, a, b)) = PENDING.with(|p| p.borrow_mut().pop_front()) {
        let picker = with_app(|app| app.act(&kind, &a, &b)).flatten();
        if let Some(picker) = picker {
            let result = run_picker(&picker);
            with_app(|app| app.picked(picker, result));
        }
    }
    DRAINING.with(|d| d.set(false));
    refresh();
}

fn run_picker(picker: &Picker) -> Option<Vec<PathBuf>> {
    let mut dialog = rfd::FileDialog::new();
    if let Some(ui) = with_app(|app| app.ui.clone_strong()) {
        dialog = dialog.set_parent(&ui.window().window_handle());
    }
    match picker {
        Picker::Send { name, folder, .. } => {
            let dialog = dialog.set_title(format!("Send to {name}"));
            if *folder {
                dialog.pick_folders()
            } else {
                dialog.pick_files()
            }
        }
        Picker::Many { folder } => {
            let dialog = dialog.set_title("Send to many");
            if *folder {
                dialog.pick_folders()
            } else {
                dialog.pick_files()
            }
        }
        Picker::DownloadDir { current } => {
            dialog.set_directory(current).pick_folder().map(|p| vec![p])
        }
        Picker::Share { name, .. } => dialog
            .set_title(format!("Work on a folder together with {name}"))
            .pick_folder()
            .map(|p| vec![p]),
        Picker::AcceptPath { folder } => dialog
            .set_title(format!("Where should {folder} go?"))
            .pick_folder()
            .map(|p| vec![p]),
    }
}

/// `px` pixels square.
pub fn logo(px: usize) -> slint::Image {
    let rgba = icon::rgba(px);
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &rgba, px as u32, px as u32,
    );
    slint::Image::from_rgba8(buffer)
}

/// Windows 7's DirectWrite has no font fallback (`IDWriteFactory2` is Windows
/// 8.1+), so text in a script Segoe UI lacks would show as boxes. Name the
/// fonts Windows ships for each script; the first one installed wins.
/// Windows 10 and later list Nirmala UI first and keep their own fallback too.
fn add_font_fallbacks() {
    use slint::fontique_011::fontique::{FallbackKey, Script};

    const FALLBACKS: &[(&[u8; 4], &[&str])] = &[
        (b"Beng", &["Nirmala UI", "Vrinda"]),
        (b"Deva", &["Nirmala UI", "Mangal"]),
        (b"Taml", &["Nirmala UI", "Latha"]),
        (b"Telu", &["Nirmala UI", "Gautami"]),
        (b"Knda", &["Nirmala UI", "Tunga"]),
        (b"Mlym", &["Nirmala UI", "Kartika"]),
        (b"Gujr", &["Nirmala UI", "Shruti"]),
        (b"Guru", &["Nirmala UI", "Raavi"]),
        (b"Orya", &["Nirmala UI", "Kalinga"]),
        (b"Hani", &["Microsoft YaHei", "SimSun"]),
        (b"Hira", &["Meiryo", "MS Gothic"]),
        (b"Kana", &["Meiryo", "MS Gothic"]),
        (b"Hang", &["Malgun Gothic", "Gulim"]),
        (b"Thai", &["Leelawadee UI", "Leelawadee", "Tahoma"]),
        (b"Zsye", &["Segoe UI Emoji", "Segoe UI Symbol"]),
        (b"Zsym", &["Segoe UI Symbol"]),
    ];

    let mut collection = slint::fontique_011::shared_collection();
    for (script, families) in FALLBACKS {
        let ids: Vec<_> = families
            .iter()
            .filter_map(|name| collection.family_id(name))
            .collect();
        collection.append_fallbacks(
            FallbackKey::new(Script::from_bytes(**script), None),
            ids.into_iter(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_opens_no_larger_than_the_screen() {
        // Room for the usual size on one of them, or nothing known.
        assert_eq!(opening_size(&[(1920.0, 1080.0)]), None);
        assert_eq!(opening_size(&[(800.0, 480.0), (1920.0, 1080.0)]), None);
        assert_eq!(opening_size(&[]), None);
        // A laptop: a little lower. A Raspberry Pi's small screen: all of it.
        let laptop = opening_size(&[(1366.0, 768.0)]).unwrap();
        assert_eq!(laptop.size, (1100.0, 688.0));
        assert!(!laptop.maximized);
        let small = opening_size(&[(800.0, 480.0)]).unwrap();
        assert_eq!(small.size, (800.0, 400.0));
        assert!(small.maximized);
    }
}
