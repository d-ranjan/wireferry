//! A sender and a receiver without the window, for timing transfers next to
//! other apps (tools/benchmark, docs/testing.md#against-other-apps). Same
//! engine, settings and encryption as the app; the receiver asks before
//! receiving, on its terminal.
//!
//! bench_peer receive <ip> <port> <download folder>
//! bench_peer send <ip> <port> <file or folder>

use std::collections::HashSet;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use wireferry::config::Config;
use wireferry::model::{Shared, Status, lock};
use wireferry::recv;
use wireferry::send::{self, Target};

const RECEIVER: &str = "bench-receiver";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, ip, port, path] = &args[..] else {
        panic!("receive|send <ip> <port> <path>");
    };
    let ip: IpAddr = ip.parse().expect("an IP address");
    let port: u16 = port.parse().expect("a port");
    let path = PathBuf::from(path);
    match mode.as_str() {
        "receive" => receive(ip, port, path),
        "send" => send(SocketAddr::new(ip, port), path),
        _ => panic!("receive or send"),
    }
}

fn receive(ip: IpAddr, port: u16, folder: PathBuf) {
    let shared = Shared::open(Config {
        uuid: RECEIVER.into(),
        name: "Receiver".into(),
        download_dir: folder,
        ask_before_receiving: true,
        ..Config::default()
    });
    recv::start_on(&shared, ip, port).expect("listen");
    say("Ready");
    let mut asked = HashSet::new();
    loop {
        let waiting: Vec<_> = lock(&shared.transfers)
            .iter()
            .filter(|t| t.status() == Status::Pending && !asked.contains(&t.id))
            .cloned()
            .collect();
        for t in waiting {
            asked.insert(t.id.clone());
            say("Accept? Y/N");
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer).expect("an answer");
            t.decide(answer.trim() == "y");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn send(to: SocketAddr, path: PathBuf) {
    let shared = Shared::open(Config {
        uuid: "bench-sender".into(),
        name: "Sender".into(),
        ..Config::default()
    });
    let target = Target {
        uuid: RECEIVER.into(),
        name: "Receiver".into(),
        addrs: vec![to],
    };
    let t = send::send(&shared, target, vec![path]);
    while !t.status().is_finished() {
        std::thread::sleep(Duration::from_millis(1));
    }
    if t.status() != Status::Done {
        eprintln!("{:?}", t.status());
        std::process::exit(1);
    }
}

fn say(line: &str) {
    println!("{line}");
    std::io::stdout().flush().expect("stdout");
}
