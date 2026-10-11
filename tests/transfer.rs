//! End-to-end tests: a real sender and receiver over loopback.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lanshare::config::{Config, Visibility};
use lanshare::model::{
    Delivery, Direction, Message, PendingContact, Shared, Status, Transfer, lock,
};
use lanshare::proto::{self, Frame, Header, Item};
use lanshare::secure::{self, DeviceTrust, Identity, PairingState, SecureStream};
use lanshare::send::{self, Target};
use lanshare::{recv, util};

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

    /// A node with adjusted settings.
    fn with(name: &str, adjust: impl FnOnce(&mut Config)) -> Node {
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
        Node {
            shared,
            port,
            _dir: dir,
        }
    }

    /// The download folder itself.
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
                .filter(|n| n.starts_with(".lanshare-incoming-")),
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

    /// The incoming transfer with `id`, once it exists.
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

/// An encrypted connection from a device that only exists in this test.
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

/// A LANShare speaking another protocol is told so, instead of being dropped.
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
    // LANSHARE_BENCH_STREAMS="8,1" picks the stream counts (and order) to measure.
    let counts: Vec<u32> = std::env::var("LANSHARE_BENCH_STREAMS")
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
    // LANSHARE_BENCH_FILES and LANSHARE_BENCH_FILE_SIZE (bytes) shape the
    // folder, LANSHARE_BENCH_STREAMS="4,1" picks the stream counts.
    let files = var("LANSHARE_BENCH_FILES", 10_000);
    let file_size = var("LANSHARE_BENCH_FILE_SIZE", 16 << 10);
    let counts: Vec<u32> = std::env::var("LANSHARE_BENCH_STREAMS")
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
            &format!("LANShare, {streams} stream(s)"),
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

    let t = send::retry(&alice.shared, bob.target(), &earlier);
    assert_eq!(wait_finished(&t), Status::Done);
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

    // LANShare starts again: the startup clean-up keeps it (it is fresh), and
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

/// The update master sends to every device it knows: online ones get it
/// now, an offline one when it is back, and only the master can do this.
#[test]
fn sending_to_everyone_reaches_offline_devices_when_they_are_back() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("notes.txt");
    fs::write(&f, b"for everyone").unwrap();

    // Bob is online; Carol is known but offline (her LANShare isn't running).
    let b = bob.target();
    alice
        .shared
        .upsert_peer(&b.uuid, &b.name, "windows", b.addrs);
    let dead = SocketAddr::from(([127, 0, 0, 1], 9));
    alice
        .shared
        .upsert_peer("uuid-carol", "carol", "windows", vec![dead]);
    lock(&alice.shared.peers)
        .get_mut("uuid-carol")
        .unwrap()
        .last_seen = None;

    // Only the update master sends to everyone.
    assert_eq!(
        send::send_to_everyone(&alice.shared, vec![f.clone()]),
        send::Everyone::default()
    );
    assert!(lock(&alice.shared.transfers).is_empty());
    let key = lanshare::update::generate_key();
    assert!(
        alice
            .shared
            .update_master
            .set(lanshare::update::Master::new(key))
            .is_ok()
    );

    let sent = send::send_to_everyone(&alice.shared, vec![f.clone()]);
    assert_eq!(
        sent,
        send::Everyone {
            sending: 1,
            waiting: 1
        }
    );
    let said = send::text_to_everyone(&alice.shared, "hello all".into());
    assert_eq!(said, sent);
    let transfer_to = |uuid: &str| {
        lock(&alice.shared.transfers)
            .iter()
            .find(|t| t.peer_uuid == uuid)
            .cloned()
            .unwrap()
    };
    let message_to = |uuid: &str| {
        lock(&alice.shared.messages)
            .iter()
            .find(|m| m.peer_uuid == uuid)
            .cloned()
            .unwrap()
    };
    assert_eq!(wait_finished(&transfer_to("uuid-bob")), Status::Done);
    assert_eq!(
        fs::read(bob.downloads().join("notes.txt")).unwrap(),
        b"for everyone"
    );
    wait_for(|| (message_to("uuid-bob").delivery() == Delivery::Delivered).then_some(()));

    // Carol's wait, also when the outbox looks again; Quit doesn't count them.
    let to_carol = transfer_to("uuid-carol");
    send::send_waiting(&alice.shared);
    assert_eq!(to_carol.status(), Status::Waiting);
    assert_eq!(message_to("uuid-carol").delivery(), Delivery::Waiting);
    assert_eq!(alice.shared.running_transfers(), 0);
    // A waiting transfer is stored as waiting, and comes back as one.
    let record = to_carol.record();
    assert_eq!(record.status, "waiting");
    assert_eq!(Transfer::from_record(record).status(), Status::Waiting);
    let record = message_to("uuid-carol").record();
    assert_eq!(record.status, "waiting");
    assert_eq!(Message::from_record(record).delivery(), Delivery::Waiting);

    // Carol starts LANShare and announces herself: both are sent.
    let carol = Node::with("carol", |_| {});
    let c = carol.target();
    alice
        .shared
        .upsert_peer(&c.uuid, &c.name, "windows", c.addrs);
    send::send_waiting(&alice.shared);
    assert_eq!(wait_finished(&to_carol), Status::Done);
    assert_eq!(
        fs::read(carol.download_root().join("alice").join("notes.txt")).unwrap(),
        b"for everyone"
    );
    wait_for(|| (message_to("uuid-carol").delivery() == Delivery::Delivered).then_some(()));
    let received = lock(&carol.shared.messages)
        .iter()
        .any(|m| m.text() == "hello all");
    assert!(received);
}

/// What waits longer than a week is given up, and can be retried as usual;
/// cancelling a waiting transfer ends it straight away.
#[test]
fn waiting_ends_after_a_week_or_when_cancelled() {
    let alice = Node::new("alice", 1);
    let old = chrono::Local::now() - chrono::Duration::days(8);
    let waiting = |id: &str, created| {
        Transfer::from_record(lanshare::model::TransferRecord {
            id: id.into(),
            peer: "uuid-carol".into(),
            direction: Direction::Outgoing,
            title: "notes.txt".into(),
            files: 0,
            total: 0,
            done: 0,
            status: "waiting".into(),
            error: None,
            created,
            elapsed_ms: 0,
            done_before: 0,
            location: None,
            sources: vec![PathBuf::from("C:/notes.txt")],
            seen: true,
        })
    };
    let expired = waiting("old", old);
    let recent = waiting("new", chrono::Local::now());
    lock(&alice.shared.transfers).extend([expired.clone(), recent.clone()]);
    let message = Message::from_record(lanshare::model::MessageRecord {
        id: "m".into(),
        peer: "uuid-carol".into(),
        direction: Direction::Outgoing,
        text: "hello".into(),
        created: old,
        edited: false,
        status: "waiting".into(),
        error: None,
        seen: true,
    });
    lock(&alice.shared.messages).push(message.clone());

    send::send_waiting(&alice.shared);
    assert_eq!(expired.status(), Status::Failed("Not delivered".into()));
    assert_eq!(message.delivery(), Delivery::Failed("Not delivered".into()));
    assert_eq!(recent.status(), Status::Waiting);

    recent.cancel();
    assert_eq!(recent.status(), Status::Cancelled);
}

/// Delete for me: what waits for a device is never sent; a transfer still
/// in progress (here, waiting for Accept) can't be removed.
#[test]
fn delete_for_me_stops_what_waits_and_spares_what_runs() {
    let alice = Node::new("alice", 1);
    let key = lanshare::update::generate_key();
    assert!(
        alice
            .shared
            .update_master
            .set(lanshare::update::Master::new(key))
            .is_ok()
    );
    let dead = SocketAddr::from(([127, 0, 0, 1], 9));
    alice
        .shared
        .upsert_peer("uuid-carol", "carol", "windows", vec![dead]);
    lock(&alice.shared.peers)
        .get_mut("uuid-carol")
        .unwrap()
        .last_seen = None;
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("notes.txt");
    fs::write(&f, b"notes").unwrap();
    send::send_to_everyone(&alice.shared, vec![f.clone()]);
    send::text_to_everyone(&alice.shared, "hello".into());
    let t = lock(&alice.shared.transfers)[0].clone();
    let m = lock(&alice.shared.messages)[0].clone();

    alice.shared.forget_message(&m.id);
    alice.shared.forget_transfer(&t.id, false).unwrap();
    assert_eq!(t.status(), Status::Cancelled);
    assert!(lock(&alice.shared.transfers).is_empty());
    assert!(lock(&alice.shared.messages).is_empty());

    // Carol comes back: nothing is left to send her.
    let carol = Node::with("carol", |_| {});
    let c = carol.target();
    alice
        .shared
        .upsert_peer(&c.uuid, &c.name, "windows", c.addrs);
    send::send_waiting(&alice.shared);
    std::thread::sleep(Duration::from_millis(300));
    assert!(lock(&carol.shared.messages).is_empty());
    assert!(lock(&carol.shared.transfers).is_empty());

    // An incoming request waiting for Accept is still in progress.
    let bob = Node::with("bob", |c| c.ask_before_receiving = true);
    let sent = send::send(&alice.shared, bob.target(), vec![f]);
    let incoming = bob.incoming(&sent.id);
    assert!(bob.shared.forget_transfer(&incoming.id, true).is_err());
    assert!(
        lock(&bob.shared.transfers)
            .iter()
            .any(|t| t.id == incoming.id)
    );
    incoming.decide(false);
}
