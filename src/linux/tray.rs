//! The tray icon on Linux (a StatusNotifierItem, which KDE, Xfce, Cinnamon,
//! MATE and GNOME with the AppIndicator extension show) and the desktop's
//! notifications, which work with or without an icon. Without a place for
//! the icon, [`start`] returns `None` and closing the window still hides it. See
//! `docs/linux.md#the-window-and-the-tray`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ksni::blocking::TrayMethods;

use crate::announce::Announcer;
use crate::model::{Shared, lock};
use crate::{icon, window};

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

/// Removed when dropped.
pub struct Tray {
    handle: ksni::blocking::Handle<Icon>,
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.handle.shutdown().wait();
    }
}

struct Icon {
    tip: String,
}

impl ksni::Tray for Icon {
    // A click opens the window; the menu is on right-click.
    const MENU_ON_ACTIVATE: bool = false;

    fn id(&self) -> String {
        "antarshare".into()
    }

    fn title(&self) -> String {
        self.tip.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [16, 22, 24, 32, 48, 64].into_iter().map(pixmap).collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.tip.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        window::show();
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: "Open".into(),
                activate: Box::new(|_: &mut Self| window::show()),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                icon_name: "system-shutdown".into(),
                activate: Box::new(|_: &mut Self| window::ask_quit()),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// ARGB, most significant byte first.
fn pixmap(size: usize) -> ksni::Icon {
    let rgba = icon::rgba(size);
    let mut data = Vec::with_capacity(rgba.len());
    for &[r, g, b, a] in rgba.as_chunks::<4>().0 {
        data.extend_from_slice(&[a, r, g, b]);
    }
    ksni::Icon {
        width: size as i32,
        height: size as i32,
        data,
    }
}

/// `tip` shows when hovering it. Announcements start either way.
pub fn start(shared: Arc<Shared>, _profile: Option<&str>, tip: &str) -> Option<Tray> {
    let _ = SHARED.set(shared.clone());
    let _ = std::thread::Builder::new()
        .name("announce".into())
        .spawn(move || {
            let mut announcer = Announcer::new();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                if let Some(n) = announcer.check(&shared, window::is_visible()) {
                    show_notification(&n.title, &n.text, Some(n.peer));
                }
            }
        });
    match (Icon { tip: tip.into() }).spawn() {
        Ok(handle) => Some(Tray { handle }),
        Err(e) => {
            log::info!("no tray on this desktop ({e}); closing the window minimizes it");
            None
        }
    }
}

/// Clicking it opens the window.
pub fn notify(title: &str, text: &str) {
    show_notification(title, text, None);
}

/// Clicking it opens `peer`'s conversation, or just the window.
fn show_notification(title: &str, text: &str, peer: Option<String>) {
    let (title, text) = (title.to_string(), escape(text));
    let _ = std::thread::Builder::new()
        .name("notification".into())
        .spawn(move || {
            static WARNED: AtomicBool = AtomicBool::new(false);
            let shown = notify_rust::Notification::new()
                .appname("AntarShare")
                .summary(&title)
                .body(&text)
                .icon("antarshare")
                .action("default", "Open")
                .show();
            match shown {
                Ok(handle) => handle.wait_for_action(|action| {
                    if action != "default" {
                        return;
                    }
                    if let (Some(peer), Some(shared)) = (peer, SHARED.get()) {
                        *lock(&shared.open_conversation) = Some(peer);
                    }
                    window::show();
                }),
                Err(e) => {
                    if !WARNED.swap(true, Ordering::Relaxed) {
                        log::warn!("couldn't show a notification: {e}");
                    }
                }
            }
        });
}

/// Notification texts may use a little HTML: what others wrote stays text.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
