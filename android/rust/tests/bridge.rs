//! The bridge driven the way the Kotlin app drives it, between two engines
//! over loopback. Never calls `save_settings`: it would write the real
//! config file.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use antarshare::config::Config;
use antarshare::model::{Shared, lock};
use antarshare::recv;
use antarshare_android::{
    ActionError, Arrival, DeliveryView, Engine, ItemView, Listener, TransferStatus,
};

/// Listeners in tests: Windows Firewall only asks about other addresses.
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// What Kotlin would have heard.
#[derive(Default)]
struct Heard {
    changed: Mutex<usize>,
    arrived: Mutex<Vec<Arrival>>,
    placed: Mutex<Vec<String>>,
}

impl Listener for Heard {
    fn changed(&self) {
        *lock(&self.changed) += 1;
    }
    fn arrived(&self, arrival: Arrival) {
        lock(&self.arrived).push(arrival);
    }
    fn placed(&self, paths: Vec<String>) {
        lock(&self.placed).extend(paths);
    }
}

struct Phone {
    shared: Arc<Shared>,
    engine: Arc<Engine>,
    heard: Arc<Heard>,
    port: u16,
    dir: tempfile::TempDir,
}

impl Phone {
    fn new(name: &str, adjust: impl FnOnce(&mut Config)) -> Phone {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config {
            uuid: format!("uuid-{name}"),
            name: name.into(),
            download_dir: dir.path().join("downloads"),
            ..Config::default()
        };
        adjust(&mut config);
        let shared = Shared::new(config);
        let port = recv::start_on(&shared, LOOPBACK, 0).unwrap();
        let heard = Arc::new(Heard::default());
        let engine = Engine::attach(shared.clone(), heard.clone());
        Phone {
            shared,
            engine,
            heard,
            port,
            dir,
        }
    }

    fn uuid(&self) -> String {
        self.shared.config().uuid
    }

    /// As if its announcement had arrived.
    fn sees(&self, other: &Phone) {
        let c = other.shared.config();
        self.shared.upsert_peer(
            &c.uuid,
            &c.name,
            "android",
            vec![SocketAddr::from(([127, 0, 0, 1], other.port))],
        );
    }
}

fn pair() -> (Phone, Phone) {
    pair_with(|_| {})
}

fn pair_with(bob_config: impl FnOnce(&mut Config)) -> (Phone, Phone) {
    let alice = Phone::new("alice", |_| {});
    let bob = Phone::new("bob", bob_config);
    alice.sees(&bob);
    bob.sees(&alice);
    (alice, bob)
}

fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn arrivals(p: &Phone) -> Vec<Arrival> {
    std::mem::take(&mut *lock(&p.heard.arrived))
}

#[test]
fn a_message_arrives_with_an_event_and_is_read_when_opened() {
    let (alice, bob) = pair();
    alice
        .engine
        .send_text(bob.uuid(), "  hello Bob  ".into())
        .unwrap();

    let arrival = wait_for("the arrival", || arrivals(&bob).into_iter().next());
    let Arrival::Message {
        name, text, uuid, ..
    } = arrival
    else {
        panic!("expected a message, got {arrival:?}");
    };
    assert_eq!((name.as_str(), text.as_str()), ("alice", "hello Bob"));
    assert!(*lock(&bob.heard.changed) > 0);

    let row = |p: &Phone, uuid: &str| {
        p.engine
            .devices()
            .into_iter()
            .find(|d| d.uuid == uuid)
            .expect("listed")
    };
    assert_eq!(row(&bob, &uuid).unread, 1);
    bob.engine.open_conversation(uuid.clone());
    assert_eq!(row(&bob, &uuid).unread, 0);
    let chat = bob.engine.conversation(uuid.clone());
    assert_eq!(chat.unread_count, 1, "the divider still shows what was new");
    let [ItemView::Message(m)] = chat.items.as_slice() else {
        panic!("one message expected");
    };
    assert!(m.incoming);
    assert_eq!(m.when.day, "Today");

    // Found by search, with the word marked in Kotlin's (UTF-16) indices.
    let found = bob.engine.search(uuid.clone(), "bob".into());
    let [hit] = found.hits.as_slice() else {
        panic!("one result expected");
    };
    assert_eq!(hit.line, "hello Bob");
    let mark = &hit.marks[0];
    assert_eq!((mark.start, mark.end), (6, 9));
    assert!(bob.engine.search(uuid, "nothing".into()).hits.is_empty());

    // On Alice's side it becomes delivered.
    wait_for("delivered", || {
        let chat = alice.engine.conversation(bob.uuid());
        matches!(
            chat.items.as_slice(),
            [ItemView::Message(m)] if m.delivery == DeliveryView::Delivered
        )
        .then_some(())
    });
}

#[test]
fn received_files_are_reported_for_the_media_scanner_and_deleted_with_their_entry() {
    let (alice, bob) = pair();
    let src = alice.dir.path().join("notes.txt");
    std::fs::write(&src, b"some notes").unwrap();
    alice
        .engine
        .send_files(bob.uuid(), vec![src.to_string_lossy().into_owned()])
        .unwrap();

    let placed = wait_for("placed", || {
        let p = lock(&bob.heard.placed).clone();
        (!p.is_empty()).then_some(p)
    });
    let [path] = placed.as_slice() else {
        panic!("one file expected: {placed:?}");
    };
    let path = PathBuf::from(path);
    assert_eq!(std::fs::read(&path).unwrap(), b"some notes");

    let chat = bob.engine.conversation(alice.uuid());
    let [ItemView::Transfer(t)] = chat.items.as_slice() else {
        panic!("one transfer expected");
    };
    assert_eq!(t.status, TransferStatus::Done);
    assert_eq!((t.title.as_str(), t.kind.as_str()), ("notes.txt", "TXT"));
    assert!(t.incoming && t.opens_safely);
    assert!(
        arrivals(&bob)
            .iter()
            .any(|a| matches!(a, Arrival::Transfer { waiting: false, .. }))
    );

    lock(&bob.heard.placed).clear();
    bob.engine.delete_for_me(t.id.clone(), true).unwrap();
    assert!(!path.exists());
    assert_eq!(*lock(&bob.heard.placed), [path.to_string_lossy()]);
}

#[test]
fn an_incoming_transfer_waits_for_accept() {
    let (alice, bob) = pair_with(|c| c.ask_before_receiving = true);
    let src = alice.dir.path().join("photo.jpg");
    std::fs::write(&src, b"jpeg").unwrap();
    alice
        .engine
        .send_files(bob.uuid(), vec![src.to_string_lossy().into_owned()])
        .unwrap();

    let id = wait_for("the request", || {
        arrivals(&bob).into_iter().find_map(|a| match a {
            Arrival::Transfer {
                id, waiting: true, ..
            } => Some(id),
            _ => None,
        })
    });
    assert_eq!(
        bob.engine.transfer(id.clone()).unwrap().status,
        TransferStatus::Waiting
    );
    bob.engine.decide(id.clone(), true);
    wait_for("done", || {
        (bob.engine.transfer(id.clone())?.status == TransferStatus::Done).then_some(())
    });
}

#[test]
fn sending_to_an_offline_device_is_refused_in_plain_words() {
    let (alice, bob) = pair();
    let long_ago = Instant::now() - Duration::from_secs(3600);
    lock(&alice.shared.peers)
        .get_mut(&bob.uuid())
        .unwrap()
        .last_seen = Some(long_ago);
    match alice.engine.send_text(bob.uuid(), "hi".into()) {
        Err(ActionError::Refused { reason }) => assert_eq!(reason, "bob is offline"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(matches!(
        alice.engine.send_text("nobody".into(), "hi".into()),
        Err(ActionError::NotFound)
    ));
}
