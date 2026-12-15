//! The menu-bar icon on macOS, and notifications through its notification
//! centre. The icon's menu opens the window or quits. macOS wants the icon
//! made on the main thread once the app's event loop runs, so [`start`] only
//! prepares it and the app calls [`show_icon`] from its event loop. See
//! `docs/mac.md#the-window-and-the-menu-bar`.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::announce::Announcer;
use crate::{icon, window};

/// Its hover text, until the icon is made.
static TIP: Mutex<Option<String>> = Mutex::new(None);

thread_local! {
    /// On the main thread: macOS's objects for it may only be used there.
    static ICON: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
}

/// Removes the icon when dropped (on the main thread, where it was made).
pub struct Tray(());

impl Drop for Tray {
    fn drop(&mut self) {
        ICON.with(|i| i.borrow_mut().take());
    }
}

/// `tip` shows when hovering it. Announcements start either way. The menu
/// bar is always there, so there is always a place for the icon.
pub fn start(shared: Arc<crate::model::Shared>, _profile: Option<&str>, tip: &str) -> Option<Tray> {
    *TIP.lock().unwrap_or_else(|e| e.into_inner()) = Some(tip.to_string());
    let _ = std::thread::Builder::new()
        .name("announce".into())
        .spawn(move || {
            let mut announcer = Announcer::new();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                if let Some(n) = announcer.check(&shared, window::is_visible()) {
                    notify(&n.title, &n.text);
                }
            }
        });
    Some(Tray(()))
}

/// Makes the icon. On the main thread, with the event loop running.
pub fn show_icon() {
    if ICON.with(|i| i.borrow().is_some()) {
        return;
    }
    let tip = TIP.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(tip) = tip else {
        return;
    };
    match make(&tip) {
        Ok(tray) => ICON.with(|i| *i.borrow_mut() = Some(tray)),
        Err(e) => log::warn!("couldn't add the menu-bar icon: {e}"),
    }
}

fn make(tip: &str) -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let open = MenuItem::new("Open", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit])?;
    let (open_id, quit_id) = (open.id().clone(), quit.id().clone());
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if event.id == open_id {
            window::show();
        } else if event.id == quit_id {
            window::ask_quit();
        }
    }));
    const SIZE: usize = 64;
    let icon = Icon::from_rgba(icon::rgba(SIZE), SIZE as u32, SIZE as u32)?;
    Ok(TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(tip)
        .with_icon(icon)
        .build()?)
}

/// Clicking it brings WireFerry forward.
pub fn notify(title: &str, text: &str) {
    let (title, text) = (title.to_string(), text.to_string());
    let _ = std::thread::Builder::new()
        .name("notification".into())
        .spawn(move || {
            static APP_SET: OnceLock<()> = OnceLock::new();
            static WARNED: AtomicBool = AtomicBool::new(false);
            APP_SET.get_or_init(|| {
                // Shown under WireFerry's name and icon, from its bundle.
                let _ = notify_rust::set_application("in.drhost.wireferry");
            });
            let shown = notify_rust::Notification::new()
                .summary(&title)
                .body(&text)
                .show();
            if let Err(e) = shown
                && !WARNED.swap(true, Ordering::Relaxed)
            {
                log::warn!("couldn't show a notification: {e}");
            }
        });
}
