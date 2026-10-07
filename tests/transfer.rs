//! End-to-end tests: a real sender and receiver over loopback.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lanshare::config::Config;
use lanshare::model::{Delivery, Direction, Message, Shared, Status, Transfer, lock};
use lanshare::proto::{self, Frame, Header, Item};
use lanshare::secure::{self, DeviceTrust, Identity, PairingState, SecureStream};
use lanshare::send::{self, Target};
use lanshare::{recv, util};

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
        let port = recv::start(&shared, 0).unwrap();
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
    let blocker = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let taken = blocker.local_addr().unwrap().port();
    assert!(recv::restart(&receiver.shared, taken).is_err());
    assert_eq!(current(), old, "the old port keeps working");

    // Moving to a free port closes the old one and receives on the new one.
    let free = std::net::TcpListener::bind("0.0.0.0:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert_eq!(recv::restart(&receiver.shared, free).unwrap(), free);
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
    let header = raw_header(vec![Item {
        path: "../escaped.txt".into(),
        size: 1,
        dir: false,
    }]);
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
    let header = raw_header(vec![Item {
        path: "victim.bin".into(),
        size: 10,
        dir: false,
    }]);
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
    // ...and removes the partial file (and its staging folder).
    assert!(
        receiver.download_names().is_empty(),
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
fn unverified_devices_are_asked_even_when_asking_is_off() {
    let sender = Node::new("alice", 1);
    let receiver = Node::with("bob", |c| c.ask_unverified = true);
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("a.txt");
    fs::write(&f, b"a").unwrap();

    // First contact: the key is only remembered, the code wasn't checked.
    let t = send::send(&sender.shared, receiver.target(), vec![f.clone()]);
    let incoming = receiver.incoming(&t.id);
    wait_for(|| (incoming.status() == Status::Pending).then_some(()));
    assert!(receiver.download_names().is_empty());
    incoming.decide(true);
    assert_eq!(wait_finished(&t), Status::Done);

    // After the code check there is no more asking.
    let uuid = lock(&sender.shared.config).uuid.clone();
    receiver
        .shared
        .trust
        .confirm(&uuid, &sender.shared.identity.public);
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
/// refused until the people check the code together.
#[test]
fn a_device_with_another_key_is_refused_until_the_code_is_checked() {
    let alice = Node::new("alice", 1);
    let bob = Node::new("bob", 1);
    let m = send::send_text(&alice.shared, bob.target(), "hi".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    assert_eq!(
        bob.shared.trust.state("uuid-alice"),
        DeviceTrust::Remembered
    );

    // Something else claims to be Alice (or Alice's PC lost its key).
    let impostor = Node::with("alice", |c| c.uuid = "uuid-alice".into());
    let m = send::send_text(&impostor.shared, bob.target(), "trust me".into());
    assert_eq!(
        wait_delivery(&m),
        Delivery::Failed("bob couldn't confirm this PC. Check the code together.".into())
    );
    assert_eq!(bob.shared.trust.state("uuid-alice"), DeviceTrust::Changed);
    assert_eq!(lock(&bob.shared.messages).len(), 1);

    // Checking the code accepts the new key once the person at Bob's PC confirms it.
    let check = send::pair(&impostor.shared, bob.target());
    let mine = wait_for(|| match check.state() {
        PairingState::Code(c) => Some(c),
        PairingState::Connecting => None,
        other => panic!("{other:?}"),
    });
    let theirs = wait_for(|| lock(&bob.shared.pairings).get("uuid-alice").cloned());
    assert!(theirs.incoming);
    assert_eq!(
        theirs.state(),
        PairingState::Code(mine),
        "both screens show the same code"
    );
    bob.shared.answer_pairing(&theirs, true);
    assert_eq!(bob.shared.trust.state("uuid-alice"), DeviceTrust::Verified);
    let m = send::send_text(&impostor.shared, bob.target(), "now?".into());
    assert_eq!(wait_delivery(&m), Delivery::Delivered);
    // ...and the old key is the one refused now.
    let m = send::send_text(&alice.shared, bob.target(), "me again".into());
    assert!(matches!(wait_delivery(&m), Delivery::Failed(_)));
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
        Status::Failed("Couldn't confirm this is bob. Check the code together.".into())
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
