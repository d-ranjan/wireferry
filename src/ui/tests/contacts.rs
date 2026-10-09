//! Contacts and confirming keys, with a real second PC on loopback.

use std::net::SocketAddr;
use std::sync::Arc;

use egui::{Event, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use egui_phosphor::regular as icon;
use lanshare::model::{Shared, lock};
use lanshare::secure::pairing::format_number;
use lanshare::secure::{DeviceTrust, PairingState};
use lanshare::send::{self, Target};

use super::cowork::{meet, node, until};
use crate::ui::contacts::contacts;
use crate::ui::{Action, App};

fn window(shared: &Arc<Shared>, selected: &str) -> Harness<'static, App> {
    let mut app = App::new(shared.clone());
    app.alerted.clear();
    app.selected = Some(selected.into());
    let mut harness = Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run_steps(3);
    harness
}

fn state(app: &App, peer: &str) -> Option<PairingState> {
    lock(&app.shared.pairings).get(peer).map(|p| p.state())
}

#[test]
fn typing_the_shown_number_confirms_both_keys() {
    let (ana, ben) = (node("Ana"), node("Ben"));
    meet(&ana, &ben);
    meet(&ben, &ana);
    let mut asking = window(&ana.shared, "uuid-Ben");
    let mut asked = window(&ben.shared, "uuid-Ana");

    send::pair(
        &ana.shared,
        Target {
            uuid: "uuid-Ben".into(),
            name: "Ben".into(),
            addrs: vec![SocketAddr::from(([127, 0, 0, 1], ben.port))],
        },
    );

    // Ben's PC shows a number.
    until(&mut asked, "the number", |app| {
        matches!(state(app, "uuid-Ana"), Some(PairingState::Showing(_)))
    });
    let Some(PairingState::Showing(number)) = state(asked.state(), "uuid-Ana") else {
        unreachable!()
    };
    asked.run_steps(2);
    asked.get_by_label_contains("Ana wants to confirm this PC");
    asked.get_by_label(&format_number(number));

    // Ana types it; a wrong one first.
    until(&mut asking, "the number field", |app| {
        matches!(state(app, "uuid-Ben"), Some(PairingState::Typing { .. }))
    });
    asking.run_steps(2);
    asking.get_by_label_contains("Confirm Ben");
    asking.event(Event::Text(format!("{:06}", (number + 1) % 1_000_000)));
    asking.run_steps(2);
    until(&mut asking, "the wrong number", |app| {
        matches!(
            state(app, "uuid-Ben"),
            Some(PairingState::Typing { wrong: true, .. })
        )
    });
    asking.run_steps(2);
    asking.get_by_label_contains("That's not the number. 2 tries left.");
    asking.event(Event::Text(format_number(number)));
    asking.run_steps(2);

    // Both dialogs close, and both PCs say so.
    until(&mut asking, "trust here", |app| {
        state(app, "uuid-Ben") == Some(PairingState::Confirmed)
    });
    until(&mut asked, "trust there", |app| {
        state(app, "uuid-Ana") == Some(PairingState::Confirmed)
    });
    asking.run_steps(3);
    asked.run_steps(3);
    assert!(asking.query_by_label_contains("Confirm Ben").is_none());
    assert!(
        asked
            .query_by_label_contains("Ana wants to confirm this PC")
            .is_none()
    );
    let toast = |h: &Harness<'_, App>| h.state().toast.as_ref().map(|(text, _)| text.clone());
    assert_eq!(toast(&asking).as_deref(), Some("Ben is confirmed"));
    assert_eq!(toast(&asked).as_deref(), Some("Ana is confirmed"));
    // Confirming a key doesn't make anyone a contact.
    assert_eq!(ana.shared.trust.state("uuid-Ben"), DeviceTrust::Remembered);
    assert_eq!(ben.shared.trust.state("uuid-Ana"), DeviceTrust::Remembered);
}

/// Add to contacts on one PC, Accept in the banner on the other: both list
/// each other under Contacts.
#[test]
fn a_contact_request_is_accepted_in_the_conversation() {
    let (ana, ben) = (node("Ana"), node("Ben"));
    meet(&ana, &ben);
    meet(&ben, &ana);
    let mut asking = window(&ana.shared, "uuid-Ben");
    let mut asked = window(&ben.shared, "uuid-Ana");
    assert!(asking.query_by_label_contains("CONTACTS").is_none());
    asking.get_by_label("ON THE NETWORK · 1 ONLINE");

    // The header's "Add to contacts" button.
    let (ctx, list) = (asking.ctx.clone(), contacts(&ana.shared));
    asking
        .state_mut()
        .apply(vec![Action::AddContact("uuid-Ben".into())], &list, &ctx);
    until(&mut asking, "the request to go out", |app| {
        lock(&app.shared.contact_requests).contains_key("uuid-Ben")
    });
    asking.run_steps(2);
    asking.get_by_label_contains("Waiting for Ben to accept");

    until(&mut asked, "the request to arrive", |app| {
        lock(&app.shared.contact_requests).contains_key("uuid-Ana")
    });
    asked.run_steps(2);
    asked.get_by_label_contains("Ana wants to add you to contacts");
    asked
        .get_by_label(&format!("{}  Accept", icon::CHECK))
        .click();
    asked.run_steps(2);

    until(&mut asked, "Ana as a contact", |app| {
        app.shared.trust.is_contact("uuid-Ana")
    });
    until(&mut asking, "Ben as a contact", |app| {
        app.shared.trust.is_contact("uuid-Ben")
    });
    asking.run_steps(3);
    asked.run_steps(3);
    asking.get_by_label("CONTACTS · 1 ONLINE");
    asked.get_by_label("CONTACTS · 1 ONLINE");
    assert!(asking.query_by_label_contains("Waiting for Ben").is_none());
    assert!(asked.query_by_label_contains("wants to add you").is_none());
}
