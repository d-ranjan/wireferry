//! UI tests: keyboard behaviour, and screenshots rendered offscreen.

mod demo;

use std::path::PathBuf;
use std::time::Instant;

use egui::{Id, vec2};
use egui_software_backend::{ColorFieldOrder, EguiSoftwareRender};
use lanshare::config::Appearance;
use lanshare::model::lock;

use super::settings::{FirewallCheck, FirewallStatus, SettingsTab};
use super::{Action, App};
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
            .map(|m| m.text.clone())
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
        ("light-welcome", Appearance::Light, None, None),
        ("dark-welcome", Appearance::Dark, None, None),
        // A lone bubble must not stretch to fill the view.
        ("dark-single-bubble", Appearance::Dark, Some("media"), None),
        ("light-empty-chat", Appearance::Light, Some("mac"), None),
        ("light-messages", Appearance::Light, Some("design"), None),
        ("dark-messages", Appearance::Dark, Some("design"), None),
        // Not a settings tab: the "Clear conversation?" confirmation.
        ("dark-clear-confirm", Appearance::Dark, Some("office"), None),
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
        if let Some(tab) = settings {
            app.apply(vec![Action::OpenSettings], &[]);
            let draft = app.settings.as_mut().unwrap();
            draft.tab = tab;
            // Show the state with the button, whatever this PC's rules are.
            *lock(&app.firewall) = FirewallCheck {
                ports: Some((draft.discovery_port, draft.transfer_port)),
                status: FirewallStatus::NotAllowed,
                outcome: None,
            };
        }
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(1100.0, 720.0))
            .with_theme(egui_theme)
            .renderer(EguiSoftwareRender::new(ColorFieldOrder::Rgba))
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
