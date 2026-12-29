//! What any device on the network can broadcast.
#![no_main]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use libfuzzer_sys::fuzz_target;
use wireferry::discovery::hear;

fuzz_target!(|data: &[u8]| {
    let own = [(Ipv4Addr::new(192, 168, 1, 2), Ipv4Addr::new(255, 255, 255, 0))];
    for from in [
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 7)),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ] {
        if let Some(heard) = hear(data, from, &own) {
            // The receiver takes the first one without looking.
            assert!(!heard.addrs.is_empty());
        }
    }
});
