//! Fetching updates from the update master over loopback.

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ed25519_dalek::SigningKey;
use lanshare::config::Config;
use lanshare::model::Shared;
use lanshare::recv;
use lanshare::update::{self, Master, Package, Version};

/// Listeners in tests: Windows Firewall only asks about other addresses.
const LOOPBACK: std::net::IpAddr = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

struct Node {
    shared: Arc<Shared>,
    addr: SocketAddr,
    dir: tempfile::TempDir,
}

impl Node {
    fn new(name: &str) -> Node {
        let dir = tempfile::tempdir().unwrap();
        let shared = Shared::new(Config {
            uuid: format!("uuid-{name}"),
            name: name.into(),
            download_dir: dir.path().join("downloads"),
            ..Config::default()
        });
        let port = recv::start_on(&shared, LOOPBACK, 0).unwrap();
        Node {
            shared,
            addr: SocketAddr::from(([127, 0, 0, 1], port)),
            dir,
        }
    }

    /// A node that is the update master for `key` and hands out a
    /// (pretend) installer as `version`.
    fn master(key: &SigningKey, version: &str) -> (Node, Package) {
        let node = Node::new("master");
        let master = Master::new(key.clone());
        let installer = node.dir.path().join("LANShare-Setup.exe");
        // Big enough to take several reads.
        let contents: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&installer, contents).unwrap();
        let package = master
            .publish_in(
                &node.dir.path().join("update"),
                &installer,
                Version::parse(version).unwrap(),
            )
            .unwrap();
        assert!(node.shared.update_master.set(master).is_ok());
        (node, package)
    }

    fn fetched_dir(&self) -> PathBuf {
        self.dir.path().join("fetched")
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    fs::read(a).unwrap() == fs::read(b).unwrap()
}

#[test]
fn the_master_hands_out_its_update_and_it_arrives_intact() {
    let key = update::generate_key();
    let (master, published) = Node::master(&key, "99.0.0");
    let client = Node::new("client");

    let fetched = update::fetch(
        &[master.addr],
        &key.verifying_key(),
        Version::current(),
        &client.fetched_dir(),
    )
    .unwrap();
    assert_eq!(fetched.release, published.release);
    assert!(fetched.is_genuine(&key.verifying_key()));
    assert!(same_file(&fetched.installer, &published.installer));
    assert_eq!(
        fetched.installer,
        client.fetched_dir().join("LANShare-Setup-99.0.0.exe")
    );
}

#[test]
fn only_a_newer_update_signed_by_the_master_is_taken() {
    let key = update::generate_key();
    let (master, _) = Node::master(&key, "99.0.0");
    let client = Node::new("client");
    let dir = client.fetched_dir();

    // Signed with another key than the one this LANShare trusts.
    let other = update::generate_key().verifying_key();
    let refused = update::fetch(&[master.addr], &other, Version::current(), &dir).unwrap_err();
    assert!(refused.contains("not signed"), "{refused}");

    // Not newer than what this PC has.
    let newer = Version::parse("99.0.0").unwrap();
    let refused = update::fetch(&[master.addr], &key.verifying_key(), newer, &dir).unwrap_err();
    assert!(refused.contains("isn't newer"), "{refused}");

    // A PC that isn't the master has nothing to give.
    let plain = Node::new("plain");
    let refused = update::fetch(
        &[plain.addr],
        &key.verifying_key(),
        Version::current(),
        &dir,
    )
    .unwrap_err();
    assert!(refused.contains("no update"), "{refused}");

    // Nothing was kept.
    assert!(fs::read_dir(&dir).map_or(true, |mut d| d.next().is_none()));
}

#[test]
fn a_changed_installer_is_not_handed_out_as_genuine() {
    let key = update::generate_key();
    let (master, published) = Node::master(&key, "99.0.0");
    // Changed on the master after publishing.
    let mut bytes = fs::read(&published.installer).unwrap();
    bytes[1000] ^= 1;
    fs::write(&published.installer, bytes).unwrap();

    let client = Node::new("client");
    let refused = update::fetch(
        &[master.addr],
        &key.verifying_key(),
        Version::current(),
        &client.fetched_dir(),
    )
    .unwrap_err();
    assert!(refused.contains("damaged"), "{refused}");
}

#[test]
fn hearing_of_a_newer_update_fetches_it_and_makes_it_ready() {
    let key = update::generate_key();
    let (master, published) = Node::master(&key, "99.0.0");
    let client = Node::new("client");
    client
        .shared
        .updater
        .trust(key.verifying_key(), client.fetched_dir());

    update::noticed(&client.shared, "99.0.0", vec![master.addr]);
    let deadline = Instant::now() + Duration::from_secs(20);
    let ready = loop {
        if let Some(ready) = client.shared.updater.ready() {
            break ready;
        }
        assert!(Instant::now() < deadline, "the update never arrived");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(ready.release, published.release);
    assert!(same_file(&ready.installer, &published.installer));

    // The same version again is not fetched again.
    update::noticed(&client.shared, "99.0.0", vec![master.addr]);
    assert_eq!(client.shared.updater.ready(), Some(ready));
}
