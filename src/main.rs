#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use std::sync::Arc;

use egui_software_backend::SoftwareBackendAppConfiguration;
use lanshare::config::{Config, profile};
use lanshare::model::{Shared, lock};
use lanshare::{
    autostart, discovery, firewall, icon, instance, logging, recv, tray, update, window,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Started at sign-in: stay in the tray until the user opens the window.
    let in_tray = args.iter().any(|a| a == "--minimized");
    let profile = profile();

    // For the installer, which already runs as administrator: set up or
    // remove the firewall rules, then exit.
    if let Some(i) = args.iter().position(|a| a == "--firewall") {
        logging::init();
        let config = Config::read();
        let what = args.get(i + 1).map(String::as_str);
        let result = match what {
            Some("allow") => firewall::allow_as_admin(config.discovery_port, config.transfer_port),
            Some("remove") => firewall::remove_as_admin(),
            _ => Err("expected --firewall allow or --firewall remove".into()),
        };
        match &result {
            Ok(()) => log::info!("installer: firewall {} done", what.unwrap_or("?")),
            Err(e) => log::error!("installer: firewall {} failed: {e}", what.unwrap_or("?")),
        }
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }

    // Make this PC the update master with the secret update key in a file.
    if let Some(i) = args.iter().position(|a| a == "--update-master") {
        logging::init();
        let result = match args.get(i + 1) {
            Some(file) => update::Master::import(std::path::Path::new(file)),
            None => Err("Name the file with the update key: --update-master <file>".into()),
        };
        let (text, level) = match &result {
            Ok(()) => {
                log::info!("this PC is now the update master");
                (
                    "This PC can now publish LANShare updates.\n\n\
                     If LANShare is running, quit it from the tray and start it again."
                        .to_string(),
                    rfd::MessageLevel::Info,
                )
            }
            Err(e) => {
                log::warn!("couldn't make this PC the update master: {e}");
                (e.clone(), rfd::MessageLevel::Error)
            }
        };
        let _ = rfd::MessageDialog::new()
            .set_title("LANShare")
            .set_description(text)
            .set_level(level)
            .show();
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }

    // One LANShare per profile: a second start shows the running one.
    if !instance::claim(profile.as_deref()) {
        if !in_tray {
            instance::show_running(profile.as_deref());
        }
        return;
    }

    logging::init();
    logging::log_crashes("main", |log| {
        let mut text = "LANShare ran into a problem and has to close.".to_string();
        if let Some(log) = log {
            text += &format!("\n\nThe details are in {}", log.display());
        }
        let _ = rfd::MessageDialog::new()
            .set_title("LANShare")
            .set_description(text)
            .set_level(rfd::MessageLevel::Error)
            .show();
    });
    log::info!(
        "LANShare {} starting on {}{}",
        lanshare::VERSION,
        logging::windows_version(),
        profile
            .as_deref()
            .map(|p| format!(", profile {p}"))
            .unwrap_or_default()
    );
    if let Ok(exe) = std::env::current_exe() {
        log::info!("program: {}", exe.display());
    }
    let addresses: Vec<String> = discovery::interfaces()
        .iter()
        .map(|(ip, mask)| format!("{ip}/{mask}"))
        .collect();
    log::info!("network addresses: {}", addresses.join(", "));

    let mut config = Config::load();
    // Start at sign-in is on by default: switched on once, the first time
    // LANShare runs (not for extra profiles, which are for testing).
    if profile.is_none() && !config.autostart_default_applied {
        match autostart::set(true) {
            Ok(()) => log::info!("start at sign-in switched on (first run)"),
            Err(e) => log::warn!("couldn't switch on start at sign-in: {e}"),
        }
        config.autostart_default_applied = true;
        config.save();
    }
    let _ = std::fs::create_dir_all(&config.download_dir);
    recv::clean_staging(&config.download_dir, recv::KEEP_PARTIALS);
    let shared = Shared::open(config);
    update::init(&shared);
    shared.enable_sound();
    lanshare::history::init(&shared);
    // Sends what waits for devices that were offline (sent to everyone).
    lanshare::send::start_outbox(&shared);
    lanshare::apply_ports(&shared);
    lanshare::cowork::init(&shared);

    // Distinct titles let each profile's window be found (see `window::attach`).
    let title = match &profile {
        Some(p) => format!("LANShare ({p})"),
        None => "LANShare".to_string(),
    };
    let tray = tray::start(shared.clone(), profile.as_deref(), &title);

    // Everything is drawn on the CPU and shown through GDI: no GPU, graphics
    // driver, DirectX or OpenGL needed, which also keeps Windows 7 working.
    // The renderer's cache is off: it keeps a copy of the window and of every
    // shape (7 MB at the default size) to save ~2 ms per frame.
    const ICON: usize = 64;
    let settings = SoftwareBackendAppConfiguration::new()
        .caching(false)
        .viewport_builder(
            egui::ViewportBuilder::default()
                .with_title(title.clone())
                .with_app_id("lanshare")
                .with_inner_size([1100.0, 720.0])
                .with_min_inner_size([720.0, 480.0])
                .with_drag_and_drop(true)
                // Shown once it is centered (or later, from the tray).
                .with_visible(false)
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
        if window::attach(&title) {
            window::center();
        }
        // Closing hides the window to the tray, as long as there is a tray
        // to bring it back from.
        if has_tray {
            let noticing = shared.clone();
            let flushing = shared.clone();
            window::hide_on_close(
                // The first time, say where LANShare went.
                move || {
                    let mut config = lock(&noticing.config);
                    if !config.tray_notice_shown {
                        config.tray_notice_shown = true;
                        config.save();
                        drop(config);
                        tray::notify(
                            "LANShare is still running",
                            "It keeps receiving files. Click its icon here to open it again.",
                        );
                    }
                },
                move || {
                    if let Some(history) = flushing.history.get() {
                        history.flush();
                    }
                },
            );
        }
        if !in_tray {
            window::show();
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
