//! Checking the pairing code: two people compare a 6-digit code on their
//! screens to confirm that each PC holds the other's real key.
//!
//! Over an encrypted connection:
//!
//! ```text
//! initiator -> pair request with commitment = hash(initiator's random value)
//! responder <- reply | responder's random value (32 bytes)
//! initiator -> initiator's random value (32 bytes)
//! responder <- reply (fails if the value doesn't match the commitment)
//! ```
//!
//! The code is a hash of both keys and both random values. Someone in the
//! middle holds different keys towards each side, so the two screens show
//! different codes, unless they guess right: one chance in a million. The
//! commitment stops them from trying values until the codes match, because
//! each side's random value is fixed before the other one is known.

use std::io::{self, Read, Write};
use std::sync::Mutex;
use std::time::Instant;

use super::Key;
use crate::model::lock;
use crate::proto;

pub const NONCE_LEN: usize = 32;
pub type Nonce = [u8; NONCE_LEN];

/// A fresh random value.
pub fn nonce() -> Nonce {
    let mut n = [0u8; NONCE_LEN];
    getrandom::fill(&mut n).expect("Windows always provides random numbers");
    n
}

/// What the initiator sends before revealing `nonce`.
pub fn commitment(nonce: &Nonce) -> String {
    let mut h = blake3::Hasher::new_derive_key("LANShare 2026 pairing commitment");
    h.update(nonce);
    h.finalize().to_hex().to_string()
}

/// The 6-digit code both screens show.
pub fn code(initiator: &Key, responder: &Key, n_initiator: &Nonce, n_responder: &Nonce) -> u32 {
    let mut h = blake3::Hasher::new_derive_key("LANShare 2026 pairing code");
    h.update(&initiator.0);
    h.update(&responder.0);
    h.update(n_initiator);
    h.update(n_responder);
    let bytes: [u8; 8] = h.finalize().as_bytes()[..8].try_into().unwrap();
    (u64::from_be_bytes(bytes) % 1_000_000) as u32
}

/// "042 917"
pub fn format_code(code: u32) -> String {
    format!("{:03} {:03}", code / 1000, code % 1000)
}

/// The initiator's side, after sending its request. Returns the
/// responder's random value, or why the responder refused.
pub fn initiator_exchange(
    s: &mut (impl Read + Write),
    mine: &Nonce,
) -> io::Result<Result<Nonce, String>> {
    if let Err(reason) = proto::read_reply(s)? {
        return Ok(Err(reason));
    }
    let mut theirs = [0u8; NONCE_LEN];
    s.read_exact(&mut theirs)?;
    s.write_all(mine)?;
    Ok(proto::read_reply(s)?.map(|()| theirs))
}

/// The responder's side, after reading the request. Returns the
/// initiator's random value once it matched `commitment`.
pub fn responder_exchange(
    s: &mut (impl Read + Write),
    mine: &Nonce,
    their_commitment: &str,
) -> io::Result<Result<Nonce, String>> {
    let mut answer = vec![0u8];
    answer.extend_from_slice(mine);
    s.write_all(&answer)?;
    let mut theirs = [0u8; NONCE_LEN];
    s.read_exact(&mut theirs)?;
    if commitment(&theirs) != their_commitment {
        proto::write_reply(s, Err("the code check failed"))?;
        return Ok(Err("The code check failed".into()));
    }
    proto::write_reply(s, Ok(()))?;
    Ok(Ok(theirs))
}

/// Where a code check stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingState {
    Connecting,
    /// Both screens show this code; waiting for the person here to compare.
    Code(u32),
    Failed(String),
    /// The person here said the codes match.
    Confirmed,
    /// The person here said they don't match.
    Rejected,
    /// Closed without answering.
    Dismissed,
}

impl PairingState {
    pub fn is_open(&self) -> bool {
        matches!(self, Self::Connecting | Self::Code(_))
    }
}

/// One code check with a device, started here or by the other PC.
pub struct Pairing {
    pub id: String,
    pub peer_uuid: String,
    pub peer_name: String,
    /// The other PC started it.
    pub incoming: bool,
    pub created: Instant,
    state: Mutex<PairingState>,
    /// The other PC's key in this check; it is trusted once the codes match.
    key: Mutex<Option<Key>>,
}

impl Pairing {
    pub fn new(peer_uuid: &str, peer_name: &str, incoming: bool) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            peer_uuid: peer_uuid.into(),
            peer_name: peer_name.into(),
            incoming,
            created: Instant::now(),
            state: Mutex::new(PairingState::Connecting),
            key: Mutex::new(None),
        }
    }

    pub fn state(&self) -> PairingState {
        lock(&self.state).clone()
    }

    pub fn set_state(&self, state: PairingState) {
        *lock(&self.state) = state;
    }

    /// Both codes are known: show `code` for the key `key`.
    pub fn show_code(&self, key: Key, code: u32) {
        *lock(&self.key) = Some(key);
        self.set_state(PairingState::Code(code));
    }

    pub fn key(&self) -> Option<Key> {
        *lock(&self.key)
    }
}

#[cfg(test)]
mod tests {
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    use super::*;
    use crate::secure::{Identity, accept, connect};

    #[test]
    fn codes_are_six_digits_and_change_with_any_input() {
        let (a, b) = (Identity::generate().public, Identity::generate().public);
        let (n1, n2) = (nonce(), nonce());
        let c = code(&a, &b, &n1, &n2);
        assert!(c < 1_000_000);
        assert_eq!(code(&a, &b, &n1, &n2), c);
        let others = [
            code(&b, &a, &n1, &n2),
            code(&a, &b, &n2, &n1),
            code(&a, &Identity::generate().public, &n1, &n2),
            code(&a, &b, &nonce(), &n2),
        ];
        // A collision is possible in principle (1 in a million each).
        assert!(others.iter().filter(|&&o| o == c).count() == 0);
        assert_eq!(format_code(42917), "042 917");
        assert_eq!(format_code(7), "000 007");
    }

    #[test]
    fn both_sides_compute_the_same_code() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (a, b) = (Identity::generate(), Identity::generate());
        let n_a = nonce();
        let commit = commitment(&n_a);
        let b2 = b.clone();
        let responder = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut s = accept(tcp, &b2, "bob").unwrap().unwrap();
            let n_b = nonce();
            let n_a = responder_exchange(&mut s, &n_b, &commit).unwrap().unwrap();
            code(&s.remote().key, &b2.public, &n_a, &n_b)
        });
        let mut s = connect(TcpStream::connect(addr).unwrap(), &a, "alice")
            .unwrap()
            .unwrap();
        // (The pair request itself is sent by the caller, so it is left out here.)
        let n_b = initiator_exchange(&mut s, &n_a).unwrap().unwrap();
        let mine = code(&a.public, &s.remote().key, &n_a, &n_b);
        assert_eq!(mine, responder.join().unwrap());
    }

    #[test]
    fn a_wrong_reveal_is_refused() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (a, b) = (Identity::generate(), Identity::generate());
        let commit = commitment(&nonce());
        let responder = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut s = accept(tcp, &b, "bob").unwrap().unwrap();
            responder_exchange(&mut s, &nonce(), &commit).unwrap()
        });
        let mut s = connect(TcpStream::connect(addr).unwrap(), &a, "alice")
            .unwrap()
            .unwrap();
        assert!(initiator_exchange(&mut s, &nonce()).unwrap().is_err());
        assert!(responder.join().unwrap().is_err());
    }
}
