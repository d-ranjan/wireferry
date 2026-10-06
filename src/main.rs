#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod theme;
mod ui;

use std::sync::Arc;

use egui_software_backend::SoftwareBackendAppConfiguration;
use lanshare::config::{Config, profile};
use lanshare::model::Shared;
use lanshare::recv;

fn main() {
    let config = Config::load();
    let _ = std::fs::create_dir_all(&config.download_dir);
    recv::clean_staging(&config.download_dir);
    let shared = Shared::new(config);
    lanshare::history::init(&shared);
    lanshare::apply_ports(&shared);

    // Started at sign-in: stay out of the way until the user opens the window.
    let minimized = std::env::args().any(|a| a == "--minimized");
    // Distinct titles let each profile's window be found (see `ui::flash_taskbar`).
    let title = match profile() {
        Some(p) => format!("LANShare ({p})"),
        None => "LANShare".to_string(),
    };

    // Everything is drawn on the CPU and shown through GDI: no GPU, graphics
    // driver, DirectX or OpenGL needed, which also keeps Windows 7 working.
    let settings = SoftwareBackendAppConfiguration::new().viewport_builder(
        egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_app_id("lanshare")
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([720.0, 480.0])
            .with_drag_and_drop(true)
            .with_icon(Arc::new(theme::icon())),
    );
    let app_shared = shared.clone();
    let result = egui_software_backend::run_app_with_software_backend(settings, move |ctx| {
        let shared = app_shared.clone();
        if minimized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        let repaint = ctx.clone();
        shared.set_notifier(move || repaint.request_repaint());
        ui::App::new(shared.clone())
    });
    // Store anything changed in the last moments before the window closed.
    if let Some(history) = shared.history.get() {
        history.flush();
    }
    if let Err(e) = result {
        let _ = rfd::MessageDialog::new()
            .set_title("LANShare")
            .set_description(format!("LANShare couldn't open its window: {e}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
