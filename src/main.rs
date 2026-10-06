#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use std::sync::Arc;

use egui_software_backend::SoftwareBackendAppConfiguration;
use lanshare::config::{Config, profile};
use lanshare::model::Shared;
use lanshare::{icon, instance, recv, tray, window};

fn main() {
    // Started at sign-in: stay in the tray until the user opens the window.
    let in_tray = std::env::args().any(|a| a == "--minimized");
    let profile = profile();

    // One LANShare per profile: a second start shows the running one.
    if !instance::claim(profile.as_deref()) {
        if !in_tray {
            instance::show_running(profile.as_deref());
        }
        return;
    }

    let config = Config::load();
    let _ = std::fs::create_dir_all(&config.download_dir);
    recv::clean_staging(&config.download_dir);
    let shared = Shared::new(config);
    lanshare::history::init(&shared);
    lanshare::apply_ports(&shared);

    // Distinct titles let each profile's window be found (see `window::attach`).
    let title = match &profile {
        Some(p) => format!("LANShare ({p})"),
        None => "LANShare".to_string(),
    };
    let tray = tray::start(shared.clone(), profile.as_deref(), &title);

    // Everything is drawn on the CPU and shown through GDI: no GPU, graphics
    // driver, DirectX or OpenGL needed, which also keeps Windows 7 working.
    const ICON: usize = 64;
    let settings = SoftwareBackendAppConfiguration::new().viewport_builder(
        egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_app_id("lanshare")
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([720.0, 480.0])
            .with_drag_and_drop(true)
            .with_visible(!in_tray)
            .with_icon(Arc::new(egui::IconData {
                rgba: icon::rgba(ICON),
                width: ICON as u32,
                height: ICON as u32,
            })),
    );
    let app_shared = shared.clone();
    let has_tray = tray.is_some();
    let result = egui_software_backend::run_app_with_software_backend(settings, move |ctx| {
        let shared = app_shared.clone();
        // Closing hides the window to the tray, as long as there is a tray
        // to bring it back from.
        if has_tray {
            let flushing = shared.clone();
            window::attach(&title, move || {
                if let Some(history) = flushing.history.get() {
                    history.flush();
                }
            });
        }
        let repaint = ctx.clone();
        shared.set_notifier(move || repaint.request_repaint());
        ui::App::new(shared.clone())
    });
    // Store anything changed in the last moments before the window closed.
    if let Some(history) = shared.history.get() {
        history.flush();
    }
    drop(tray);
    if let Err(e) = result {
        let _ = rfd::MessageDialog::new()
            .set_title("LANShare")
            .set_description(format!("LANShare couldn't open its window: {e}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
