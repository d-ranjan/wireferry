//! Send to many: which devices can be ticked, and what Send does.

use std::path::PathBuf;

use egui::vec2;
use egui_kittest::kittest::Queryable;
use lanshare::config::Appearance;
use lanshare::model::lock;
use lanshare::secure::Identity;

use super::super::contacts::contacts;
use super::super::many::{Choice, SendToMany, choices, sending_text, shown};
use super::App;
use super::demo::demo;

fn rows<'a>(list: &[Choice<'a>]) -> Vec<(&'a str, Option<&'static str>)> {
    list.iter()
        .map(|c| (c.contact.uuid.as_str(), c.unavailable))
        .collect()
}

#[test]
fn contacts_come_first_and_devices_that_cant_be_sent_to_last_in_each_group() {
    let shared = demo(Appearance::Light);
    let list = contacts(&shared);
    let got = rows(&choices(&list));
    // Contacts: office and pixel (in the device list's order), then media (offline).
    let mut first: Vec<_> = got[..2].to_vec();
    first.sort();
    assert_eq!(first, [("office", None), ("pixel", None)]);
    assert_eq!(got[2], ("media", Some("Offline")));
    let mut rest: Vec<_> = got[3..].to_vec();
    rest.sort();
    assert_eq!(rest, [("design", None), ("mac", None)]);
}

#[test]
fn rows_agree_with_what_can_be_sent() {
    let shared = demo(Appearance::Light);
    // "mac" shows a different key than the one remembered; "design" a newer protocol.
    assert!(shared.trust.check("mac", &Identity::generate().public));
    assert!(!shared.trust.check("mac", &Identity::generate().public));
    if let Some(p) = lock(&shared.peers).get_mut("design") {
        p.protocol = Some(u32::MAX);
    }
    let list = contacts(&shared);
    let list = choices(&list);
    for choice in &list {
        assert_eq!(
            choice.unavailable.is_some(),
            choice.contact.cannot_send().is_some(),
            "{}",
            choice.contact.name
        );
    }
    let why = |uuid: &str| {
        list.iter()
            .find(|c| c.contact.uuid == uuid)
            .unwrap()
            .unavailable
    };
    assert_eq!(why("mac"), Some("Needs confirming"));
    assert_eq!(why("design"), Some("Has a newer LANShare"));
}

#[test]
fn only_ticked_devices_that_can_be_reached_are_sent_to() {
    let shared = demo(Appearance::Light);
    let list = contacts(&shared);
    let mut dialog = SendToMany::default();
    assert!(!dialog.can_send(&list), "nobody ticked");
    dialog.picked = ["office", "media", "mac"].map(String::from).into();
    assert!(!dialog.can_send(&list), "nothing to send");
    dialog.text = "  \n ".into();
    assert!(!dialog.can_send(&list), "only spaces");
    dialog.add_paths(vec![PathBuf::from("a.txt"), PathBuf::from("a.txt")]);
    assert_eq!(dialog.paths, [PathBuf::from("a.txt")], "added once");
    assert!(dialog.can_send(&list));
    // The offline one is left out.
    let mut to: Vec<&str> = dialog
        .targets(&list)
        .iter()
        .map(|c| c.uuid.as_str())
        .collect();
    to.sort();
    assert_eq!(to, ["mac", "office"]);
    dialog.picked = ["media".to_string()].into();
    assert!(!dialog.can_send(&list), "only an offline device");
}

#[test]
fn devices_that_cant_be_sent_to_are_folded_unless_searched_for() {
    let shared = demo(Appearance::Light);
    let list = contacts(&shared);
    let list = choices(&list);
    let ids = |rows: Vec<&Choice>| -> Vec<String> {
        let mut ids: Vec<String> = rows.iter().map(|c| c.contact.uuid.clone()).collect();
        ids.sort();
        ids
    };

    // "media" is offline: folded away, and counted.
    let (rows, folded) = shown(&list, "", false);
    assert_eq!(ids(rows), ["design", "mac", "office", "pixel"]);
    assert_eq!(folded, 1);
    let (rows, folded) = shown(&list, "", true);
    assert_eq!(rows.len(), 5);
    assert_eq!(folded, 0);

    // A search shows every match, also one that can't be sent to.
    let (rows, folded) = shown(&list, " MEDIA ", false);
    assert_eq!(ids(rows), ["media"]);
    assert_eq!(folded, 0);
    let (rows, _) = shown(&list, "desk", false);
    assert_eq!(ids(rows), ["office"]);
    let (rows, folded) = shown(&list, "nothing like it", false);
    assert!(rows.is_empty());
    assert_eq!(folded, 0);
}

/// Select all ticks only the devices the search shows; ticks made before
/// the search stay.
#[test]
fn select_all_ticks_only_what_the_search_shows() {
    let shared = demo(Appearance::Light);
    let mut app = App::new(shared);
    app.many = Some(SendToMany {
        picked: ["mac".to_string()].into(),
        filter: "top".into(), // Office Desktop, Design Laptop
        ..Default::default()
    });
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(5);
    harness.get_by_label("Select all").click();
    harness.run_steps(2);
    let picked = |app: &App| {
        let mut p: Vec<String> = app.many.as_ref().unwrap().picked.iter().cloned().collect();
        p.sort();
        p
    };
    assert_eq!(picked(harness.state()), ["design", "mac", "office"]);
    harness.get_by_label("Select none").click();
    harness.run_steps(2);
    assert_eq!(picked(harness.state()), ["mac"]);
}

#[test]
fn the_toast_counts_devices() {
    assert_eq!(sending_text(1), "Sending to 1 device");
    assert_eq!(sending_text(4), "Sending to 4 devices");
}

/// The button opens the dialog; Select all ticks every device that can be
/// sent to, and Send gives each of them the message in its own conversation.
#[test]
fn send_to_many_sends_one_copy_to_each_ticked_device() {
    let shared = demo(Appearance::Light);
    let mut app = App::new(shared.clone());
    app.selected = Some("office".into());
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(3);
    let button = format!("{}  Send to many", egui_phosphor::regular::USERS_THREE);
    harness.get_by_label(&button).click();
    // A few frames: the dialog takes input once it is the top one.
    harness.run_steps(5);
    assert!(harness.state().many.is_some());

    harness.get_by_label("Select all").click();
    harness.run_steps(2);
    let mut picked: Vec<String> = harness
        .state()
        .many
        .as_ref()
        .unwrap()
        .picked
        .iter()
        .cloned()
        .collect();
    picked.sort();
    assert_eq!(
        picked,
        ["design", "mac", "office", "pixel"],
        "not the offline one"
    );
    // Untick one again.
    harness.get_by_label("Pixel Studio").click();
    harness.run_steps(2);
    harness.state_mut().many.as_mut().unwrap().text = "Lunch at one".into();
    harness.run_steps(2);

    let before = |peer: &str| {
        lock(&shared.messages)
            .iter()
            .filter(|m| m.peer_uuid == peer && m.text() == "Lunch at one")
            .count()
    };
    let send = format!("{}  Send", egui_phosphor::regular::PAPER_PLANE_RIGHT);
    harness.get_by_label(&send).click();
    harness.run_steps(2);
    assert!(harness.state().many.is_none(), "the dialog closes");
    for peer in ["design", "mac", "office"] {
        assert_eq!(before(peer), 1, "{peer} gets one copy");
    }
    for peer in ["pixel", "media"] {
        assert_eq!(before(peer), 0, "{peer} gets nothing");
    }
    let toast = harness.state().toast.as_ref().map(|(t, _)| t.clone());
    assert_eq!(toast.as_deref(), Some("Sending to 3 devices"));
}

/// Files dropped while the dialog is open are added to it, not sent to the
/// selected conversation.
#[test]
fn dropped_files_go_into_the_open_dialog() {
    let shared = demo(Appearance::Light);
    let mut app = App::new(shared.clone());
    app.selected = Some("office".into());
    app.many = Some(SendToMany::default());
    let mut harness = egui_kittest::Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(3);
    let transfers = lock(&shared.transfers).len();
    harness.input_mut().dropped_files.push(egui::DroppedFile {
        path: Some(PathBuf::from("C:/nowhere/report.pdf")),
        ..Default::default()
    });
    harness.run_steps(2);
    let paths = &harness.state().many.as_ref().unwrap().paths;
    assert_eq!(paths, &[PathBuf::from("C:/nowhere/report.pdf")]);
    assert_eq!(lock(&shared.transfers).len(), transfers, "nothing sent yet");
    harness.get_by_label("report.pdf");
    harness.get_by_label("Remove").click();
    harness.run_steps(2);
    assert!(harness.state().many.as_ref().unwrap().paths.is_empty());
}
