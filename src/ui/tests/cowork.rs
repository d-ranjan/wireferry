//! Shared folders in the UI, with a real second PC on loopback: the request
//! shows as a banner, Accept asks where the folder goes, the folder shows as a
//! chip, and its panel lists the files.

use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_phosphor::regular as icon;
use lanshare::config::{Appearance, Config};
use lanshare::cowork::{Engine, Tuning};
use lanshare::model::Shared;
use lanshare::recv;

use crate::ui::App;

/// Listeners in tests: Windows Firewall only asks about other addresses.
const LOOPBACK: std::net::IpAddr = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

pub(super) struct Node {
    pub(super) shared: std::sync::Arc<lanshare::model::Shared>,
    engine: std::sync::Arc<Engine>,
    pub(super) port: u16,
    dir: tempfile::TempDir,
}

pub(super) fn node(name: &str) -> Node {
    let dir = tempfile::tempdir().unwrap();
    let shared = Shared::new(Config {
        uuid: format!("uuid-{name}"),
        name: name.into(),
        download_dir: dir.path().join("downloads"),
        offline_after: 3600,
        appearance: Appearance::Light,
        ..Config::default()
    });
    let port = recv::start_on(&shared, LOOPBACK, 0).unwrap();
    let engine = Engine::start(
        &shared,
        None,
        Tuning {
            settle: Duration::from_millis(100),
            ..Tuning::default()
        },
    )
    .unwrap();
    Node {
        shared,
        engine,
        port,
        dir,
    }
}

/// `a` sees `b` on the network.
pub(super) fn meet(a: &Node, b: &Node) {
    a.shared.upsert_peer(
        &b.shared.config().uuid,
        &b.shared.config().name,
        "windows",
        vec![SocketAddr::from(([127, 0, 0, 1], b.port))],
    );
}

fn know(a: &Node, b: &Node) {
    meet(a, b);
    a.shared
        .trust
        .add_contact(&b.shared.config().uuid, &b.shared.identity.public);
}

/// Step the UI until `done` holds (the engine works on its own threads).
pub(super) fn until(
    harness: &mut egui_kittest::Harness<'_, App>,
    what: &str,
    done: impl Fn(&App) -> bool,
) {
    let start = Instant::now();
    while !done(harness.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(30));
        harness.step();
    }
}

#[test]
fn a_request_is_accepted_into_a_chosen_folder_and_shows_up_as_a_chip() {
    let (ana, ben) = (node("Ana"), node("Ben"));
    know(&ana, &ben);
    know(&ben, &ana);
    let shared_dir = ana.dir.path().join("Reports");
    fs::create_dir_all(&shared_dir).unwrap();
    fs::write(shared_dir.join("one.txt"), b"first").unwrap();
    ana.engine.share("uuid-Ben", &shared_dir).unwrap();

    let mut app = App::new(ben.shared.clone());
    app.alerted.clear();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(3);

    // The request opens Ana's conversation with a banner.
    until(&mut harness, "the banner", |app| {
        app.selected.as_deref() == Some("uuid-Ana")
            && app
                .shared
                .cowork
                .get()
                .is_some_and(|e| !e.requests("uuid-Ana").is_empty())
    });
    harness.run_steps(2);
    harness.get_by_label_contains("wants to work on Reports together");
    harness
        .get_by_label(&format!("{}  Accept", icon::CHECK))
        .click();
    harness.run_steps(3);

    // Accept asks where the folder goes (not Documents: this is a test).
    harness.get_by_label_contains("shares this folder with you");
    let target = ben.dir.path().join("Copy of Reports");
    harness.state_mut().cowork.accept.as_mut().unwrap().path = target.clone();
    harness.run_steps(2);
    harness.get_by_label("Accept").click();
    harness.run_steps(3);

    // The folder shows as a chip, and the files arrive.
    until(&mut harness, "the files", |_| {
        fs::read(target.join("one.txt")).ok().as_deref() == Some(b"first".as_slice())
    });
    until(&mut harness, "the chip", |app| {
        app.shared.cowork.get().is_some_and(|e| {
            e.folders_with("uuid-Ana")
                .first()
                .is_some_and(|f| f.pending() == 0)
        })
    });
    harness.run_steps(3);
    harness.get_by_label_contains("Reports · ").click();
    harness.run_steps(3);
    assert!(
        harness.state().cowork.panel.is_some(),
        "clicking the chip opens its panel"
    );
    harness.get_by_label_contains("one.txt");
    harness.get_by_label_contains("Open folder");

    // Stopping asks first.
    harness
        .get_by_label(&format!("{}  Stop sharing", icon::LINK_BREAK))
        .click();
    harness.run_steps(3);
    assert!(harness.state().cowork.stop.is_some());
    harness.get_by_label_contains("The files stay where they are");
    harness.get_by_label("Cancel").click();
    harness.run_steps(2);
    assert!(harness.state().cowork.stop.is_none());
    assert_eq!(ben.engine.folders_with("uuid-Ana").len(), 1);
    assert!(Path::new(&target).join("one.txt").exists());
}
