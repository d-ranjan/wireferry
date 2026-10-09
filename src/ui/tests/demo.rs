//! Demo data: several devices with messages and transfers in every state.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use lanshare::config::{Appearance, Config};
use lanshare::model::{
    Delivery, Direction, Message, PendingContact, Shared, Status, Transfer, lock,
};
use lanshare::secure::Identity;

/// A populated state: several peers and transfers in every status.
pub fn demo(appearance: Appearance) -> Arc<Shared> {
    let shared = Shared::new(Config {
        uuid: "me".into(),
        name: "Dipu's Laptop".into(),
        download_dir: PathBuf::from("C:/Users/DR/Downloads/LANShare"),
        streams: 4,
        appearance,
        ..Config::default()
    });
    shared.listen_port.store(41818, Ordering::Relaxed);
    let addr = |n: u8| vec![SocketAddr::from(([192, 168, 1, n], 41818))];
    shared.upsert_peer("office", "Office Desktop", "windows", addr(20));
    shared.upsert_peer("pixel", "Pixel Studio", "windows", addr(31));
    shared.upsert_peer("mac", "Reception PC", "windows", addr(42));
    shared.upsert_peer("media", "Media Server", "windows", addr(5));
    shared.upsert_peer("design", "Design Laptop", "windows", addr(77));
    if let Some(p) = lock(&shared.peers).get_mut("media") {
        p.last_seen = Some(Instant::now() - Duration::from_secs(120));
    }
    // Contacts head the list; the others are just on the network.
    for uuid in ["office", "pixel", "media"] {
        shared.trust.add_contact(uuid, &Identity::generate().public);
    }
    lock(&shared.contact_requests).insert(
        "design".into(),
        PendingContact {
            id: "request".into(),
            name: "Design Laptop".into(),
            incoming: true,
        },
    );

    let add = |peer: &str,
               dir: Direction,
               title: &str,
               files: usize,
               total: u64,
               done: u64,
               status: Status| {
        let t = Transfer::new(
            format!("{peer}-{title}"),
            peer.into(),
            dir,
            title.into(),
            vec![],
        );
        t.set_title(title.into(), files);
        t.total.store(total, Ordering::Relaxed);
        t.add_done(done);
        if status != Status::Connecting {
            t.set_status(Status::Running);
        }
        if status != Status::Running {
            t.set_status(status);
        }
        if dir == Direction::Incoming && done == total {
            t.mark_seen();
        }
        shared.add_transfer(t);
    };
    let say = |peer: &str, dir: Direction, text: &str, delivery: Delivery| {
        let m = Message::new(format!("{peer}-{text}"), peer.into(), dir, text.into());
        if dir == Direction::Outgoing {
            m.set_delivery(delivery);
        } else {
            m.mark_seen();
        }
        shared.add_message(m);
    };
    const MB: u64 = 1 << 20;
    say(
        "office",
        Direction::Incoming,
        "Hi! Could you send me the Q3 report?",
        Delivery::Delivered,
    );
    add(
        "office",
        Direction::Outgoing,
        "Q3-report.pdf",
        1,
        4 * MB,
        4 * MB,
        Status::Done,
    );
    say(
        "office",
        Direction::Incoming,
        "Got it, thanks!
Can you also send the build artifacts and the Ubuntu image?",
        Delivery::Delivered,
    );
    say(
        "office",
        Direction::Outgoing,
        "Sure, sending them now.",
        Delivery::Delivered,
    );
    add(
        "office",
        Direction::Outgoing,
        "build-artifacts",
        96,
        512 * MB,
        130 * MB,
        Status::Failed("Office Desktop stopped the transfer".into()),
    );
    add(
        "office",
        Direction::Outgoing,
        "ubuntu-24.04-desktop-amd64.iso",
        1,
        5900 * MB,
        3660 * MB,
        Status::Running,
    );
    add(
        "office",
        Direction::Incoming,
        "invoices-2026",
        14,
        22 * MB,
        0,
        Status::Pending,
    );
    add(
        "pixel",
        Direction::Incoming,
        "song.flac",
        1,
        38 * MB,
        0,
        Status::Connecting,
    );
    add(
        "media",
        Direction::Outgoing,
        "movies",
        12,
        41000 * MB,
        41000 * MB,
        Status::Done,
    );
    say(
        "design",
        Direction::Incoming,
        "Morning! Are the mockups ready?",
        Delivery::Delivered,
    );
    say(
        "design",
        Direction::Outgoing,
        "Almost, give me ten minutes.",
        Delivery::Delivered,
    );
    say(
        "design",
        Direction::Incoming,
        "Great, thanks.
Could you also share the font files?",
        Delivery::Delivered,
    );
    add(
        "design",
        Direction::Outgoing,
        "mockups-v3.zip",
        1,
        86 * MB,
        86 * MB,
        Status::Done,
    );
    say(
        "design",
        Direction::Outgoing,
        "Here you go. The fonts are licensed for internal use only, so please don't put them on the website build. I'll ask about a web licence this afternoon.",
        Delivery::Delivered,
    );
    say("design", Direction::Outgoing, "Ok?", Delivery::Sending);
    say(
        "media",
        Direction::Outgoing,
        "Are you there?",
        Delivery::Failed("Couldn't connect to Media Server".into()),
    );
    shared
}
