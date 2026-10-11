//! UI tests: keyboard and dialog behaviour, and screenshots rendered offscreen.

mod contacts;
mod cowork;
mod demo;
mod many;

use std::path::PathBuf;
use std::time::Instant;

use egui::{Id, vec2};
use egui_software_backend::{ColorFieldOrder, EguiSoftwareRender};
use lanshare::config::Appearance;
use lanshare::model::lock;

use super::settings::{FirewallStatus, SettingsTab};
use super::{App, overlays};
use demo::demo;

/// Enter sends; Alt+Enter and Shift+Enter start a new line instead.
#[test]
fn composer_enter_sends_and_alt_or_shift_enter_adds_a_line() {
    use egui::{Event, Key, Modifiers};
    let shared = demo(Appearance::Light);
    let mut app = App::new(shared.clone());
    app.selected = Some("mac".into()); // online, nothing exchanged yet
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui(|ui| app.show(ui));
    harness.run_steps(3);
    harness
        .ctx
        .memory_mut(|m| m.request_focus(Id::new(("composer", "mac"))));
    harness.run_steps(2);

    let sent = || -> Vec<String> {
        lock(&shared.messages)
            .iter()
            .filter(|m| m.peer_uuid == "mac")
            .map(|m| m.text())
            .collect()
    };
    harness.event(Event::Text("one".into()));
    harness.run_steps(1);
    harness.key_press_modifiers(Modifiers::ALT, Key::Enter);
    harness.run_steps(1);
    harness.event(Event::Text("two".into()));
    harness.run_steps(1);
    harness.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    harness.run_steps(1);
    harness.event(Event::Text("three".into()));
    harness.run_steps(1);
    assert!(sent().is_empty(), "new-line keys must not send");

    harness.key_press(Key::Enter);
    harness.run_steps(2);
    assert_eq!(
        sent(),
        ["one
two
three"]
    );
}

/// Dialog buttons only report what was pressed; closing Settings and
/// clearing a conversation happen in `App::apply`. (Save isn't pressed: it
/// writes the real configuration file.)
#[test]
fn dialog_buttons_close_settings_and_clear_a_conversation() {
    use egui_kittest::kittest::Queryable;
    use lanshare::model::Delivery;

    let shared = demo(Appearance::Light);
    let mut app = App::new(shared.clone());
    app.selected = Some("design".into());
    app.open_settings();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(3);
    harness.get_by_label("Cancel").click();
    harness.run_steps(2);
    assert!(harness.state().settings.is_none(), "Cancel closes Settings");

    harness.state_mut().confirm_clear = Some(("design".into(), "Design Laptop".into()));
    harness.run_steps(2);
    let clear = format!("{}  Clear", egui_phosphor::regular::TRASH);
    harness.get_by_label(&clear).click();
    harness.run_steps(2);
    assert!(harness.state().confirm_clear.is_none(), "the dialog closes");
    assert!(
        lock(&shared.transfers)
            .iter()
            .all(|t| t.peer_uuid != "design")
    );
    // A message still being sent is kept.
    let left: Vec<Delivery> = lock(&shared.messages)
        .iter()
        .filter(|m| m.peer_uuid == "design")
        .map(|m| m.delivery())
        .collect();
    assert_eq!(left, [Delivery::Sending]);
}

/// The ✕ closes Settings; Quit asks first while transfers run. (Neither Save
/// nor Quit itself is pressed.)
#[test]
fn settings_close_and_quit_asks_while_transfers_run() {
    use egui_kittest::kittest::Queryable;

    let shared = demo(Appearance::Light);
    let mut app = App::new(shared.clone());
    app.open_settings();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(3);
    harness.get_by_label("Close").click();
    harness.run_steps(2);
    assert!(harness.state().settings.is_none(), "the ✕ closes Settings");

    let running = shared.running_transfers();
    assert!(running > 0, "the demo has transfers running");
    harness.get_by_label("Quit LANShare").click();
    // A few frames: the dialog takes input once it is the top one.
    harness.run_steps(5);
    assert_eq!(harness.state().confirm_quit, Some(running));
    harness.get_by_label("Quit LANShare?");
    harness.get_by_label("Cancel").click();
    harness.run_steps(2);
    assert_eq!(harness.state().confirm_quit, None);
}

/// Quit asks even when nothing is running.
#[test]
fn quit_always_asks() {
    use egui_kittest::kittest::Queryable;
    use lanshare::model::Status;

    let shared = demo(Appearance::Light);
    for t in lock(&shared.transfers).iter() {
        if !t.status().is_finished() {
            t.set_status(Status::Cancelled);
        }
    }
    assert_eq!(shared.running_transfers(), 0);
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), App::new(shared));
    harness.run_steps(3);
    harness.get_by_label("Quit LANShare").click();
    harness.run_steps(5);
    assert_eq!(harness.state().confirm_quit, Some(0));
    harness.get_by_label_contains("Until you start it again");
    harness.get_by_label("Cancel").click();
    harness.run_steps(2);
    assert_eq!(harness.state().confirm_quit, None);
}

/// Delete for me on a received file offers to delete the file too; by
/// default it stays on disk, and the bubble goes from this PC only.
#[test]
fn delete_for_me_keeps_a_received_file_unless_asked() {
    use egui_kittest::kittest::Queryable;
    use lanshare::model::{Direction, Status, Transfer};

    let shared = demo(Appearance::Light);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("report.pdf");
    std::fs::write(&file, b"pdf").unwrap();
    let received = |id: &str| {
        let t = Transfer::new(
            id.into(),
            "office".into(),
            Direction::Incoming,
            "report.pdf".into(),
            Vec::new(),
        );
        t.set_placed(vec![file.clone()]);
        t.set_status(Status::Done);
        lock(&shared.transfers).push(t.clone());
        t
    };

    for (id, tick) in [("kept", false), ("gone", true)] {
        let t = received(id);
        let mut app = App::new(shared.clone());
        app.selected = Some("office".into());
        app.confirm_delete = Some(overlays::DeleteRequest::new(
            overlays::DeleteTarget::Transfer(t),
            false,
        ));
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(1100.0, 720.0))
            .build_ui_state(|ui, app: &mut App| app.show(ui), app);
        harness.run_steps(5);
        harness.get_by_label("Delete for me?");
        if tick {
            harness
                .get_by_label("Also delete the file from this PC")
                .click();
            harness.run_steps(2);
        }
        let delete = format!("{}  Delete for me", egui_phosphor::regular::TRASH);
        harness.get_by_label(&delete).click();
        harness.run_steps(3);
        assert!(harness.state().confirm_delete.is_none());
        assert!(
            !lock(&shared.transfers).iter().any(|t| t.id == id),
            "{id}: removed from the chat"
        );
        assert_eq!(file.exists(), !tick, "{id}: the file");
    }
}

/// Ctrl+F opens search, typing finds the message, clicking the result shows
/// it in the conversation, and Esc closes search.
#[test]
fn search_finds_a_message_and_jumps_to_it() {
    use egui::{Event, Key, Modifiers};
    use egui_kittest::kittest::Queryable;

    let shared = demo(Appearance::Light);
    let mut app = App::new(shared.clone());
    app.selected = Some("design".into());
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(3);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::F);
    harness.run_steps(3);
    assert!(harness.state().search.is_some(), "Ctrl+F opens search");

    harness.event(Event::Text("FONTS licensed".into()));
    harness.run_steps(3);
    // The result's text starts with "You: " (the chat shows the message without it).
    harness.get_by_label_contains("You: Here you go").click();
    harness.run_steps(2);
    let jump = harness
        .state()
        .jump
        .as_ref()
        .expect("clicking a result shows it");
    assert!(jump.id.starts_with("design-Here you go"));

    harness.key_press_modifiers(Modifiers::COMMAND, Key::F);
    harness.run_steps(2);
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert!(harness.state().search.is_none(), "Esc closes search");
}

#[test]
fn the_about_page_names_the_version_and_the_author() {
    use egui_kittest::kittest::Queryable;

    let shared = demo(Appearance::Light);
    let mut app = App::new(shared);
    app.selected = Some("office".into());
    app.open_settings();
    let settings = app.settings.as_mut().unwrap();
    settings.tab = SettingsTab::About;
    // A name typed on General but not saved yet.
    settings.draft.name = "Renamed PC".into();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(3);
    harness.get_by_label(&format!("Version {}", lanshare::VERSION));
    harness.get_by_label("Made by D.Ranjan");
    harness.get_by_label("Renamed PC");
}

/// Renders the UI offscreen to PNGs with the app's own CPU renderer.
/// `cargo test --bin lanshare screenshots -- --ignored`
#[test]
#[ignore = "writes PNGs; run on demand"]
fn screenshots() {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
    std::fs::create_dir_all(&out).unwrap();
    let cases = [
        ("light-chat", Appearance::Light, Some("office"), None),
        ("dark-chat", Appearance::Dark, Some("office"), None),
        (
            "light-settings-general",
            Appearance::Light,
            Some("office"),
            Some(SettingsTab::General),
        ),
        (
            "dark-settings-network",
            Appearance::Dark,
            Some("office"),
            Some(SettingsTab::Network),
        ),
        (
            "light-settings-appearance",
            Appearance::Light,
            Some("office"),
            Some(SettingsTab::Appearance),
        ),
        (
            "dark-settings-receiving",
            Appearance::Dark,
            Some("office"),
            Some(SettingsTab::Receiving),
        ),
        (
            "light-settings-about",
            Appearance::Light,
            Some("office"),
            Some(SettingsTab::About),
        ),
        ("light-welcome", Appearance::Light, None, None),
        ("dark-welcome", Appearance::Dark, None, None),
        // A lone bubble must not stretch to fill the view.
        ("dark-single-bubble", Appearance::Dark, Some("media"), None),
        ("light-empty-chat", Appearance::Light, Some("mac"), None),
        ("light-messages", Appearance::Light, Some("design"), None),
        ("dark-messages", Appearance::Dark, Some("design"), None),
        // Not a settings tab: the "Clear conversation?" confirmation.
        ("dark-clear-confirm", Appearance::Dark, Some("office"), None),
        // Not a settings tab: the Send to many dialog, two devices ticked.
        (
            "light-send-to-many",
            Appearance::Light,
            Some("office"),
            None,
        ),
    ];
    for (file, appearance, selected, settings) in cases {
        let shared = demo(appearance);
        let egui_theme = if appearance == Appearance::Dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        let mut app = App::new(shared.clone());
        app.selected = selected.map(String::from);
        if selected.is_none() {
            // Otherwise the pending request would open its conversation.
            app.alerted
                .extend(lock(&shared.transfers).iter().map(|t| t.id.clone()));
        }
        if file == "dark-clear-confirm" {
            app.confirm_clear = Some(("office".into(), "Office Desktop".into()));
        }
        if file == "light-send-to-many" {
            app.many = Some(super::many::SendToMany {
                picked: ["office", "mac"].map(String::from).into(),
                text: "Meeting moved to 3 pm".into(),
                paths: vec![PathBuf::from("C:/Users/DR/Documents/Agenda.docx")],
                ..Default::default()
            });
        }
        if let Some(tab) = settings {
            app.open_settings();
            let window = app.settings.as_mut().unwrap();
            window.tab = tab;
            // Show the state with the button, whatever this PC's rules are.
            let ports = (window.draft.discovery_port, window.draft.transfer_port);
            app.firewall.set(ports, FirewallStatus::NotAllowed);
        }
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(1100.0, 720.0))
            .with_theme(egui_theme)
            // Without the cache, like the app (see main.rs).
            .renderer(EguiSoftwareRender::new(ColorFieldOrder::Rgba).with_caching(false))
            .build_ui(|ui| app.show(ui));
        // Long renders can exceed the peer timeout; mark everyone fresh.
        for p in lock(&shared.peers)
            .values_mut()
            .filter(|p| p.uuid != "media")
        {
            p.last_seen = Some(Instant::now());
        }
        harness.run_steps(6);
        harness
            .render()
            .unwrap()
            .save(out.join(format!("{file}.png")))
            .unwrap();
    }
}

/// Delete for everyone asks first: Cancel keeps everything, Delete for
/// everyone closes the dialog and goes ahead.
#[test]
fn deleting_a_message_asks_for_confirmation() {
    use egui_kittest::kittest::Queryable;

    use super::overlays::{DeleteRequest, DeleteTarget};

    let shared = demo(Appearance::Light);
    let message = lock(&shared.messages)
        .iter()
        .find(|m| m.peer_uuid == "design" && m.direction == lanshare::model::Direction::Outgoing)
        .cloned()
        .expect("the demo has a sent message");
    let mut app = App::new(shared.clone());
    app.selected = Some("design".into());
    app.confirm_delete = Some(DeleteRequest::new(
        DeleteTarget::Message(message.clone()),
        true,
    ));
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(3);
    harness.get_by_label("Delete for everyone?");

    harness.get_by_label("Cancel").click();
    harness.run_steps(2);
    assert!(harness.state().confirm_delete.is_none());
    assert!(!message.is_deleted());

    harness.state_mut().confirm_delete =
        Some(DeleteRequest::new(DeleteTarget::Message(message), true));
    harness.run_steps(3);
    let delete = format!("{}  Delete for everyone", egui_phosphor::regular::TRASH);
    harness.get_by_label(&delete).click();
    harness.run_steps(2);
    assert!(
        harness.state().confirm_delete.is_none(),
        "the dialog closes"
    );
}
