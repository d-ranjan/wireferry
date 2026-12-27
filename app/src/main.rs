#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod libraries;
mod ui;

use wireferry::config::{Config, profile};
use wireferry::model::Shared;
use wireferry::{autostart, discovery, firewall, instance, logging, recv, tray};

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

    // One WireFerry per profile: a second start shows the running one.
    if !instance::claim(profile.as_deref()) {
        if !in_tray {
            instance::show_running(profile.as_deref());
        }
        return;
    }

    logging::init();
    logging::log_crashes("main", |log| {
        let mut text = format!("{} ran into a problem and has to close.", wireferry::NAME);
        if let Some(log) = log {
            text += &format!("\n\nThe details are in {}", log.display());
        }
        let _ = rfd::MessageDialog::new()
            .set_title(wireferry::NAME)
            .set_description(text)
            .set_level(rfd::MessageLevel::Error)
            .show();
    });
    log::info!(
        "WireFerry {} (Slint UI) starting on {}{}",
        wireferry::VERSION,
        logging::os_version(),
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
    // Start at sign-in: switched on once, at the first run (not for profiles,
    // which are for testing, nor for a program that isn't installed, which
    // people may only be trying out).
    // Tried again at the next start if it fails (a Mac runs it from the
    // disk image first).
    if profile.is_none() && !config.autostart_default_applied && autostart::is_installed() {
        match autostart::set(true) {
            Ok(()) => {
                log::info!("start at sign-in switched on (first run)");
                config.autostart_default_applied = true;
                config.save();
            }
            Err(e) => log::warn!("couldn't switch on start at sign-in: {e}"),
        }
    }
    #[cfg(target_os = "linux")]
    match autostart::refresh() {
        Ok(true) => log::info!("start at sign-in now starts this program"),
        Ok(false) => {}
        Err(e) => log::warn!("couldn't update start at sign-in: {e}"),
    }
    let _ = std::fs::create_dir_all(&config.download_dir);
    recv::clean_staging(&config.download_dir, recv::KEEP_PARTIALS);
    let shared = Shared::open(config);
    shared.enable_sound();
    wireferry::history::init(&shared);
    wireferry::apply_ports(&shared);
    wireferry::cowork::init(&shared);

    // Distinct titles let each profile's window be found (see `window::attach`).
    let title = match &profile {
        Some(p) => format!("{} ({p})", wireferry::NAME),
        None => wireferry::NAME.to_string(),
    };
    let tray = tray::start(shared.clone(), profile.as_deref(), &title);

    #[cfg(target_os = "linux")]
    libraries::load_missing();
    if let Err(e) = ui::run(shared.clone(), &title, in_tray, tray.is_some()) {
        log::error!("couldn't open the window: {e}");
        eprintln!("{} couldn't open its window: {e}", wireferry::NAME);
        let _ = rfd::MessageDialog::new()
            .set_title(wireferry::NAME)
            .set_description(format!("{} couldn't open its window: {e}", wireferry::NAME))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
    // Store anything changed in the last moments before the window closed.
    if let Some(history) = shared.history.get() {
        history.flush();
    }
    drop(tray);
}
