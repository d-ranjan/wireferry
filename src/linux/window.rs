//! The window on Linux: the same functions as on Windows, but the window
//! itself is the app's (Slint's), so the app hands over what showing it and
//! asking to quit do ([`set_handlers`]) and reports when it is shown or
//! closed to the tray. See `docs/linux.md#the-window-and-the-tray`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static BEFORE_WINDOW: OnceLock<BeforeWindow> = OnceLock::new();
static HANDLERS: OnceLock<Handlers> = OnceLock::new();
static ON_HIDDEN: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
/// Set by [`hide_on_close`]: there is a tray to go back to.
static HIDE_ON_CLOSE: AtomicBool = AtomicBool::new(false);
/// Set by [`minimize_on_close`]: no tray, closing minimizes instead.
static MINIMIZE_ON_CLOSE: AtomicBool = AtomicBool::new(false);
/// A close minimized the window and it hasn't been back since.
static MINIMIZED: AtomicBool = AtomicBool::new(false);
/// Set by [`quit`]: the next close request really closes.
static QUITTING: AtomicBool = AtomicBool::new(false);
static VISIBLE: AtomicBool = AtomicBool::new(false);
/// A second AntarShare asked to be shown before the app was ready.
static SHOW_PENDING: AtomicBool = AtomicBool::new(false);

struct BeforeWindow {
    quit: Box<dyn Fn() + Send + Sync>,
}

/// What the app does; both may be called from any thread.
pub struct Handlers {
    /// Shows the window (creating it the first time) and brings it forward.
    pub show: Box<dyn Fn() + Send + Sync>,
    /// Asks the person whether to quit, the way the window's own Quit does.
    pub ask_quit: Box<dyn Fn() + Send + Sync>,
}

/// As on Windows: `quit` ends AntarShare before the window exists. The
/// window is shown through [`set_handlers`] instead.
pub fn before_window(
    _show: impl Fn() + Send + Sync + 'static,
    quit: impl Fn() + Send + Sync + 'static,
) {
    let _ = BEFORE_WINDOW.set(BeforeWindow {
        quit: Box::new(quit),
    });
}

pub fn set_handlers(handlers: Handlers) {
    if HANDLERS.set(handlers).is_ok() && SHOW_PENDING.swap(false, Ordering::AcqRel) {
        show();
    }
}

/// The app's window is the one there is.
pub fn attach(_title: &str) -> bool {
    true
}

/// `on_hidden` runs after a close hid the window. The session ending is
/// a normal quit on Linux, so the second function isn't needed.
pub fn hide_on_close(
    on_hidden: impl Fn() + Send + Sync + 'static,
    _on_session_end: impl Fn() + Send + Sync + 'static,
) {
    let _ = ON_HIDDEN.set(Box::new(on_hidden));
    HIDE_ON_CLOSE.store(true, Ordering::Relaxed);
}

/// The desktop places windows (Wayland doesn't let programs do it).
pub fn center() {}

pub fn show() {
    match HANDLERS.get() {
        Some(h) => (h.show)(),
        None => SHOW_PENDING.store(true, Ordering::Release),
    }
}

/// Without a tray (GNOME) a hidden window would be listed nowhere, so
/// closing minimizes it: it stays in the desktop's window list and
/// AntarShare keeps receiving.
pub fn minimize_on_close() {
    MINIMIZE_ON_CLOSE.store(true, Ordering::Relaxed);
}

/// What a close request is to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Close {
    /// End AntarShare.
    Quit,
    /// Hide the window to the tray (`on_hidden` has run).
    Hide,
    /// Minimize the window.
    Minimize,
}

/// Called for every close request.
pub fn on_close() -> Close {
    if QUITTING.load(Ordering::Relaxed) {
        Close::Quit
    } else if HIDE_ON_CLOSE.load(Ordering::Relaxed) {
        VISIBLE.store(false, Ordering::Relaxed);
        if let Some(f) = ON_HIDDEN.get() {
            f();
        }
        Close::Hide
    } else if MINIMIZE_ON_CLOSE.load(Ordering::Relaxed) {
        // Out of sight: what arrives now notifies and stays unread.
        VISIBLE.store(false, Ordering::Relaxed);
        MINIMIZED.store(true, Ordering::Relaxed);
        Close::Minimize
    } else {
        Close::Quit
    }
}

/// Called by the app when it shows the window, or when the window gets the
/// focus (back from being minimized).
pub fn set_visible(visible: bool) {
    VISIBLE.store(visible, Ordering::Relaxed);
    if visible {
        MINIMIZED.store(false, Ordering::Relaxed);
    }
}

/// Whether a close minimized the window and it is still minimized. Wayland
/// can't bring a minimized window back, so the app makes it again instead.
pub fn is_minimized() -> bool {
    MINIMIZED.load(Ordering::Relaxed)
}

/// Minimized counts as shown.
pub fn is_visible() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}

/// Shown. Linux doesn't tell programs reliably whether they are minimized.
pub fn is_on_screen() -> bool {
    is_visible()
}

/// From the tray: asks first, like the window's own Quit.
pub fn ask_quit() {
    match HANDLERS.get() {
        Some(h) => (h.ask_quit)(),
        None => quit(),
    }
}

/// Ends AntarShare.
pub fn quit() {
    log::info!("quitting");
    QUITTING.store(true, Ordering::Relaxed);
    if let Some(before) = BEFORE_WINDOW.get() {
        (before.quit)();
    }
}

/// The desktop shows the app wants attention through the notification
/// instead.
pub fn flash() {}
