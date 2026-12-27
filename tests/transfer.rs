//! End-to-end tests: a real sender and receiver over loopback.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wireferry::config::{Config, Visibility};
use wireferry::media_list::MediaList;
use wireferry::model::{
    Delivery, Direction, Message, PendingContact, Shared, Status, Transfer, lock,
};
use wireferry::picked::{PickedFiles, PickedItem};
use wireferry::proto::{self, Frame, Header, Item};
use wireferry::secure::{self, DeviceTrust, Identity, PairingState, SecureStream};
use wireferry::send::{self, Target};
use wireferry::{recv, util};

/// Listeners in tests: Windows Firewall only asks about other addresses.
const LOOPBACK: std::net::IpAddr = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

struct Node {
    shared: Arc<Shared>,
    port: u16,
    _dir: tempfile::TempDir,
}

impl Node {
    fn new(name: &str, streams: u32) -> Node {
        Node::with(name, |c| c.streams = streams)
    }

    fn with(name: &str, adjust: impl FnOnce(&mut Config)) -> Node {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config {
            uuid: format!("uuid-{name}"),
            name: name.into(),
            download_dir: dir.path().join("downloads"),
            ..Config::default()
        };
        adjust(&mut config);
        Node::start(config, dir, |_| {})
    }

    fn start(config: Config, dir: tempfile::TempDir, prepare: impl FnOnce(&Shared)) -> Node {
        let shared = Shared::new(config);
        prepare(&shared);
        let port = recv::start_on(&shared, LOOPBACK, 0).unwrap();
        Node {
            shared,
            port,
            _dir: dir,
        }
    }

    fn download_root(&self) -> PathBuf {
        self.shared.config().download_dir
    }

    /// Where files from "alice" (the sender in most tests) are saved: each
    /// device has a folder of its own.
    fn downloads(&self) -> PathBuf {
        self.download_root().join("alice")
    }

    /// Names in alice's folder, plus any staging folder left in the download
    /// folder (those must never linger).
    fn download_names(&self) -> Vec<String> {
        let names = |dir: PathBuf| -> Vec<String> {
            fs::read_dir(dir)
                .map(|r| {
                    r.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut all = names(self.downloads());
        all.extend(
            names(self.download_root())
                .into_iter()
                .filter(|n| n.starts_with(".wireferry-incoming-")),
        );
        all.sort();
        all
    }

    /// What remains once what failed transfers received is no longer kept
    /// for resuming (a week later).
    fn left_after_restart(&self) -> Vec<String> {
        recv::clean_staging(&self.download_root(), Duration::ZERO);
        self.download_names()
    }

    fn target(&self) -> Target {
        let c = self.shared.config();
        Target {
            uuid: c.uuid,
            name: c.name,
            addrs: vec![SocketAddr::from(([127, 0, 0, 1], self.port))],
        }
    }

    /// Once it exists.
    fn incoming(&self, id: &str) -> Arc<Transfer> {
        wait_for(|| {
            lock(&self.shared.transfers)
                .iter()
                .find(|t| t.id == id)
                .cloned()
        })
    }
}

fn wait_for<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(120), "timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_finished(t: &Transfer) -> Status {
    wait_for(|| Some(t.status()).filter(|s| s.is_finished()))
}

/// Deterministic pseudo-random bytes (xorshift), so corruption is detectable.
fn write_random(path: &Path, len: usize, seed: u64) {
    let mut x = seed | 1;
    let mut data = Vec::with_capacity(len + 8);
    while data.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        data.extend_from_slice(&x.to_le_bytes());
    }
    data.truncate(len);
    fs::write(path, data).unwrap();
}

fn assert_same_tree(a: &Path, b: &Path) {
    let mut entries: Vec<_> = fs::read_dir(a).unwrap().map(|e| e.unwrap()).collect();
    entries.sort_by_key(|e| e.file_name());
    let count = fs::read_dir(b).unwrap().count();
    assert_eq!(
        entries.len(),
        count,
        "entry count differs in {}",
        b.display()
    );
    for e in entries {
        let other = b.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            assert!(other.is_dir(), "{} missing", other.display());
            assert_same_tree(&e.path(), &other);
        } else {
            assert!(
                fs::read(e.path()).unwrap() == fs::read(&other).unwrap(),
                "{} differs",
                other.display()
            );
        }
    }
}

#[test]
fn sends_a_folder_tree_over_parallel_streams() {
    let sender = Node::new("alice", 4);
    let receiver = Node::new("bob", 4);
    let src = tempfile::tempdir().unwrap();
    let root = src.path().join("project");
    fs::create_dir_all(root.join("sub/deeper")).unwrap();
    fs::create_dir_all(root.join("empty-dir")).unwrap();
    fs::write(root.join("empty.txt"), b"").unwrap();
    fs::write(root.join("sub/small.txt"), b"hello").unwrap();
    // Not a multiple of the chunk size, and big enough for 4 streams.
    write_random(&root.join("sub/deeper/big.bin"), 37 * 1024 * 1024 + 123, 7);
    write_random(&root.join("medium.bin"), 3 * 1024 * 1024 + 1, 9);
    let loose = src.path().join("loose.bin");
    write_random(&loose, 1000, 11);

    let t = send::send(
        &sender.shared,
        receiver.target(),
        vec![root.clone(), loose.clone()],
    );
    assert_eq!(wait_finished(&t), Status::Done);
    assert_eq!(t.snapshot().streams, 4);
    let incoming = receiver.incoming(&t.id);
    assert_eq!(wait_finished(&incoming), Status::Done);

    assert_same_tree(&root, &receiver.downloads().join("project"));
    assert_eq!(
        fs::read(&loose).unwrap(),
        fs::read(receiver.downloads().join("loose.bin")).unwrap()
    );
    // The receiver learned about the sender from the header.
    assert!(lock(&receiver.shared.peers).contains_key("uuid-alice"));
}

/// Send to many: the same files and message go to several devices at once,
/// each as a transfer and message of its own.
#[test]
fn the_same_files_go_to_several_devices_at_once() {
    let sender = Node::new("alice", 4);
    let receivers = [Node::new("bob", 4), Node::new("carol", 4)];
    let src = tempfile::tempdir().unwrap();
    let root = src.path().join("photos");
    fs::create_dir_all(root.join("day1")).unwrap();
    // Big enough for several streams to each device.
    write_random(&root.join("day1/big.bin"), 21 * 1024 * 1024 + 5, 3);
    fs::write(root.join("notes.txt"), b"seen both").unwrap();

    let sent: Vec<(Arc<Transfer>, Arc<Message>)> = receivers
        .iter()
        .map(|r| {
            let m = send::send_text(&sender.shared, r.target(), "For you all".into());
            (
                send::send(&sender.shared, r.target(), vec![root.clone()]),
                m,
            )
        })
        .collect();
    for ((t, m), receiver) in sent.iter().zip(&receivers) {
        assert_eq!(wait_finished(t), Status::Done);
        assert_eq!(wait_delivery(m), Delivery::Delivered);
        assert_eq!(wait_finished(&receiver.incoming(&t.id)), Status::Done);
        assert_same_tree(&root, &receiver.downloads().join("photos"));
        let got: Vec<String> = lock(&receiver.shared.messages)
            .iter()
            .map(|m| m.text())
            .collect();
        assert_eq!(got, ["For you all"]);
    }
    assert_ne!(sent[0].0.id, sent[1].0.id, "a transfer per device");
    assert_ne!(sent[0].1.id, sent[1].1.id, "a message per device");
}

#[test]
fn never_overwrites_existing_files() {
    let sender = Node::new("alice", 1);
    let receiver = Node::new("bob", 1);
    let src = tempfile::tempdir().unwrap();
    let file = src.path().join("report.pdf");
    fs::write(&file, b"new").unwrap();
    fs::create_dir_all(receiver.downloads()).unwrap();
    fs::write(receiver.downloads().join("report.pdf"), b"old").unwrap();

    let t = send::send(&sender.shared, receiver.target(), vec![file]);
    assert_eq!(wait_finished(&t), Status::Done);
    assert_eq!(wait_finished(&receiver.incoming(&t.id)), Status::Done);
    assert_eq!(
        fs::read(receiver.downloads().join("report.pdf")).unwrap(),
        b"old"
    );
    assert_eq!(
        fs::read(receiver.downloads().join("report (1).pdf")).unwrap(),
        b"new"
    );
}

/// From a device that only exists in this test.
fn raw(receiver: &Node) -> SecureStream {
    let tcp = TcpStream::connect(("127.0.0.1", receiver.port)).unwrap();
    secure::connect(tcp, &Identity::generate(), "mallory")
        .unwrap()
        .unwrap()
}

fn raw_header(items: Vec<Item>) -> Header {
    Header {
        transfer_id: "evil".into(),
        sender_uuid: "mallory".into(),
        sender_name: "mallory".into(),
        sender_os: String::new(),
        app_version: String::new(),
        sender_port: 0,
        stream: 0,
        streams: 1,
        items,
        resume_of: None,
        resume: None,
    }
}

#[test]
fn listener_moves_ports_and_never_falls_back() {
    let receiver = Node::new("bob", 1);
    let old = receiver.port;
    let current = || {
        receiver
            .shared
            .listen_port
            .load(std::sync::atomic::Ordering::Relaxed)
    };

    // A taken port is an error, not a silent switch (a firewall would block a random port).
    let blocker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = blocker.local_addr().unwrap().port();
    assert!(recv::restart_on(&receiver.shared, LOOPBACK, taken).is_err());
    assert_eq!(current(), old, "the old port keeps working");

    // Moving to a free port closes the old one and receives on the new one.
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert_eq!(
        recv::restart_on(&receiver.shared, LOOPBACK, free).unwrap(),
        free
    );
    wait_for(|| {
        TcpStream::connect(("127.0.0.1", old))
            .is_err()
            .then_some(())
    });

    let sender = Node::new("alice", 1);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("moved.txt");
    fs::write(&f, b"new port").unwrap();
    let target = Target {
        addrs: vec![SocketAddr::from(([127, 0, 0, 1], free))],
        ..receiver.target()
    };
    let t = send::send(&sender.shared, target, vec![f]);
    assert_eq!(wait_finished(&t), Status::Done);
    assert_eq!(
        fs::read(receiver.downloads().join("moved.txt")).unwrap(),
        b"new port"
    );
}

#[test]
fn falls_back_to_the_next_address_that_works() {
    let sender = Node::new("alice", 2);
    let receiver = Node::new("bob", 2);
    // An address nothing listens on (connection refused), then the real one.
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let target = Target {
        addrs: vec![dead, SocketAddr::from(([127, 0, 0, 1], receiver.port))],
        ..receiver.target()
    };
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("fallback.bin");
    write_random(&f, 20 << 20, 4); // big enough for several streams
    let t = send::send(&sender.shared, target, vec![f.clone()]);
    assert_eq!(wait_finished(&t), Status::Done);
    assert_eq!(
        fs::read(&f).unwrap(),
        fs::read(receiver.downloads().join("fallback.bin")).unwrap()
    );
}

fn wait_delivery(m: &Message) -> Delivery {
    wait_for(|| Some(m.delivery()).filter(|d| *d != Delivery::Sending))
}

#[test]
fn text_message_is_delivered() {
    let sender = Node::new("alice", 1);
    let receiver = Node::new("bob", 1);
    let text = "Hello Bob!
Second line, ünïcode ✓"
        .to_string();
    let m = send::send_text(&sender.shared, receiver.target(), text.clone());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);

    let got = lock(&receiver.shared.messages).first().cloned().unwrap();
    assert_eq!(got.text(), text);
    assert_eq!(got.direction, Direction::Incoming);
    assert_eq!(got.peer_uuid, "uuid-alice");
    assert!(!got.is_seen(), "a new message is unread");
    // The sender is now known to the receiver, so it can reply.
    assert!(lock(&receiver.shared.peers).contains_key("uuid-alice"));
}

#[test]
fn undelivered_message_can_be_retried_without_duplicates() {
    let sender = Node::new("alice", 1);
    let receiver = Node::new("bob", 1);
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let offline = Target {
        addrs: vec![dead],
        ..receiver.target()
    };
    let m = send::send_text(&sender.shared, offline, "Are you there?".into());
    assert!(matches!(wait_delivery(&m), Delivery::Failed(_)));
    assert!(lock(&receiver.shared.messages).is_empty());

    // Retry, then retry again as if the first acknowledgement had been lost.
    send::deliver(&sender.shared, m.clone(), receiver.target());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    send::deliver(&sender.shared, m.clone(), receiver.target());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    assert_eq!(
        lock(&receiver.shared.messages).len(),
        1,
        "same id, shown once"
    );
}

/// A WireFerry speaking another protocol is told so, instead of being dropped.
#[test]
fn other_protocol_versions_get_a_clear_answer() {
    let receiver = Node::new("bob", 1);
    let mut s = TcpStream::connect(("127.0.0.1", receiver.port)).unwrap();
    s.write_all(b"LANS").unwrap();
    s.write_all(&(proto::PROTOCOL + 1).to_be_bytes()).unwrap();
    let reply = proto::read_reply(&mut s).unwrap().unwrap_err();
    assert!(reply.starts_with(proto::VERSION_MISMATCH), "{reply}");
}

#[test]
fn empty_messages_are_refused() {
    let receiver = Node::new("bob", 1);
    let mut s = raw(&receiver);
    let message = proto::TextMessage {
        id: "x".into(),
        sender_uuid: "mallory".into(),
        sender_name: "mallory".into(),
        sender_os: String::new(),
        app_version: String::new(),
        sender_port: 0,
        text: "   ".into(),
    };
    proto::write_message(&mut s, &message).unwrap();
    assert!(proto::read_reply(&mut s).unwrap().is_err());
    assert!(lock(&receiver.shared.messages).is_empty());
}

#[test]
fn rejects_path_traversal() {
    let receiver = Node::new("bob", 1);
    let mut s = raw(&receiver);
    let header = raw_header(vec![Item::file("../escaped.txt", 1)]);
    proto::write_header(&mut s, &header).unwrap();
    let reply = proto::read_reply(&mut s).unwrap();
    assert!(reply.is_err(), "traversal must be refused");
    assert!(
        !receiver
            .downloads()
            .parent()
            .unwrap()
            .join("escaped.txt")
            .exists()
    );
}

#[test]
fn rejects_out_of_bounds_chunks_and_cleans_up() {
    let receiver = Node::new("bob", 1);
    let mut s = raw(&receiver);
    let header = raw_header(vec![Item::file("victim.bin", 10)]);
    proto::write_header(&mut s, &header).unwrap();
    assert_eq!(proto::read_reply(&mut s).unwrap(), Ok(()));
    let mut frame = [0u8; proto::FRAME_LEN];
    Frame {
        item: 0,
        offset: 8,
        len: 4,
    }
    .encode(&mut frame);
    s.write_all(&frame).unwrap();
    s.write_all(&[0; 4]).unwrap();
    // The receiver drops the connection...
    let mut rest = Vec::new();
    let _ = s.read_to_end(&mut rest);
    let t = receiver.incoming("evil");
    assert!(matches!(wait_finished(&t), Status::Failed(_)));
    // ...and nothing reaches the folder (what arrived goes at the next start).
    assert!(!receiver.downloads().join("victim.bin").exists());
    assert!(
        receiver.left_after_restart().is_empty(),
        "left behind: {:?}",
        receiver.download_names()
    );
}

#[test]
fn asks_before_receiving_and_accepts() {
    let sender = Node::new("alice", 1);
    let receiver = Node::with("bob", |c| c.ask_before_receiving = true);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("photo.jpg");
    fs::write(&f, b"pixels").unwrap();

    let t = send::send(&sender.shared, receiver.target(), vec![f]);
    let incoming = receiver.incoming(&t.id);
    wait_for(|| (incoming.status() == Status::Pending).then_some(()));
    // Nothing is written before the user answers.
    assert!(receiver.download_names().is_empty());
    incoming.decide(true);
    assert_eq!(wait_finished(&t), Status::Done);
    assert_eq!(wait_finished(&incoming), Status::Done);
    assert_eq!(
        fs::read(receiver.downloads().join("photo.jpg")).unwrap(),
        b"pixels"
    );
}

#[test]
fn devices_that_are_not_contacts_are_asked_even_when_asking_is_off() {
    let sender = Node::new("alice", 1);
    let receiver = Node::with("bob", |c| c.ask_unverified = true);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("a.txt");
    fs::write(&f, b"a").unwrap();

    // First contact: the key is only remembered, it isn't a contact.
    let t = send::send(&sender.shared, receiver.target(), vec![f.clone()]);
    let incoming = receiver.incoming(&t.id);
    wait_for(|| (incoming.status() == Status::Pending).then_some(()));
    assert!(receiver.download_names().is_empty());
    incoming.decide(true);
    assert_eq!(wait_finished(&t), Status::Done);

    // Once a contact there is no more asking.
    let uuid = lock(&sender.shared.config).uuid.clone();
    receiver
        .shared
        .trust
        .add_contact(&uuid, &sender.shared.identity.public);
    let t = send::send(&sender.shared, receiver.target(), vec![f]);
    assert_eq!(wait_finished(&t), Status::Done);
}

/// The sender keeps waiting while the person decides (slow: 20 s).
#[test]
#[ignore = "takes 20 seconds"]
fn the_sender_waits_for_a_slow_answer() {
    let sender = Node::new("alice", 1);
    let receiver = Node::with("bob", |c| c.ask_before_receiving = true);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("slow.txt");
    fs::write(&f, b"slow").unwrap();

    let t = send::send(&sender.shared, receiver.target(), vec![f]);
    let incoming = receiver.incoming(&t.id);
    wait_for(|| (incoming.status() == Status::Pending).then_some(()));
    std::thread::sleep(std::time::Duration::from_secs(20));
    incoming.decide(true);
    assert_eq!(wait_finished(&t), Status::Done);
}

#[test]
fn declining_tells_the_sender_and_writes_nothing() {
    let sender = Node::new("alice", 4);
    let receiver = Node::with("bob", |c| c.ask_before_receiving = true);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("big.bin");
    write_random(&f, 40 << 20, 1); // multi-stream: siblings must be turned away too

    let t = send::send(&sender.shared, receiver.target(), vec![f]);
    let incoming = receiver.incoming(&t.id);
    wait_for(|| (incoming.status() == Status::Pending).then_some(()));
    incoming.decide(false);
    assert_eq!(wait_finished(&incoming), Status::Declined);
    assert_eq!(wait_finished(&t), Status::Failed("bob declined".into()));
    assert!(receiver.download_names().is_empty());
}

#[test]
fn overwrite_replaces_files_and_merges_folders() {
    let sender = Node::new("alice", 1);
    let receiver = Node::with("bob", |c| c.overwrite = true);
    let dl = receiver.downloads();
    fs::create_dir_all(dl.join("album")).unwrap();
    fs::write(dl.join("album/keep.jpg"), b"untouched").unwrap();
    fs::write(dl.join("album/cover.jpg"), b"old cover").unwrap();
    fs::write(dl.join("notes.txt"), b"old notes").unwrap();

    let src = tempfile::tempdir().unwrap();
    fs::create_dir_all(src.path().join("album")).unwrap();
    fs::write(src.path().join("album/cover.jpg"), b"new cover").unwrap();
    fs::write(src.path().join("album/new.jpg"), b"new photo").unwrap();
    fs::write(src.path().join("notes.txt"), b"new notes").unwrap();

    let paths = vec![src.path().join("album"), src.path().join("notes.txt")];
    let t = send::send(&sender.shared, receiver.target(), paths);
    assert_eq!(wait_finished(&t), Status::Done);
    assert_eq!(wait_finished(&receiver.incoming(&t.id)), Status::Done);

    assert_eq!(fs::read(dl.join("album/keep.jpg")).unwrap(), b"untouched");
    assert_eq!(fs::read(dl.join("album/cover.jpg")).unwrap(), b"new cover");
    assert_eq!(fs::read(dl.join("album/new.jpg")).unwrap(), b"new photo");
    assert_eq!(fs::read(dl.join("notes.txt")).unwrap(), b"new notes");
    assert_eq!(receiver.download_names(), ["album", "notes.txt"]);
}

#[test]
fn garbage_and_huge_headers_do_not_crash() {
    let receiver = Node::new("bob", 1);
    for payload in [
        &b"LSH1\xff\xff\xff\xff"[..],
        b"GET / HTTP/1.1\r\n\r\n",
        b"LSH1\x05\x00\x00\x00{oops",
        // Our protocol, then no valid handshake.
        b"LANS\x00\x00\x00\x01\xff\xff\xff\xff",
        b"LANS\x00\x00\x00\x01\x00\x05{oops",
    ] {
        let mut s = TcpStream::connect(("127.0.0.1", receiver.port)).unwrap();
        s.write_all(payload).unwrap();
        let _ = s.shutdown(std::net::Shutdown::Write);
        let mut sink = Vec::new();
        let _ = s.read_to_end(&mut sink);
    }
    // Encrypted, but nonsense inside: an unknown kind, then a huge length.
    for request in [&b"\x09\x00\x00\x00\x00"[..], b"\x01\xff\xff\xff\xff"] {
        let mut s = raw(&receiver);
        s.write_all(request).unwrap();
        let mut sink = Vec::new();
        let _ = s.read_to_end(&mut sink);
    }
    // Still serving.
    let sender = Node::new("alice", 1);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("ok.txt");
    fs::write(&f, b"still alive").unwrap();
    let t = send::send(&sender.shared, receiver.target(), vec![f]);
    assert_eq!(wait_finished(&t), Status::Done);
}

/// A device keeps the key it showed first. Another key with its id is
/// refused until it is confirmed again: one PC shows a number, the person at
/// the other types it. A contact stays a contact.
#[test]
fn a_device_with_another_key_is_refused_until_confirmed_again() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let m = send::send_text(&alice.shared, bob.target(), "hi".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    assert_eq!(
        bob.shared.trust.state("uuid-alice"),
        DeviceTrust::Remembered
    );
    assert!(
        bob.shared
            .trust
            .add_contact("uuid-alice", &alice.shared.identity.public)
    );

    // Something else claims to be Alice (or Alice's PC lost its key).
    let impostor = Node::with("alice", |c| c.uuid = "uuid-alice".into());
    let m = send::send_text(&impostor.shared, bob.target(), "trust me".into());
    assert_eq!(
        wait_delivery(&m),
        Delivery::Failed(
            "bob doesn't recognise this PC any more. bob has to confirm it again.".into()
        )
    );
    assert_eq!(bob.shared.trust.state("uuid-alice"), DeviceTrust::Changed);
    assert_eq!(lock(&bob.shared.messages).len(), 1);

    // Confirming: Bob's PC shows a number, and typing it on the asking PC
    // makes both trust each other's current key.
    let asking = send::pair(&impostor.shared, bob.target());
    let shown = wait_for(|| lock(&bob.shared.pairings).get("uuid-alice").cloned());
    assert!(shown.incoming);
    let number = wait_for(|| match shown.state() {
        PairingState::Showing(n) => Some(n),
        _ => None,
    });
    wait_for(|| matches!(asking.state(), PairingState::Typing { .. }).then_some(()));
    asking.submit(number);
    wait_for(|| (asking.state() == PairingState::Confirmed).then_some(()));
    wait_for(|| (shown.state() == PairingState::Confirmed).then_some(()));
    assert_eq!(bob.shared.trust.state("uuid-alice"), DeviceTrust::Contact);
    assert_eq!(
        impostor.shared.trust.state("uuid-bob"),
        DeviceTrust::Remembered
    );
    let m = send::send_text(&impostor.shared, bob.target(), "now?".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    // ...and the old key is the one refused now.
    let m = send::send_text(&alice.shared, bob.target(), "me again".into());
    assert!(matches!(wait_delivery(&m), Delivery::Failed(_)));
}

#[test]
fn declining_to_confirm_changes_nothing() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let asking = send::pair(&alice.shared, bob.target());
    let shown = wait_for(|| lock(&bob.shared.pairings).get("uuid-alice").cloned());
    wait_for(|| matches!(shown.state(), PairingState::Showing(_)).then_some(()));
    shown.close();
    let reason = wait_for(|| match asking.state() {
        PairingState::Failed(e) => Some(e),
        _ => None,
    });
    assert_eq!(reason, "bob declined.");
    assert!(!bob.shared.trust.is_contact("uuid-alice"));
    assert!(!alice.shared.trust.is_contact("uuid-bob"));
}

fn request(node: &Node, peer: &str) -> Option<PendingContact> {
    lock(&node.shared.contact_requests).get(peer).cloned()
}

fn toasts(node: &Node) -> Vec<String> {
    std::mem::take(&mut *lock(&node.shared.toasts))
}

/// Alice asks, Bob accepts: both are contacts.
#[test]
fn an_accepted_contact_request_makes_both_contacts() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    send::ask_contact(&alice.shared, bob.target());
    let incoming = wait_for(|| request(&bob, "uuid-alice"));
    assert!(incoming.incoming);
    assert_eq!(incoming.name, "alice");
    let outgoing = wait_for(|| request(&alice, "uuid-bob"));
    assert!(!outgoing.incoming);
    assert!(!alice.shared.trust.is_contact("uuid-bob"));

    send::answer_contact(&bob.shared, alice.target(), true);
    wait_for(|| alice.shared.trust.is_contact("uuid-bob").then_some(()));
    wait_for(|| bob.shared.trust.is_contact("uuid-alice").then_some(()));
    wait_for(|| request(&bob, "uuid-alice").is_none().then_some(()));
    assert_eq!(request(&alice, "uuid-bob"), None);
    assert_eq!(toasts(&alice), ["bob accepted. bob is a contact now."]);
}

#[test]
fn a_declined_or_withdrawn_request_adds_nobody() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    send::ask_contact(&alice.shared, bob.target());
    wait_for(|| request(&bob, "uuid-alice"));
    wait_for(|| request(&alice, "uuid-bob"));
    send::answer_contact(&bob.shared, alice.target(), false);
    assert_eq!(request(&bob, "uuid-alice"), None, "gone here at once");
    wait_for(|| request(&alice, "uuid-bob").is_none().then_some(()));
    assert_eq!(toasts(&alice), ["bob declined your contact request"]);

    send::ask_contact(&alice.shared, bob.target());
    wait_for(|| request(&bob, "uuid-alice"));
    wait_for(|| request(&alice, "uuid-bob"));
    send::withdraw_contact(&alice.shared, bob.target());
    wait_for(|| request(&bob, "uuid-alice").is_none().then_some(()));
    assert!(!alice.shared.trust.is_contact("uuid-bob"));
    assert!(!bob.shared.trust.is_contact("uuid-alice"));
}

/// Asking someone who still has you as a contact (you removed them) adds
/// them back at once; so does asking each other.
#[test]
fn asking_someone_who_already_agreed_needs_no_answer() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let carol = Node::new("carol", 1);
    alice
        .shared
        .trust
        .add_contact("uuid-bob", &bob.shared.identity.public);
    bob.shared
        .trust
        .add_contact("uuid-alice", &alice.shared.identity.public);
    alice.shared.remove_contact("uuid-bob");
    assert!(!alice.shared.trust.is_contact("uuid-bob"));
    send::ask_contact(&alice.shared, bob.target());
    wait_for(|| alice.shared.trust.is_contact("uuid-bob").then_some(()));
    assert_eq!(request(&bob, "uuid-alice"), None);

    // Both ask: the second request completes the first.
    send::ask_contact(&carol.shared, bob.target());
    wait_for(|| request(&carol, "uuid-bob"));
    send::ask_contact(&bob.shared, carol.target());
    wait_for(|| bob.shared.trust.is_contact("uuid-carol").then_some(()));
    wait_for(|| carol.shared.trust.is_contact("uuid-bob").then_some(()));
    wait_for(|| request(&carol, "uuid-bob").is_none().then_some(()));
    wait_for(|| request(&bob, "uuid-carol").is_none().then_some(()));
}

/// Accepting a request the other PC no longer has (it restarted) says so.
#[test]
fn accepting_a_request_that_ended_adds_nobody() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    send::ask_contact(&alice.shared, bob.target());
    wait_for(|| request(&bob, "uuid-alice"));
    wait_for(|| request(&alice, "uuid-bob"));
    lock(&alice.shared.contact_requests).clear();
    send::answer_contact(&bob.shared, alice.target(), true);
    wait_for(|| request(&bob, "uuid-alice").is_none().then_some(()));
    assert_eq!(
        toasts(&bob),
        ["alice's request has ended. It can send a new one."]
    );
    assert!(!bob.shared.trust.is_contact("uuid-alice"));
    assert!(!alice.shared.trust.is_contact("uuid-bob"));
}

#[test]
fn sender_refuses_a_device_whose_key_changed() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let m = send::send_text(&alice.shared, bob.target(), "hi".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);

    let fake_bob = Node::with("bob", |c| c.uuid = "uuid-bob".into());
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("secret.txt");
    fs::write(&f, b"for bob only").unwrap();
    let t = send::send(&alice.shared, fake_bob.target(), vec![f]);
    assert_eq!(
        wait_finished(&t),
        Status::Failed("Couldn't confirm this is bob. Confirm it again to send.".into())
    );
    assert_eq!(alice.shared.trust.state("uuid-bob"), DeviceTrust::Changed);
    assert!(fake_bob.download_names().is_empty());
}

#[test]
fn another_device_at_an_address_is_skipped() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let carol = Node::new("carol", 1);
    // Bob's first address now belongs to Carol (e.g. it was handed out again).
    let target = Target {
        addrs: vec![
            SocketAddr::from(([127, 0, 0, 1], carol.port)),
            SocketAddr::from(([127, 0, 0, 1], bob.port)),
        ],
        ..bob.target()
    };
    let m = send::send_text(&alice.shared, target, "for bob".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    assert_eq!(lock(&bob.shared.messages).len(), 1);
    assert!(lock(&carol.shared.messages).is_empty());
}

#[test]
fn receiver_cancel_stops_sender() {
    let sender = Node::new("alice", 2);
    let receiver = Node::new("bob", 2);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("large.bin");
    write_random(&f, 512 * 1024 * 1024, 3);
    let t = send::send(&sender.shared, receiver.target(), vec![f]);
    let incoming = receiver.incoming(&t.id);
    wait_for(|| (incoming.done.load(std::sync::atomic::Ordering::Relaxed) > 0).then_some(()));
    incoming.cancel();
    assert_eq!(wait_finished(&incoming), Status::Cancelled);
    assert!(matches!(
        wait_finished(&t),
        Status::Failed(_) | Status::Done
    ));
    assert!(!receiver.downloads().join("large.bin").exists());
}

/// A file larger than 4 GiB, mainly to catch overflows in the 32-bit build:
/// `cargo +nightly test --release --target i686-win7-windows-msvc -Zbuild-std=std,panic_abort,test --test transfer over_4gib -- --ignored`
#[test]
#[ignore = "writes about 9 GB to the temp folder"]
fn sends_a_file_over_4gib() {
    use std::io::{BufReader, Seek, SeekFrom};

    let sender = Node::new("alice", 4);
    let receiver = Node::new("bob", 4);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("huge.bin");
    let size: u64 = (4 << 30) + (5 << 20) + 7;
    {
        let mut file = fs::File::create(&f).unwrap();
        file.set_len(size).unwrap();
        // Markers straddling the 4 GiB boundary and at the very end.
        for (at, byte) in [((4u64 << 30) - 500, 0xCD), (size - 1000, 0xAB)] {
            file.seek(SeekFrom::Start(at)).unwrap();
            file.write_all(&[byte; 1000]).unwrap();
        }
    }

    let t = send::send(&sender.shared, receiver.target(), vec![f.clone()]);
    assert_eq!(wait_finished(&t), Status::Done);
    assert_eq!(wait_finished(&receiver.incoming(&t.id)), Status::Done);

    let got = receiver.downloads().join("huge.bin");
    assert_eq!(fs::metadata(&got).unwrap().len(), size);
    let (mut a, mut b) = (
        BufReader::new(fs::File::open(&f).unwrap()),
        BufReader::new(fs::File::open(&got).unwrap()),
    );
    let (mut x, mut y) = (vec![0u8; 8 << 20], vec![0u8; 8 << 20]);
    loop {
        let n = a.read(&mut x).unwrap();
        b.read_exact(&mut y[..n]).unwrap();
        assert!(x[..n] == y[..n], "content differs");
        if n == 0 {
            break;
        }
    }
}

/// Loopback throughput. Run with:
/// `cargo test --release --test transfer throughput -- --ignored --nocapture`
#[test]
#[ignore]
fn throughput() {
    let size = 2usize << 30;
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("2GiB.bin");
    write_random(&f, size, 5);
    // WIREFERRY_BENCH_STREAMS="8,1" picks the stream counts (and order) to measure.
    let counts: Vec<u32> = std::env::var("WIREFERRY_BENCH_STREAMS")
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 2, 4, 8]);
    for streams in counts {
        let sender = Node::new("alice", streams);
        let receiver = Node::new("bob", streams);
        let start = Instant::now();
        let t = send::send(&sender.shared, receiver.target(), vec![f.clone()]);
        assert_eq!(wait_finished(&t), Status::Done);
        assert_eq!(wait_finished(&receiver.incoming(&t.id)), Status::Done);
        let secs = start.elapsed().as_secs_f64();
        println!(
            "{streams} stream(s): {} in {secs:.2}s = {}",
            util::format_bytes(size as u64),
            util::format_rate(size as f64 / secs)
        );
    }
}

/// A folder of many small files, where opening and closing files costs more
/// than moving the bytes. A plain local copy of the folder shows what the
/// file system alone allows on this PC.
///
/// `cargo test --release --test transfer small_files -- --ignored --nocapture`
#[test]
#[ignore]
fn small_files_throughput() {
    let var = |name: &str, default: usize| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(default)
    };
    // WIREFERRY_BENCH_FILES and WIREFERRY_BENCH_FILE_SIZE (bytes) shape the
    // folder, WIREFERRY_BENCH_STREAMS="4,1" picks the stream counts.
    let files = var("WIREFERRY_BENCH_FILES", 10_000);
    let file_size = var("WIREFERRY_BENCH_FILE_SIZE", 16 << 10);
    let counts: Vec<u32> = std::env::var("WIREFERRY_BENCH_STREAMS")
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 4]);
    let total = (files * file_size) as u64;
    let report = |what: &str, secs: f64| {
        println!(
            "{what}: {secs:.2}s = {:.0} files/s, {}",
            files as f64 / secs,
            util::format_rate(total as f64 / secs)
        );
    };

    let src = tempfile::tempdir().unwrap();
    let tree = src.path().join("tree");
    let start = Instant::now();
    for i in 0..files {
        // 100 files per folder, like a source tree or a photo library.
        let dir = tree.join(format!("d{:04}", i / 100));
        if i % 100 == 0 {
            fs::create_dir_all(&dir).unwrap();
        }
        write_random(&dir.join(format!("f{i:06}.bin")), file_size, i as u64);
    }
    println!(
        "{files} files of {}, {} in all",
        util::format_bytes(file_size as u64),
        util::format_bytes(total)
    );
    report("creating them", start.elapsed().as_secs_f64());

    // An antivirus scans a new file when it is first read. Pay that here,
    // as for files that have been around for a while, so the timings below
    // show the file handling, not the scan of the source.
    let start = Instant::now();
    for entry in walkdir::WalkDir::new(&tree) {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            fs::read(entry.path()).unwrap();
        }
    }
    report("reading them once", start.elapsed().as_secs_f64());

    let copy = tempfile::tempdir().unwrap();
    let start = Instant::now();
    for entry in walkdir::WalkDir::new(&tree) {
        let entry = entry.unwrap();
        let to = copy.path().join(entry.path().strip_prefix(&tree).unwrap());
        if entry.file_type().is_dir() {
            fs::create_dir_all(&to).unwrap();
        } else {
            fs::copy(entry.path(), &to).unwrap();
        }
    }
    report("plain local copy", start.elapsed().as_secs_f64());
    drop(copy);

    for streams in counts {
        let sender = Node::new("alice", streams);
        let receiver = Node::new("bob", streams);
        let start = Instant::now();
        let t = send::send(&sender.shared, receiver.target(), vec![tree.clone()]);
        assert_eq!(wait_finished(&t), Status::Done);
        assert_eq!(wait_finished(&receiver.incoming(&t.id)), Status::Done);
        report(
            &format!("WireFerry, {streams} stream(s)"),
            start.elapsed().as_secs_f64(),
        );
        assert_same_tree(&tree, &receiver.downloads().join("tree"));
    }
}

#[test]
fn each_device_gets_a_folder_named_after_it() {
    let alice = Node::new("alice", 1);
    let carol = Node::new("carol", 1);
    let bob = Node::new("bob", 1);
    let src = tempfile::tempdir().unwrap();
    let file = |name: &str| {
        let p = src.path().join(name);
        fs::write(&p, name).unwrap();
        p
    };

    let t = send::send(&alice.shared, bob.target(), vec![file("a.txt")]);
    assert_eq!(wait_finished(&t), Status::Done);
    let t = send::send(&carol.shared, bob.target(), vec![file("c.txt")]);
    assert_eq!(wait_finished(&t), Status::Done);
    let root = bob.download_root();
    assert_eq!(fs::read(root.join("alice/a.txt")).unwrap(), b"a.txt");
    assert_eq!(fs::read(root.join("carol/c.txt")).unwrap(), b"c.txt");

    // Renamed: new files go to the folder of the current name; old ones stay.
    lock(&alice.shared.config).name = "Alice 2".into();
    let t = send::send(&alice.shared, bob.target(), vec![file("b.txt")]);
    assert_eq!(wait_finished(&t), Status::Done);
    assert_eq!(fs::read(root.join("Alice 2/b.txt")).unwrap(), b"b.txt");
    assert!(root.join("alice/a.txt").exists());
    assert_eq!(
        bob.shared.existing_chat_folder("Alice 2"),
        Some(root.join("Alice 2"))
    );
}

#[test]
fn the_sender_can_edit_and_delete_what_it_sent_on_both_sides() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let m = send::send_text(&alice.shared, bob.target(), "wrong chat".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    let theirs = lock(&bob.shared.messages).first().cloned().unwrap();

    let change = |c: proto::Change| {
        send::change(&alice.shared, bob.target(), c);
    };
    change(proto::Change::EditMessage {
        id: m.id.clone(),
        text: "right chat".into(),
    });
    wait_for(|| m.is_edited().then_some(()));
    wait_for(|| theirs.is_edited().then_some(()));
    assert_eq!(
        (m.text(), theirs.text()),
        ("right chat".into(), "right chat".into())
    );

    change(proto::Change::DeleteMessage { id: m.id.clone() });
    wait_for(|| (m.is_deleted() && theirs.is_deleted()).then_some(()));
    assert_eq!((m.text(), theirs.text()), (String::new(), String::new()));
    // The record that would be stored holds no text either.
    assert_eq!(theirs.record().text, "");
    assert_eq!(theirs.record().status, "deleted");

    // A file too: the bubble goes, and so does the file that was received,
    // for good. The sender's own original stays.
    let src = tempfile::tempdir().unwrap();
    let path = src.path().join("oops.txt");
    fs::write(&path, b"oops").unwrap();
    let t = send::send(&alice.shared, bob.target(), vec![path.clone()]);
    assert_eq!(wait_finished(&t), Status::Done);
    let incoming = bob.incoming(&t.id);
    wait_for(|| incoming.status().is_finished().then_some(()));
    change(proto::Change::DeleteTransfer { id: t.id.clone() });
    wait_for(|| (t.is_deleted() && incoming.is_deleted()).then_some(()));
    assert_eq!(incoming.snapshot().title, "");
    assert!(incoming.record().sources.is_empty());
    assert!(!bob.downloads().join("oops.txt").exists());
    assert!(path.exists());
}

#[test]
fn only_the_sender_can_change_something_and_only_while_online() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let carol = Node::new("carol", 1);
    let m = send::send_text(&alice.shared, bob.target(), "mine".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    let theirs = lock(&bob.shared.messages).first().cloned().unwrap();

    // Carol can't touch Alice's message, nor can Bob change what Alice
    // received from him (it isn't there as his outgoing message).
    send::change(
        &carol.shared,
        bob.target(),
        proto::Change::DeleteMessage { id: m.id.clone() },
    );
    wait_for(|| lock(&carol.shared.toasts).first().cloned());
    assert!(!theirs.is_deleted());
    assert!(!bob.shared.apply_change(
        "uuid-alice",
        &proto::Change::DeleteMessage { id: m.id.clone() },
        Direction::Outgoing
    ));

    // Nothing is queued for later: when the other PC can't be reached the
    // message stays as it is.
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let offline = Target {
        addrs: vec![dead],
        ..bob.target()
    };
    send::change(
        &alice.shared,
        offline,
        proto::Change::DeleteMessage { id: m.id.clone() },
    );
    wait_for(|| lock(&alice.shared.toasts).first().cloned());
    std::thread::sleep(Duration::from_millis(200));
    assert!(!m.is_deleted() && !theirs.is_deleted());
}

#[test]
fn deleting_a_transfer_removes_only_what_it_brought() {
    let alice = Node::new("alice", 1);
    let bob = Node::with("bob", |c| c.overwrite = true);
    let dl = bob.downloads();
    // Things that were in Alice's folder on Bob's PC before.
    fs::create_dir_all(dl.join("album")).unwrap();
    fs::write(dl.join("album/keep.jpg"), b"old photo").unwrap();
    fs::write(dl.join("earlier.txt"), b"received earlier").unwrap();

    // Two items at once (the bubble points at the whole folder), one of them
    // merged into a folder that was already there.
    let src = tempfile::tempdir().unwrap();
    fs::create_dir_all(src.path().join("album")).unwrap();
    fs::write(src.path().join("album/new.jpg"), b"new photo").unwrap();
    fs::write(src.path().join("oops.txt"), b"oops").unwrap();
    let paths = vec![src.path().join("album"), src.path().join("oops.txt")];
    let t = send::send(&alice.shared, bob.target(), paths);
    assert_eq!(wait_finished(&t), Status::Done);
    let incoming = bob.incoming(&t.id);
    assert_eq!(wait_finished(&incoming), Status::Done);
    assert_eq!(incoming.snapshot().location, Some(dl.clone()));

    send::change(
        &alice.shared,
        bob.target(),
        proto::Change::DeleteTransfer { id: t.id.clone() },
    );
    wait_for(|| (t.is_deleted() && incoming.is_deleted()).then_some(()));
    assert!(!dl.join("oops.txt").exists());
    assert!(!dl.join("album/new.jpg").exists());
    assert_eq!(fs::read(dl.join("album/keep.jpg")).unwrap(), b"old photo");
    assert_eq!(
        fs::read(dl.join("earlier.txt")).unwrap(),
        b"received earlier"
    );
}

#[test]
fn a_transfer_id_must_be_a_plain_new_name() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    // A folder next to the download folder that the id would lead to.
    let root = bob.download_root();
    let victim = root.parent().unwrap().join("victim");
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("keep.txt"), b"precious").unwrap();
    // One key for both connections, so only the id can be the reason to refuse.
    let identity = Identity::generate();
    let connect = |port: u16| {
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        secure::connect(tcp, &identity, "mallory").unwrap().unwrap()
    };

    let mut s = connect(bob.port);
    let mut header = raw_header(vec![Item::file("keep.txt", 1)]);
    header.transfer_id = "/../../victim".into();
    proto::write_header(&mut s, &header).unwrap();
    assert!(proto::read_reply(&mut s).unwrap().is_err());
    assert_eq!(fs::read(victim.join("keep.txt")).unwrap(), b"precious");

    // Nor may it be the id of a transfer that is already there: history
    // would replace that one. A new listener (as after a restart) no longer
    // remembers the transfer's streams, only the transfer list does.
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("a.txt");
    fs::write(&f, b"a").unwrap();
    let t = send::send(&alice.shared, bob.target(), vec![f]);
    assert_eq!(wait_finished(&t), Status::Done);
    let port = recv::restart_on(&bob.shared, LOOPBACK, 0).unwrap();
    let mut s = connect(port);
    let mut header = raw_header(vec![Item::file("b.txt", 0)]);
    header.transfer_id = t.id.clone();
    proto::write_header(&mut s, &header).unwrap();
    assert_eq!(
        proto::read_reply(&mut s).unwrap(),
        Err("invalid transfer id".into())
    );
    assert_eq!(
        lock(&bob.shared.transfers)
            .iter()
            .filter(|x| x.id == t.id)
            .count(),
        1
    );
}

#[test]
fn a_request_ends_when_the_sender_gives_up_waiting() {
    let alice = Node::new("alice", 1);
    let bob = Node::with("bob", |c| c.ask_before_receiving = true);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("photo.jpg");
    fs::write(&f, b"pixels").unwrap();

    let t = send::send(&alice.shared, bob.target(), vec![f]);
    let incoming = bob.incoming(&t.id);
    wait_for(|| (incoming.status() == Status::Pending).then_some(()));
    t.cancel();
    let start = Instant::now();
    assert!(matches!(wait_finished(&incoming), Status::Failed(_)));
    assert!(start.elapsed() < Duration::from_secs(10));
    assert!(bob.download_names().is_empty());
}

#[test]
fn a_stream_that_never_comes_ends_the_transfer() {
    let bob = Node::new("bob", 1);
    let mut s = raw(&bob);
    // Two streams announced, but only this one connects and sends everything.
    let mut header = raw_header(vec![Item::file("half.bin", 4)]);
    header.streams = 2;
    proto::write_header(&mut s, &header).unwrap();
    assert_eq!(proto::read_reply(&mut s).unwrap(), Ok(()));
    let mut frame = [0u8; proto::FRAME_LEN];
    Frame {
        item: 0,
        offset: 0,
        len: 4,
    }
    .encode(&mut frame);
    s.write_all(&frame).unwrap();
    s.write_all(b"data").unwrap();
    Frame::END.encode(&mut frame);
    s.write_all(&frame).unwrap();
    // The receiver gives up (and may close the connection instead of replying).
    assert!(!matches!(proto::read_reply(&mut s), Ok(Ok(()))));
    let t = bob.incoming("evil");
    assert!(matches!(wait_finished(&t), Status::Failed(_)));
    assert!(!bob.downloads().join("half.bin").exists());
    assert!(bob.left_after_restart().is_empty());
}

/// Alice's first try at sending `path` to Bob, which stops after the first
/// 4 MB. Those bytes are 0xAA instead of the file's, so the result shows
/// whether a later transfer resumed (kept them) or started over.
fn interrupted_send(alice: &Node, bob: &Node, path: &Path) -> Arc<Transfer> {
    let meta = fs::metadata(path).unwrap();
    let modified = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let item = Item {
        modified: Some(modified),
        ..Item::file("big.bin", meta.len())
    };
    let tcp = TcpStream::connect(("127.0.0.1", bob.port)).unwrap();
    let mut s = secure::connect(tcp, &alice.shared.identity, "uuid-alice")
        .unwrap()
        .unwrap();
    let header = Header {
        transfer_id: "first".into(),
        sender_uuid: "uuid-alice".into(),
        sender_name: "alice".into(),
        ..raw_header(vec![item])
    };
    proto::write_header(&mut s, &header).unwrap();
    assert_eq!(proto::read_reply(&mut s).unwrap(), Ok(()));
    let mut frame = [0u8; proto::FRAME_LEN];
    Frame {
        item: 0,
        offset: 0,
        len: proto::CHUNK as u32,
    }
    .encode(&mut frame);
    s.write_all(&frame).unwrap();
    s.write_all(&vec![0xAA; proto::CHUNK as usize]).unwrap();
    // The first chunk is on disk before the connection breaks.
    let incoming = bob.incoming("first");
    wait_for(|| {
        (incoming.done.load(std::sync::atomic::Ordering::Relaxed) == proto::CHUNK).then_some(())
    });
    drop(s);
    assert!(matches!(wait_finished(&incoming), Status::Failed(_)));
    Transfer::new(
        "first".into(),
        "uuid-bob".into(),
        Direction::Outgoing,
        "big.bin".into(),
        vec![path.to_path_buf()],
    )
}

#[test]
fn a_failed_transfer_resumes_where_it_stopped() {
    let alice = Node::new("alice", 4);
    let bob = Node::new("bob", 4);
    let src = tempfile::tempdir().unwrap();
    let path = src.path().join("big.bin");
    write_random(&path, 30 << 20, 5);
    let earlier = interrupted_send(&alice, &bob, &path);
    earlier.set_status(Status::Failed("connection lost".into()));
    alice.shared.add_transfer(earlier.clone());

    let t = send::retry(&alice.shared, bob.target(), &earlier);
    assert_eq!(wait_finished(&t), Status::Done);
    // The retry took the failed attempt's place in both chats.
    for shared in [&alice.shared, &bob.shared] {
        assert!(lock(&shared.transfers).iter().all(|r| r.id != "first"));
    }
    let got = fs::read(bob.downloads().join("big.bin")).unwrap();
    let want = fs::read(&path).unwrap();
    let kept = proto::CHUNK as usize;
    assert!(
        got[..kept].iter().all(|&b| b == 0xAA),
        "the first part was kept"
    );
    assert!(got[kept..] == want[kept..], "the rest was sent");
    // Nothing of the first try is left in the download folder.
    assert_eq!(bob.download_names(), ["big.bin"]);
    // The speed counts only what was sent this time, on both PCs.
    let received = wait_for(|| {
        lock(&bob.shared.transfers)
            .iter()
            .find(|r| r.id == t.id && r.status() == Status::Done)
            .cloned()
    });
    for s in [t.snapshot(), received.snapshot()] {
        assert_eq!(s.done_before, kept as u64);
        assert!(s.speed().is_some());
    }
}

#[test]
fn a_file_changed_since_the_failure_is_sent_whole() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let src = tempfile::tempdir().unwrap();
    let path = src.path().join("big.bin");
    write_random(&path, 10 << 20, 6);
    let earlier = interrupted_send(&alice, &bob, &path);

    // Same size, but changed: resuming would mix old and new.
    write_random(&path, 10 << 20, 7);
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(later)
        .unwrap();
    let t = send::retry(&alice.shared, bob.target(), &earlier);
    assert_eq!(wait_finished(&t), Status::Done);
    assert!(fs::read(bob.downloads().join("big.bin")).unwrap() == fs::read(&path).unwrap());
}

/// Stands in for the phone's pickers: `content://test/<path in root>`. In a
/// name, `%` is a `/`, which only an app can put there.
struct FakePicked {
    root: PathBuf,
    /// Android no longer lets the app read this one.
    refused: Option<&'static str>,
}

impl FakePicked {
    fn path(&self, uri: &str) -> io::Result<PathBuf> {
        let rel = uri.strip_prefix("content://test/").unwrap();
        if self.refused == Some(rel) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(self.root.join(rel))
    }
}

impl PickedFiles for FakePicked {
    fn describe(&self, uri: &str) -> io::Result<PickedItem> {
        let path = self.path(uri)?;
        let meta = fs::metadata(&path)?;
        let modified = meta.modified()?;
        let since = modified.duration_since(std::time::UNIX_EPOCH).unwrap();
        Ok(PickedItem {
            uri: uri.into(),
            name: path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .replace('%', "/"),
            dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: Some(since.as_millis() as i64),
        })
    }

    fn list(&self, uri: &str) -> io::Result<Vec<PickedItem>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(self.path(uri)?)? {
            let name = entry?.file_name().into_string().unwrap();
            found.push(self.describe(&format!("{uri}/{name}"))?);
        }
        // Apps list in any order.
        found.reverse();
        Ok(found)
    }

    fn open(&self, uri: &str) -> io::Result<fs::File> {
        fs::File::open(self.path(uri)?)
    }
}

fn picks(node: &Node, root: &Path, refused: Option<&'static str>) {
    let fake = FakePicked {
        root: root.to_path_buf(),
        refused,
    };
    assert!(node.shared.picked.set(Arc::new(fake)).is_ok());
}

fn picked(rel: &str) -> PathBuf {
    PathBuf::from(format!("content://test/{rel}"))
}

#[test]
fn a_folder_picked_on_a_phone_arrives_whole() {
    let alice = Node::new("alice", 4);
    let bob = Node::new("bob", 4);
    let src = tempfile::tempdir().unwrap();
    let root = src.path().join("Trip");
    fs::create_dir_all(root.join("sub/deeper")).unwrap();
    fs::create_dir_all(root.join("empty-dir")).unwrap();
    fs::write(root.join("empty.txt"), b"").unwrap();
    fs::write(root.join("sub/small.txt"), b"hello").unwrap();
    write_random(&root.join("sub/deeper/big.bin"), 21 * 1024 * 1024 + 9, 3);
    // Several are opened at once; each must still get its own content.
    fs::create_dir_all(root.join("many")).unwrap();
    for i in 0..50 {
        let content = format!("file {i}").repeat(i % 7);
        fs::write(root.join(format!("many/{i}.txt")), content).unwrap();
    }
    picks(&alice, src.path(), None);

    let sent = send::send(&alice.shared, bob.target(), vec![picked("Trip")]);
    assert_eq!(wait_finished(&sent), Status::Done);
    assert_eq!(sent.snapshot().title, "Trip");
    assert_eq!(sent.snapshot().files, 53);
    assert_same_tree(&root, &bob.downloads().join("Trip"));
}

#[test]
fn picked_files_keep_their_names_apart() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let src = tempfile::tempdir().unwrap();
    fs::create_dir_all(src.path().join("a")).unwrap();
    fs::create_dir_all(src.path().join("b")).unwrap();
    fs::write(src.path().join("a/x.txt"), b"one").unwrap();
    fs::write(src.path().join("b/x.txt"), b"two").unwrap();
    fs::write(src.path().join("a/up%..%y.txt"), b"three").unwrap();
    picks(&alice, src.path(), None);

    let paths = ["a/x.txt", "b/x.txt", "a/up%..%y.txt"].map(picked);
    let sent = send::send(&alice.shared, bob.target(), paths.to_vec());
    assert_eq!(wait_finished(&sent), Status::Done);
    let read = |name: &str| fs::read(bob.downloads().join(name)).unwrap();
    assert_eq!(read("x.txt"), b"one");
    assert_eq!(read("x (1).txt"), b"two");
    assert_eq!(read("up_.._y.txt"), b"three");
    // The chat calls a single file by its name, not by its URI.
    let sent = send::send(&alice.shared, bob.target(), vec![picked("a/x.txt")]);
    assert_eq!(wait_finished(&sent), Status::Done);
    assert_eq!(sent.snapshot().title, "x.txt");
}

/// A folder without the files that couldn't be read would look complete.
#[test]
fn a_picked_folder_that_cant_be_read_whole_isnt_sent() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let src = tempfile::tempdir().unwrap();
    fs::create_dir_all(src.path().join("Trip/private")).unwrap();
    fs::write(src.path().join("Trip/a.txt"), b"a").unwrap();
    picks(&alice, src.path(), Some("Trip/private"));

    let sent = send::send(&alice.shared, bob.target(), vec![picked("Trip")]);
    let Status::Failed(why) = wait_finished(&sent) else {
        panic!("sent without its private folder");
    };
    assert!(why.starts_with("Couldn't read Trip"), "{why}");
    assert!(bob.download_names().is_empty());
}

#[test]
fn what_was_picked_can_be_gone_by_the_time_of_a_retry() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let src = tempfile::tempdir().unwrap();
    fs::write(src.path().join("a.txt"), b"a").unwrap();
    picks(&alice, src.path(), Some("a.txt"));
    for gone in ["a.txt", "never-there.txt"] {
        let sent = send::send(&alice.shared, bob.target(), vec![picked(gone)]);
        let Status::Failed(why) = wait_finished(&sent) else {
            panic!("sent {gone}");
        };
        assert!(why.contains("Choose them again"), "{why}");
        // No URI anywhere the person sees.
        assert!(!sent.snapshot().title.contains("content:"));
    }
}

#[test]
fn a_picked_file_resumes_where_it_stopped() {
    let alice = Node::new("alice", 4);
    let bob = Node::new("bob", 4);
    let src = tempfile::tempdir().unwrap();
    let path = src.path().join("big.bin");
    write_random(&path, 30 << 20, 8);
    interrupted_send(&alice, &bob, &path);
    picks(&alice, src.path(), None);
    let earlier = Transfer::new(
        "first".into(),
        "uuid-bob".into(),
        Direction::Outgoing,
        "big.bin".into(),
        vec![picked("big.bin")],
    );

    let sent = send::retry(&alice.shared, bob.target(), &earlier);
    assert_eq!(wait_finished(&sent), Status::Done);
    let got = fs::read(bob.downloads().join("big.bin")).unwrap();
    let want = fs::read(&path).unwrap();
    let kept = proto::CHUNK as usize;
    assert!(got[..kept].iter().all(|&b| b == 0xAA));
    assert!(got[kept..] == want[kept..]);
}

#[test]
fn one_address_cant_take_every_connection() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    // Connections that never say anything, as many as one address may have.
    let idle: Vec<TcpStream> = (0..recv::MAX_PER_ADDRESS)
        .map(|_| TcpStream::connect(("127.0.0.1", bob.port)).unwrap())
        .collect();
    // Give the listener time to take them all.
    std::thread::sleep(Duration::from_millis(500));
    let mut extra = TcpStream::connect(("127.0.0.1", bob.port)).unwrap();
    extra
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    // Closed straight away instead of waiting for a handshake.
    let start = Instant::now();
    match extra.read(&mut [0u8; 1]) {
        Ok(0) => {}
        Err(e) if e.kind() != std::io::ErrorKind::TimedOut => {}
        other => panic!("the connection stayed open: {other:?}"),
    }
    assert!(start.elapsed() < Duration::from_secs(3));

    // Once they are gone, everything works again.
    drop(idle);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("a.txt");
    fs::write(&f, b"a").unwrap();
    let t = wait_for(|| {
        let t = send::send(&alice.shared, bob.target(), vec![f.clone()]);
        (wait_finished(&t) == Status::Done).then_some(t)
    });
    assert_eq!(t.status(), Status::Done);
}

#[test]
fn a_failed_transfer_still_resumes_after_a_restart() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let src = tempfile::tempdir().unwrap();
    let path = src.path().join("big.bin");
    write_random(&path, 10 << 20, 8);
    let earlier = interrupted_send(&alice, &bob, &path);

    // WireFerry starts again: the startup clean-up keeps it (it is fresh), and
    // a new listener finds it.
    recv::clean_staging(&bob.download_root(), recv::KEEP_PARTIALS);
    let port = recv::restart_on(&bob.shared, LOOPBACK, 0).unwrap();
    let target = Target {
        addrs: vec![SocketAddr::from(([127, 0, 0, 1], port))],
        ..bob.target()
    };
    let t = send::retry(&alice.shared, target, &earlier);
    assert_eq!(wait_finished(&t), Status::Done);
    let got = fs::read(bob.downloads().join("big.bin")).unwrap();
    let kept = proto::CHUNK as usize;
    assert!(
        got[..kept].iter().all(|&b| b == 0xAA),
        "the first part was kept"
    );
    assert!(got[kept..] == fs::read(&path).unwrap()[kept..]);
    // Its description went with it.
    assert_eq!(bob.download_names(), ["big.bin"]);
}

/// `node` sees `other` on the network (as its announcements would show).
fn sees(node: &Node, other: &Node) {
    let c = other.shared.config();
    node.shared.upsert_peer(
        &c.uuid,
        &c.name,
        "windows",
        vec![SocketAddr::from(([127, 0, 0, 1], other.port))],
    );
}

/// A hidden PC isn't there for anyone but its contacts.
#[test]
fn a_hidden_pc_takes_nothing_from_others_but_everything_from_contacts() {
    let alice = Node::new("alice", 1);
    let carol = Node::new("carol", 1);
    let bob = Node::with("bob", |c| c.visible_to = Visibility::Contacts);
    sees(&bob, &carol);

    let m = send::send_text(&carol.shared, bob.target(), "hello?".into());
    assert!(matches!(wait_delivery(&m), Delivery::Failed(_)));
    send::ask_contact(&carol.shared, bob.target());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(request(&bob, "uuid-carol"), None);
    // Bob's PC never even told Carol who it is.
    assert_eq!(carol.shared.trust.state("uuid-bob"), DeviceTrust::Unknown);
    assert!(lock(&bob.shared.messages).is_empty());

    // (On loopback every PC has the same address, so from here on only the
    // check after the handshake tells Carol and Alice apart.)
    sees(&bob, &alice);
    bob.shared
        .trust
        .add_contact("uuid-alice", &alice.shared.identity.public);
    let m = send::send_text(&carol.shared, bob.target(), "again?".into());
    assert!(matches!(wait_delivery(&m), Delivery::Failed(_)));
    assert!(lock(&bob.shared.messages).is_empty());
    let m = send::send_text(&alice.shared, bob.target(), "hi Bob".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
}

/// A hidden PC adds contacts itself: the answer to its request gets through.
#[test]
fn a_hidden_pc_can_still_add_contacts() {
    let alice = Node::new("alice", 1);
    let bob = Node::with("bob", |c| c.visible_to = Visibility::Contacts);
    sees(&bob, &alice);
    send::ask_contact(&bob.shared, alice.target());
    wait_for(|| request(&alice, "uuid-bob"));
    wait_for(|| request(&bob, "uuid-alice"));
    send::answer_contact(&alice.shared, bob.target(), true);
    wait_for(|| bob.shared.trust.is_contact("uuid-alice").then_some(()));
    wait_for(|| alice.shared.trust.is_contact("uuid-bob").then_some(()));
}

/// "Let people find me" lets anyone ask, and ends once a contact is added.
#[test]
fn letting_people_find_a_hidden_pc_ends_with_the_new_contact() {
    let alice = Node::new("alice", 1);
    let carol = Node::new("carol", 1);
    let bob = Node::with("bob", |c| c.visible_to = Visibility::Contacts);
    bob.shared.let_people_find();
    assert!(!bob.shared.hidden());
    assert!(bob.shared.findable_for().is_some());

    send::ask_contact(&alice.shared, bob.target());
    wait_for(|| request(&bob, "uuid-alice"));
    send::answer_contact(&bob.shared, alice.target(), true);
    wait_for(|| alice.shared.trust.is_contact("uuid-bob").then_some(()));
    assert!(bob.shared.trust.is_contact("uuid-alice"));
    assert_eq!(bob.shared.findable_for(), None);
    assert!(bob.shared.hidden());

    // Hidden again: Carol can't ask any more.
    send::ask_contact(&carol.shared, bob.target());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(request(&bob, "uuid-carol"), None);
}

/// Delete for me: a transfer still in progress (here, waiting for Accept)
/// can't be deleted.
#[test]
fn delete_for_me_spares_what_runs() {
    let alice = Node::new("alice", 1);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("notes.txt");
    fs::write(&f, b"notes").unwrap();

    // An incoming request waiting for Accept is still in progress.
    let bob = Node::with("bob", |c| c.ask_before_receiving = true);
    let sent = send::send(&alice.shared, bob.target(), vec![f]);
    let incoming = bob.incoming(&sent.id);
    assert!(bob.shared.delete_transfer_here(&incoming.id, true).is_err());
    assert!(!incoming.is_deleted());
    incoming.decide(false);
}

/// Delete for me leaves "This message was deleted" on this PC only; the
/// other PC keeps its copy. What is left can then be removed.
#[test]
fn delete_for_me_leaves_a_placeholder_here_only() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let m = send::send_text(&alice.shared, bob.target(), "hello".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    let theirs = lock(&bob.shared.messages).first().cloned().unwrap();

    alice.shared.delete_message_here(&m.id);
    assert!(m.is_deleted());
    assert_eq!(m.text(), "");
    assert_eq!(m.record().status, "deleted");
    assert!(lock(&alice.shared.messages).iter().any(|x| x.id == m.id));
    assert_eq!(theirs.text(), "hello");

    alice.shared.forget_message(&m.id);
    assert!(!lock(&alice.shared.messages).iter().any(|x| x.id == m.id));

    // A received file: the bubble becomes a placeholder, and the file goes
    // only when asked.
    let src = tempfile::tempdir().unwrap();
    let path = src.path().join("keep.txt");
    fs::write(&path, b"keep").unwrap();
    let t = send::send(&alice.shared, bob.target(), vec![path.clone()]);
    assert_eq!(wait_finished(&t), Status::Done);
    let incoming = bob.incoming(&t.id);
    wait_for(|| incoming.status().is_finished().then_some(()));
    bob.shared
        .delete_transfer_here(&incoming.id, false)
        .unwrap();
    assert!(incoming.is_deleted());
    assert_eq!(incoming.snapshot().title, "");
    assert!(bob.downloads().join("keep.txt").exists());
    assert!(!t.is_deleted());

    let path = src.path().join("drop.txt");
    fs::write(&path, b"drop").unwrap();
    let t = send::send(&alice.shared, bob.target(), vec![path]);
    assert_eq!(wait_finished(&t), Status::Done);
    let incoming = bob.incoming(&t.id);
    wait_for(|| incoming.status().is_finished().then_some(()));
    bob.shared.delete_transfer_here(&incoming.id, true).unwrap();
    assert!(incoming.is_deleted());
    assert!(!bob.downloads().join("drop.txt").exists());
}

/// As on a phone: files go straight into the download folder.
fn phone(name: &str) -> Node {
    let node = Node::new(name, 4);
    node.shared.receive_in_place.store(true, Ordering::Relaxed);
    node
}

/// Stands for Android's list of files. Like it: a listed name can't be
/// created by its path, and hidden files get another name.
#[derive(Default)]
struct FakeList {
    listed: Mutex<HashSet<PathBuf>>,
    /// Those created through it.
    created: Mutex<HashSet<PathBuf>>,
}

impl MediaList for FakeList {
    fn register(&self, paths: &[PathBuf]) -> Vec<Option<String>> {
        let hidden = |p: &Path| p.file_name().unwrap().to_string_lossy().starts_with('.');
        let mut listed = lock(&self.listed);
        // Deleting a file takes it out.
        lock(&self.created).retain(|p| p.exists() || !listed.remove(p));
        paths
            .iter()
            .map(|p| {
                let ok = !hidden(p) && !p.exists() && listed.insert(p.clone());
                ok.then(|| p.to_string_lossy().into_owned())
            })
            .collect()
    }

    fn create(&self, uri: &str) -> io::Result<Box<dyn Write + Send>> {
        assert!(lock(&self.listed).contains(Path::new(uri)));
        if uri.ends_with("broken.txt") {
            return Err(io::Error::other("not today"));
        }
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(uri)?;
        lock(&self.created).insert(uri.into());
        Ok(Box::new(file))
    }

    fn forget(&self, paths: &[PathBuf]) {
        for p in paths {
            if !p.exists() {
                lock(&self.listed).remove(p);
            }
        }
    }
}

impl FakeList {
    /// Listed files that were never created.
    fn ghosts(&self) -> usize {
        let created = lock(&self.created);
        lock(&self.listed)
            .iter()
            .filter(|p| !created.contains(*p) && !p.exists())
            .count()
    }
}

/// A phone with Android's list.
fn listed_phone(name: &str) -> (Node, Arc<FakeList>) {
    let node = phone(name);
    let list = Arc::new(FakeList::default());
    let _ = node.shared.media_list.set(list.clone());
    (node, list)
}

/// The app was killed and starts again: a new engine in the same folder. (The
/// one before still runs, as nothing can stop it here, but gets nothing more.)
fn killed(node: &Node, list: Option<Arc<FakeList>>) -> Node {
    recv::clean_staging(&node.download_root(), recv::KEEP_PARTIALS);
    let unused = tempfile::tempdir().unwrap();
    Node::start(node.shared.config(), unused, |shared| {
        shared.receive_in_place.store(true, Ordering::Relaxed);
        if let Some(list) = list {
            let _ = shared.media_list.set(list);
        }
    })
}

#[test]
fn a_phone_lists_many_files_at_once() {
    let alice = Node::new("alice", 4);
    let (bob, list) = listed_phone("bob");
    let src = tempfile::tempdir().unwrap();
    let root = src.path().join("Trip");
    fs::create_dir_all(root.join("sub")).unwrap();
    for i in 0..700 {
        fs::write(root.join(format!("sub/{i}.txt")), format!("file {i}")).unwrap();
    }
    fs::write(root.join(".hidden"), b"hidden").unwrap();
    fs::write(root.join("broken.txt"), b"broken").unwrap();
    fs::write(root.join("empty.txt"), b"").unwrap();
    write_random(&root.join("big.bin"), 9 * 1024 * 1024, 5);
    let loose: Vec<PathBuf> = (0..5)
        .map(|i| {
            let path = src.path().join(format!("{i}.jpg"));
            fs::write(&path, format!("photo {i}")).unwrap();
            path
        })
        .collect();
    fs::create_dir_all(bob.downloads()).unwrap();
    fs::write(bob.downloads().join("3.jpg"), b"mine").unwrap();

    let mut all = vec![root.clone()];
    all.extend(loose);
    let sent = send::send(&alice.shared, bob.target(), all);
    assert_eq!(wait_finished(&sent), Status::Done);
    let got = bob.incoming(&sent.id);
    assert_eq!(wait_finished(&got), Status::Done);
    assert_same_tree(&root, &bob.downloads().join("Trip"));
    let read = |name: &str| fs::read(bob.downloads().join(name)).unwrap();
    assert_eq!(read("3.jpg"), b"mine");
    assert_eq!(read("3 (1).jpg"), b"photo 3");
    assert_eq!(read("4.jpg"), b"photo 4");
    // All small ones but the hidden and the broken one.
    assert_eq!(lock(&list.created).len(), 705);
    assert_eq!(list.ghosts(), 0);

    bob.shared.delete_transfer_here(&got.id, true).unwrap();
    assert_eq!(bob.download_names(), ["3.jpg"]);
}

/// 300 small files, by hand; item 0 is the folder.
fn many_items() -> Vec<Item> {
    let mut items = vec![Item::dir("Trip")];
    items.extend((1..=300).map(|i| Item::file(format!("Trip/{i}.txt"), 5)));
    items
}

#[test]
fn files_that_never_arrive_dont_stay_in_the_list() {
    for cancel in [false, true] {
        let alice = Node::new("alice", 1);
        let (bob, list) = listed_phone("bob");
        let mut s = start_by_hand(&alice, &bob, "first", None, many_items());
        send_by_hand(&mut s, &bob, "first", &many_items(), 1..51);
        wait_for(|| (list.ghosts() > 100).then_some(()));
        let incoming = bob.incoming("first");
        if cancel {
            incoming.cancel();
        }
        drop(s);
        wait_finished(&incoming);
        assert_eq!(list.ghosts(), 0);
        let left = fs::read_dir(bob.downloads().join("Trip")).map_or(0, Iterator::count);
        assert_eq!(left, if cancel { 0 } else { 50 });
    }
}

#[test]
fn a_phone_with_a_list_resumes_after_the_app_was_killed() {
    let alice = Node::new("alice", 1);
    let (bob, list) = listed_phone("bob");
    let mut before = start_by_hand(&alice, &bob, "first", None, many_items());
    send_by_hand(&mut before, &bob, "first", &many_items(), 1..51);
    wait_for(|| (list.ghosts() == 250).then_some(()));
    // As if killed while writing the 40th.
    let journal = bob
        .download_root()
        .join(".wireferry-incoming-first/placed.jsonl");
    let text = fs::read_to_string(&journal).unwrap();
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| !(l.contains("\"item\":40,") && l.contains("\"whole\"")))
        .collect();
    fs::write(&journal, kept.join("\n") + "\n").unwrap();
    let half = bob.downloads().join("Trip/40.txt");
    fs::write(&half, b"ha").unwrap();
    // The person changed one meanwhile that is sent again: it stays as it is.
    let changed = bob.downloads().join("Trip/45.txt");
    fs::write(&changed, b"my own notes").unwrap();

    let bob = killed(&bob, Some(list.clone()));
    assert_eq!(list.ghosts(), 0);
    assert!(!half.exists());
    let at = ask_resume_of(&alice, &bob, "first", &many_items()).unwrap();
    assert_eq!((at.item, at.offset), (40, 0));
    let mut s = start_by_hand(&alice, &bob, "second", Some(("first", at)), many_items());
    send_by_hand(&mut s, &bob, "second", &many_items(), 40..301);
    end_by_hand(&mut s);
    assert_eq!(wait_finished(&bob.incoming("second")), Status::Done);
    assert_eq!(list.ghosts(), 0);
    let trip = bob.downloads().join("Trip");
    for i in 1..=300u32 {
        let name = if i == 45 {
            "45 (1).txt".into()
        } else {
            format!("{i}.txt")
        };
        assert_eq!(fs::read(trip.join(name)).unwrap(), [i as u8; 5]);
    }
    assert_eq!(fs::read(&changed).unwrap(), b"my own notes");
    assert_eq!(fs::read_dir(&trip).unwrap().count(), 301);
    assert_eq!(bob.download_names(), ["Trip"]);
    drop(before);
}

#[test]
fn a_phone_receives_files_where_they_belong() {
    let alice = Node::new("alice", 4);
    let bob = phone("bob");
    let src = tempfile::tempdir().unwrap();
    let root = src.path().join("Trip");
    fs::create_dir_all(root.join("sub/deeper")).unwrap();
    fs::create_dir_all(root.join("empty-dir")).unwrap();
    fs::write(root.join("empty.txt"), b"").unwrap();
    for i in 0..40 {
        fs::write(root.join(format!("sub/{i}.txt")), format!("file {i}")).unwrap();
    }
    write_random(&root.join("sub/deeper/big.bin"), 21 * 1024 * 1024 + 9, 3);
    write_random(&root.join("one-chunk.bin"), proto::CHUNK as usize, 4);
    let loose = src.path().join("photo.jpg");
    fs::write(&loose, b"new").unwrap();
    let none = src.path().join("none.txt");
    fs::write(&none, b"").unwrap();
    // The names are taken already.
    fs::create_dir_all(bob.downloads().join("Trip")).unwrap();
    fs::write(bob.downloads().join("Trip/mine.txt"), b"mine").unwrap();
    fs::write(bob.downloads().join("photo.jpg"), b"old").unwrap();

    let sent = send::send(&alice.shared, bob.target(), vec![root.clone(), loose, none]);
    assert_eq!(wait_finished(&sent), Status::Done);
    let got = bob.incoming(&sent.id);
    assert_eq!(wait_finished(&got), Status::Done);
    assert_same_tree(&root, &bob.downloads().join("Trip (1)"));
    let read = |name: &str| fs::read(bob.downloads().join(name)).unwrap();
    assert_eq!(read("photo (1).jpg"), b"new");
    assert_eq!(read("photo.jpg"), b"old");
    let all = ["Trip", "Trip (1)", "none.txt", "photo (1).jpg", "photo.jpg"];
    assert_eq!(bob.download_names(), all);
    assert_eq!(got.snapshot().location, Some(bob.downloads()));

    // Deleting it removes only what it brought.
    bob.shared.delete_transfer_here(&got.id, true).unwrap();
    assert_eq!(bob.download_names(), ["Trip", "photo.jpg"]);
    assert_eq!(read("Trip/mine.txt"), b"mine");
}

/// With "Replace files with the same name", nothing is replaced before
/// everything has arrived.
#[test]
fn a_phone_replaces_files_only_at_the_end() {
    let alice = Node::new("alice", 1);
    let bob = phone("bob");
    lock(&bob.shared.config).overwrite = true;
    fs::create_dir_all(bob.downloads().join("Trip")).unwrap();
    fs::write(bob.downloads().join("Trip/0.txt"), b"old").unwrap();
    let mut s = trip(&alice, &bob, "first", None);
    send_items(&mut s, &bob, "first", 1..4);
    assert_eq!(
        fs::read(bob.downloads().join("Trip/0.txt")).unwrap(),
        b"old"
    );
}

const BIG: usize = 6 << 20;

/// A folder with five small files, a big one and another small one.
fn trip_items() -> Vec<Item> {
    let mut items = vec![Item::dir("Trip")];
    items.extend((0..5).map(|i| Item::file(format!("Trip/{i}.txt"), 5)));
    items.push(Item::file("Trip/big.bin", BIG as u64));
    items.push(Item::file("Trip/z.txt", 5));
    items
}

/// Alice starts sending it to Bob, by hand.
fn trip(alice: &Node, bob: &Node, id: &str, resume: Option<(&str, proto::Resume)>) -> SecureStream {
    start_by_hand(alice, bob, id, resume, trip_items())
}

fn start_by_hand(
    alice: &Node,
    bob: &Node,
    id: &str,
    resume: Option<(&str, proto::Resume)>,
    items: Vec<Item>,
) -> SecureStream {
    let port = bob.shared.listen_port.load(Ordering::Relaxed);
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut s = secure::connect(tcp, &alice.shared.identity, "uuid-alice")
        .unwrap()
        .unwrap();
    let header = Header {
        transfer_id: id.into(),
        sender_uuid: "uuid-alice".into(),
        sender_name: "alice".into(),
        resume_of: resume.map(|(old, _)| old.into()),
        resume: resume.map(|(_, at)| at),
        ..raw_header(items)
    };
    proto::write_header(&mut s, &header).unwrap();
    assert_eq!(proto::read_reply(&mut s).unwrap(), Ok(()));
    s
}

/// Sends those items, each byte being the item's number, and waits until
/// they are on disk. Of the big one only the first chunk unless `z.txt`
/// follows it.
fn send_items(s: &mut SecureStream, bob: &Node, id: &str, which: std::ops::Range<u32>) {
    send_by_hand(s, bob, id, &trip_items(), which);
}

fn send_by_hand(
    s: &mut SecureStream,
    bob: &Node,
    id: &str,
    items: &[Item],
    which: std::ops::Range<u32>,
) {
    let incoming = bob.incoming(id);
    let mut due = incoming.done.load(Ordering::Relaxed);
    for item in which.clone() {
        let size = items[item as usize].size;
        let mut offset = 0;
        while offset < size {
            let len = (size - offset).min(proto::CHUNK);
            let mut frame = [0u8; proto::FRAME_LEN];
            Frame {
                item,
                offset,
                len: len as u32,
            }
            .encode(&mut frame);
            s.write_all(&frame).unwrap();
            s.write_all(&vec![item as u8; len as usize]).unwrap();
            offset += len;
            due += len;
            if which.end == item + 1 {
                break;
            }
        }
    }
    wait_for(|| (incoming.done.load(Ordering::Relaxed) == due).then_some(()));
}

fn ask_resume(alice: &Node, bob: &Node, id: &str) -> Option<proto::Resume> {
    ask_resume_of(alice, bob, id, &trip_items())
}

fn ask_resume_of(alice: &Node, bob: &Node, id: &str, items: &[Item]) -> Option<proto::Resume> {
    let port = bob.shared.listen_port.load(Ordering::Relaxed);
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut s = secure::connect(tcp, &alice.shared.identity, "uuid-alice")
        .unwrap()
        .unwrap();
    let request = proto::ResumeRequest {
        sender_uuid: "uuid-alice".into(),
        sender_name: "alice".into(),
        sender_os: String::new(),
        sender_port: 0,
        app_version: String::new(),
        transfer_id: id.into(),
        manifest: proto::manifest_hash(items),
    };
    proto::write_resume_request(&mut s, &request).unwrap();
    proto::read_reply(&mut s).unwrap().ok()?;
    Some(proto::read_position(&mut s).unwrap())
}

fn trip_names(bob: &Node) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(bob.downloads().join("Trip"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn end_by_hand(s: &mut SecureStream) {
    let mut end = [0u8; proto::FRAME_LEN];
    Frame {
        item: proto::END_ITEM,
        offset: 0,
        len: 0,
    }
    .encode(&mut end);
    s.write_all(&end).unwrap();
    assert_eq!(proto::read_reply(s).unwrap(), Ok(()));
}

/// The end of the sender's side: every byte must be its item's number.
fn finish_trip(mut s: SecureStream, bob: &Node, id: &str) {
    end_by_hand(&mut s);
    assert_eq!(wait_finished(&bob.incoming(id)), Status::Done);
    for (i, item) in trip_items().iter().enumerate().skip(1) {
        let got = fs::read(bob.downloads().join(&item.path)).unwrap();
        assert_eq!(got.len() as u64, item.size, "{}", item.path);
        assert!(got.iter().all(|&b| b == i as u8), "{}", item.path);
    }
    assert_eq!(bob.download_names(), ["Trip"]);
}

#[test]
fn a_phone_resumes_a_folder_and_never_shows_half_a_file() {
    let alice = Node::new("alice", 1);
    let bob = phone("bob");
    let mut s = trip(&alice, &bob, "first", None);
    send_items(&mut s, &bob, "first", 1..7);
    // The big one isn't whole yet.
    let whole = ["0.txt", "1.txt", "2.txt", "3.txt", "4.txt"];
    assert_eq!(trip_names(&bob), whole);
    drop(s);
    assert!(matches!(
        wait_finished(&bob.incoming("first")),
        Status::Failed(_)
    ));
    assert_eq!(trip_names(&bob), whole);

    let at = wait_for(|| ask_resume(&alice, &bob, "first"));
    assert_eq!((at.item, at.offset), (6, proto::CHUNK));
    let mut s = trip(&alice, &bob, "second", Some(("first", at)));
    let mut frame = [0u8; proto::FRAME_LEN];
    let rest = BIG as u64 - proto::CHUNK;
    Frame {
        item: 6,
        offset: proto::CHUNK,
        len: rest as u32,
    }
    .encode(&mut frame);
    s.write_all(&frame).unwrap();
    s.write_all(&vec![6; rest as usize]).unwrap();
    send_items_only(&mut s, 7);
    finish_trip(s, &bob, "second");
}

/// A small one, without waiting.
fn send_items_only(s: &mut SecureStream, item: u32) {
    let mut frame = [0u8; proto::FRAME_LEN];
    Frame {
        item,
        offset: 0,
        len: 5,
    }
    .encode(&mut frame);
    s.write_all(&frame).unwrap();
    s.write_all(&[item as u8; 5]).unwrap();
}

/// Android ends an app without asking.
#[test]
fn a_phone_resumes_after_the_app_was_killed() {
    for sent in [1..4, 1..7] {
        let alice = Node::new("alice", 1);
        let bob = phone("bob");
        let mut before = trip(&alice, &bob, "first", None);
        send_items(&mut before, &bob, "first", sent.clone());
        // The app starts again and reads what is on disk.
        let bob = killed(&bob, None);
        // After the last whole file.
        let next = sent.end.min(6);
        let at = ask_resume(&alice, &bob, "first").unwrap();
        assert_eq!((at.item, at.offset), (next, 0));
        let mut s = trip(&alice, &bob, "second", Some(("first", at)));
        send_items(&mut s, &bob, "second", next..8);
        finish_trip(s, &bob, "second");
        drop(before);
    }
}

#[test]
fn a_phone_that_lost_a_received_file_gets_everything_again() {
    let alice = Node::new("alice", 1);
    let bob = phone("bob");
    let mut s = trip(&alice, &bob, "first", None);
    send_items(&mut s, &bob, "first", 1..5);
    drop(s);
    wait_finished(&bob.incoming("first"));
    wait_for(|| ask_resume(&alice, &bob, "first"));
    fs::remove_file(bob.downloads().join("Trip/1.txt")).unwrap();
    assert_eq!(ask_resume(&alice, &bob, "first"), None);
}

#[test]
fn cancelling_on_a_phone_removes_only_what_arrived() {
    let alice = Node::new("alice", 1);
    let bob = phone("bob");
    let mut s = trip(&alice, &bob, "first", None);
    send_items(&mut s, &bob, "first", 1..7);
    fs::write(bob.downloads().join("Trip/mine.txt"), b"mine").unwrap();
    let incoming = bob.incoming("first");
    incoming.cancel();
    drop(s);
    assert_eq!(wait_finished(&incoming), Status::Cancelled);
    assert_eq!(trip_names(&bob), ["mine.txt"]);
    assert_eq!(bob.download_names(), ["Trip"]);

    // Without a file of the person's own the folder goes too.
    fs::remove_dir_all(bob.downloads().join("Trip")).unwrap();
    let mut s = trip(&alice, &bob, "second", None);
    send_items(&mut s, &bob, "second", 1..4);
    let incoming = bob.incoming("second");
    incoming.cancel();
    drop(s);
    assert_eq!(wait_finished(&incoming), Status::Cancelled);
    assert!(bob.download_names().is_empty());
}

/// A week after it failed, what can be seen stays; what is hidden goes.
#[test]
fn what_a_phone_received_isnt_deleted_later() {
    let alice = Node::new("alice", 1);
    let bob = phone("bob");
    let mut s = trip(&alice, &bob, "first", None);
    send_items(&mut s, &bob, "first", 1..7);
    drop(s);
    wait_finished(&bob.incoming("first"));
    assert_eq!(bob.left_after_restart(), ["Trip"]);
    assert_eq!(trip_names(&bob).len(), 5);
}
