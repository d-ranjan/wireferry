//! Confirming a PC's key with a number, after it changed (Windows was
//! reinstalled, its key file was lost...): the PC that is asked shows a
//! 6-digit number, its person tells it to the person asking (by phone or in
//! person), who types it on their own PC. Both PCs then trust each other's
//! current keys.
//!
//! Over an encrypted connection, after the request and its ok reply:
//!
//! ```text
//! requester -> TRY | SPAKE2 message                     (the number as typed)
//! responder <- ANSWER | SPAKE2 message | responder proof
//! requester -> PROOF | requester proof                  (the responder's proof matched)
//!           or WRONG                                     (it didn't: the person types again)
//! responder <- TRUSTED
//! either way   END | why                                 (declined, stopped, too many tries, expired)
//! ```
//!
//! SPAKE2 gives both sides the same secret only if both used the same
//! number, and both PCs' keys go into it. Someone in the middle holds other
//! keys towards each side, so they would have to guess the number. Each try
//! tests a single number, and there are [`TRIES`] of them: about three
//! chances in a million.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use spake2::{Ed25519Group, Identity as PakeId, Password, Spake2};

use super::{Key, SecureStream, SecureWriter};
use crate::model::lock;

/// How many numbers the person asking may type.
pub const TRIES: u8 = 3;
/// How long the asked PC shows its number.
pub const SHOWN_FOR: Duration = Duration::from_secs(5 * 60);

const PAKE_LEN: usize = 33;
const PROOF_LEN: usize = 32;

// Messages.
const TRY: u8 = 1;
const ANSWER: u8 = 2;
const PROOF: u8 = 3;
const WRONG: u8 = 4;
const TRUSTED: u8 = 5;
const END: u8 = 6;

// Why an END was sent.
const DECLINED: u8 = 1;
const STOPPED: u8 = 2;
const TOO_MANY: u8 = 3;
const EXPIRED: u8 = 4;

enum Msg {
    Try([u8; PAKE_LEN]),
    Answer([u8; PAKE_LEN], [u8; PROOF_LEN]),
    Proof([u8; PROOF_LEN]),
    Wrong,
    Trusted,
    End(u8),
}

fn bytes<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
    let mut b = [0u8; N];
    r.read_exact(&mut b)?;
    Ok(b)
}

fn read_msg(r: &mut impl Read) -> io::Result<Msg> {
    Ok(match bytes::<1>(r)?[0] {
        TRY => Msg::Try(bytes(r)?),
        ANSWER => Msg::Answer(bytes(r)?, bytes(r)?),
        PROOF => Msg::Proof(bytes(r)?),
        WRONG => Msg::Wrong,
        TRUSTED => Msg::Trusted,
        END => Msg::End(bytes::<1>(r)?[0]),
        _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "bad message")),
    })
}

/// A fresh number to show.
pub fn number() -> u32 {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("Windows always provides random numbers");
    (u64::from_be_bytes(b) % 1_000_000) as u32
}

/// "042 917"
pub fn format_number(n: u32) -> String {
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// The number typed in `s`: six digits, spaces allowed.
pub fn parse_number(s: &str) -> Option<u32> {
    let digits: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn password(number: u32) -> Password {
    Password::new(format!("{number:06}"))
}

fn ids(requester: &Key, responder: &Key) -> (PakeId, PakeId) {
    (PakeId::new(&requester.0), PakeId::new(&responder.0))
}

/// The requester's and the responder's proof that they hold `secret`.
fn proofs(secret: &[u8]) -> (blake3::Hash, blake3::Hash) {
    let k = blake3::derive_key("LANShare 2026 trust proof", secret);
    (
        blake3::keyed_hash(&k, b"requester"),
        blake3::keyed_hash(&k, b"responder"),
    )
}

/// Where a key confirmation stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingState {
    Connecting,
    /// The other PC asked: this number is shown until they type it.
    Showing(u32),
    /// The other PC shows a number; waiting for the person here to type it.
    /// `wrong` after a number that wasn't it.
    Typing {
        tries_left: u8,
        wrong: bool,
    },
    /// Checking the typed number.
    Checking,
    /// Both PCs trust each other's keys now.
    Confirmed,
    Failed(String),
    /// Closed here, or ended without anything to tell the person here.
    Dismissed,
}

impl PairingState {
    pub fn is_open(&self) -> bool {
        matches!(
            self,
            Self::Connecting | Self::Showing(_) | Self::Typing { .. } | Self::Checking
        )
    }
}

/// What reaches the thread running a request: the person here, or the other PC.
enum Event {
    Typed(u32),
    Closed,
    Got(io::Result<Msg>),
}

/// One key confirmation with a device, asked here or by the other PC.
pub struct Pairing {
    pub id: String,
    pub peer_uuid: String,
    pub peer_name: String,
    /// The other PC asked (this PC shows the number).
    pub incoming: bool,
    state: Mutex<PairingState>,
    /// To the thread running it, once connected.
    events: Mutex<Option<Sender<Event>>>,
}

impl Pairing {
    pub fn new(peer_uuid: &str, peer_name: &str, incoming: bool) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            peer_uuid: peer_uuid.into(),
            peer_name: peer_name.into(),
            incoming,
            state: Mutex::new(PairingState::Connecting),
            events: Mutex::new(None),
        }
    }

    pub fn state(&self) -> PairingState {
        lock(&self.state).clone()
    }

    /// Move on to `state`, unless the person here closed it.
    pub fn update(&self, state: PairingState) {
        let mut s = lock(&self.state);
        if *s != PairingState::Dismissed {
            *s = state;
        }
    }

    /// The person here typed `number`.
    pub fn submit(&self, number: u32) {
        let mut state = lock(&self.state);
        if matches!(*state, PairingState::Typing { .. }) {
            *state = PairingState::Checking;
            drop(state);
            self.send(Event::Typed(number));
        }
    }

    /// The person here closed it (or declined).
    pub fn close(&self) {
        let mut state = lock(&self.state);
        if state.is_open() || matches!(*state, PairingState::Failed(_)) {
            *state = PairingState::Dismissed;
            drop(state);
            self.send(Event::Closed);
        }
    }

    fn send(&self, event: Event) {
        if let Some(tx) = &*lock(&self.events) {
            let _ = tx.send(event);
        }
    }
}

/// The connection while a request runs: one thread reads the other PC's
/// messages into the same queue as the person's answers.
struct Session {
    writer: SecureWriter,
    events: Receiver<Event>,
    tcp: TcpStream,
}

impl Session {
    fn start(s: SecureStream, pairing: &Pairing) -> io::Result<Self> {
        // Reading waits as long as the people need; the reader ends when this is dropped.
        s.set_timeouts(None, Some(Duration::from_secs(15)));
        let tcp = s.tcp().try_clone()?;
        let (mut reader, writer) = s.split();
        let (tx, events) = mpsc::channel();
        let got = tx.clone();
        thread::Builder::new()
            .name("pair-read".into())
            .spawn(move || {
                loop {
                    let msg = read_msg(&mut reader);
                    let ended = msg.is_err();
                    if got.send(Event::Got(msg)).is_err() || ended {
                        break;
                    }
                }
            })?;
        *lock(&pairing.events) = Some(tx);
        Ok(Self {
            writer,
            events,
            tcp,
        })
    }

    /// The next event, or `None` once `deadline` has passed.
    fn next(&self, deadline: Instant) -> Option<Event> {
        let left = deadline.saturating_duration_since(Instant::now());
        self.events.recv_timeout(left).ok()
    }

    fn send(&mut self, tag: u8, parts: &[&[u8]]) -> io::Result<()> {
        let mut out = vec![tag];
        for part in parts {
            out.extend_from_slice(part);
        }
        self.writer.write_all(&out)
    }

    fn end(&mut self, why: u8) {
        let _ = self.send(END, &[&[why]]);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.tcp.shutdown(Shutdown::Both);
    }
}

/// The asked PC's side, after its ok reply: shows a new number for
/// `shown_for` until the person asking proves they know it. `true` once
/// both PCs trust each other's keys (the caller stores the other one's).
pub fn respond(
    s: SecureStream,
    pairing: &Pairing,
    me: &Key,
    shown_for: Duration,
    notify: &dyn Fn(),
) -> bool {
    let name = pairing.peer_name.clone();
    let them = s.remote().key;
    let mut session = match Session::start(s, pairing) {
        Ok(session) => session,
        Err(e) => {
            log::info!("trust request from {name}: {e}");
            return false;
        }
    };
    let number = number();
    pairing.update(PairingState::Showing(number));
    notify();
    let deadline = Instant::now() + shown_for;
    let (id_a, id_b) = ids(&them, me);
    let mut tries = 0;
    // The requester's proof for the latest try.
    let mut expected: Option<blake3::Hash> = None;
    loop {
        let Some(event) = session.next(deadline) else {
            log::info!("the number for {name} expired");
            session.end(EXPIRED);
            return false;
        };
        match event {
            Event::Closed => {
                log::info!("declined to trust {name}");
                session.end(DECLINED);
                return false;
            }
            Event::Typed(_) => {}
            Event::Got(Ok(Msg::Try(theirs))) if expected.is_none() && tries < TRIES => {
                tries += 1;
                let (pake, mine) = Spake2::<Ed25519Group>::start_b(&password(number), &id_a, &id_b);
                let Ok(secret) = pake.finish(&theirs) else {
                    session.end(STOPPED);
                    return false;
                };
                let (requester, responder) = proofs(&secret);
                expected = Some(requester);
                if session
                    .send(ANSWER, &[&mine, responder.as_bytes()])
                    .is_err()
                {
                    return false;
                }
            }
            Event::Got(Ok(Msg::Wrong)) if expected.is_some() => {
                expected = None;
                if tries == TRIES {
                    log::info!("{name} typed a wrong number {TRIES} times");
                    session.end(TOO_MANY);
                    return false;
                }
            }
            Event::Got(Ok(Msg::Proof(p))) if expected == Some(blake3::Hash::from(p)) => {
                return session.send(TRUSTED, &[]).is_ok();
            }
            Event::Got(Ok(Msg::End(_)) | Err(_)) => {
                log::info!("{name} stopped confirming its key");
                return false;
            }
            Event::Got(Ok(_)) => {
                log::warn!("unexpected message while confirming the key of {name}");
                session.end(STOPPED);
                return false;
            }
        }
    }
}

/// How a request asked here ended, if not with trust.
#[derive(Debug, PartialEq, Eq)]
pub enum Ending {
    /// The person here closed it.
    Closed,
    /// What to tell the person here.
    Failed(String),
}

/// The asking PC's side, after the ok reply: waits for the numbers the
/// person here types ([`Pairing::submit`]). `Ok` once both PCs trust each
/// other's keys (the caller stores the other one's).
pub fn request(
    s: SecureStream,
    pairing: &Pairing,
    me: &Key,
    notify: &dyn Fn(),
) -> Result<(), Ending> {
    let name = pairing.peer_name.clone();
    let lost = || Ending::Failed(format!("Lost the connection to {name}. Ask again."));
    let them = s.remote().key;
    let mut session = Session::start(s, pairing).map_err(|_| lost())?;
    if pairing.state() == PairingState::Dismissed {
        session.end(STOPPED);
        return Err(Ending::Closed);
    }
    pairing.update(PairingState::Typing {
        tries_left: TRIES,
        wrong: false,
    });
    notify();
    // The other PC ends it when its number expires; this only covers it vanishing.
    let deadline = Instant::now() + SHOWN_FOR + Duration::from_secs(30);
    let (id_a, id_b) = ids(me, &them);
    let mut tries = 0;
    let mut pending: Option<Spake2<Ed25519Group>> = None;
    let mut proven = false;
    loop {
        let Some(event) = session.next(deadline) else {
            session.end(STOPPED);
            return Err(Ending::Failed("The number expired. Ask again.".into()));
        };
        match event {
            Event::Closed => {
                session.end(STOPPED);
                return Err(Ending::Closed);
            }
            Event::Typed(n) if pending.is_none() && !proven && tries < TRIES => {
                tries += 1;
                let (pake, mine) = Spake2::<Ed25519Group>::start_a(&password(n), &id_a, &id_b);
                session.send(TRY, &[&mine]).map_err(|_| lost())?;
                pending = Some(pake);
            }
            Event::Typed(_) => {}
            Event::Got(Ok(Msg::Answer(theirs, proof))) if pending.is_some() => {
                let pake = pending.take().expect("checked above");
                let mine = pake.finish(&theirs).ok().and_then(|secret| {
                    let (mine, theirs) = proofs(&secret);
                    (theirs == blake3::Hash::from(proof)).then_some(mine)
                });
                if let Some(mine) = mine {
                    session
                        .send(PROOF, &[mine.as_bytes()])
                        .map_err(|_| lost())?;
                    proven = true;
                    continue;
                }
                session.send(WRONG, &[]).map_err(|_| lost())?;
                if tries == TRIES {
                    return Err(Ending::Failed(format!(
                        "That wasn't the number {TRIES} times. Ask again for a new one."
                    )));
                }
                pairing.update(PairingState::Typing {
                    tries_left: TRIES - tries,
                    wrong: true,
                });
                notify();
            }
            Event::Got(Ok(Msg::Trusted)) if proven => return Ok(()),
            Event::Got(Ok(Msg::End(why))) => {
                return Err(Ending::Failed(match why {
                    DECLINED => format!("{name} declined."),
                    EXPIRED => "The number expired. Ask again.".into(),
                    TOO_MANY => {
                        format!("That wasn't the number {TRIES} times. Ask again for a new one.")
                    }
                    _ => format!("{name} stopped. Ask again."),
                }));
            }
            Event::Got(Err(_)) => return Err(lost()),
            Event::Got(Ok(_)) => {
                session.end(STOPPED);
                return Err(lost());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;

    use super::*;
    use crate::secure::{Identity, accept, connect};

    #[test]
    fn numbers_are_six_digits_and_typed_loosely() {
        for _ in 0..100 {
            assert!(number() < 1_000_000);
        }
        assert_eq!(format_number(42917), "042 917");
        assert_eq!(format_number(7), "000 007");
        assert_eq!(parse_number("042 917"), Some(42917));
        assert_eq!(parse_number(" 042917 "), Some(42917));
        assert_eq!(parse_number("42917"), None);
        assert_eq!(parse_number("0429171"), None);
        assert_eq!(parse_number("04a917"), None);
    }

    /// A request between two fresh PCs: the requester's thread, and the
    /// responder's request with its thread's result.
    struct Run {
        requester: Arc<Pairing>,
        responder: Arc<Pairing>,
        asked: thread::JoinHandle<Result<(), Ending>>,
        answered: thread::JoinHandle<bool>,
    }

    fn run(shown_for: Duration) -> Run {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (a, b) = (Identity::generate(), Identity::generate());
        let requester = Arc::new(Pairing::new("bob", "Bob", false));
        let responder = Arc::new(Pairing::new("alice", "Alice", true));
        let p = responder.clone();
        let answered = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let s = accept(tcp, &b, "bob").unwrap().unwrap();
            respond(s, &p, &b.public, shown_for, &|| {})
        });
        let p = requester.clone();
        let asked = thread::spawn(move || {
            let s = connect(TcpStream::connect(addr).unwrap(), &a, "alice")
                .unwrap()
                .unwrap();
            request(s, &p, &a.public, &|| {})
        });
        Run {
            requester,
            responder,
            asked,
            answered,
        }
    }

    fn wait<T>(mut f: impl FnMut() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(v) = f() {
                return v;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn shown(p: &Pairing) -> u32 {
        wait(|| match p.state() {
            PairingState::Showing(n) => Some(n),
            _ => None,
        })
    }

    fn typing(p: &Pairing) -> (u8, bool) {
        wait(|| match p.state() {
            PairingState::Typing { tries_left, wrong } => Some((tries_left, wrong)),
            _ => None,
        })
    }

    fn wrong(n: u32) -> u32 {
        (n + 1) % 1_000_000
    }

    #[test]
    fn the_right_number_makes_both_trust_each_other() {
        let r = run(SHOWN_FOR);
        let n = shown(&r.responder);
        assert_eq!(typing(&r.requester), (TRIES, false));
        r.requester.submit(n);
        assert_eq!(r.asked.join().unwrap(), Ok(()));
        assert!(r.answered.join().unwrap());
    }

    #[test]
    fn a_wrong_number_can_be_typed_again() {
        let r = run(SHOWN_FOR);
        let n = shown(&r.responder);
        typing(&r.requester);
        r.requester.submit(wrong(n));
        assert_eq!(typing(&r.requester), (TRIES - 1, true));
        r.requester.submit(n);
        assert_eq!(r.asked.join().unwrap(), Ok(()));
        assert!(r.answered.join().unwrap());
    }

    #[test]
    fn three_wrong_numbers_end_it() {
        let r = run(SHOWN_FOR);
        let n = shown(&r.responder);
        for _ in 0..TRIES {
            typing(&r.requester);
            r.requester.submit(wrong(n));
        }
        assert!(matches!(r.asked.join().unwrap(), Err(Ending::Failed(_))));
        assert!(!r.answered.join().unwrap());
    }

    #[test]
    fn declining_tells_the_requester() {
        let r = run(SHOWN_FOR);
        shown(&r.responder);
        typing(&r.requester);
        r.responder.close();
        assert_eq!(
            r.asked.join().unwrap(),
            Err(Ending::Failed("Bob declined.".into()))
        );
        assert!(!r.answered.join().unwrap());
    }

    #[test]
    fn the_requester_can_stop() {
        let r = run(SHOWN_FOR);
        shown(&r.responder);
        typing(&r.requester);
        r.requester.close();
        assert_eq!(r.asked.join().unwrap(), Err(Ending::Closed));
        assert!(!r.answered.join().unwrap());
    }

    #[test]
    fn the_number_expires() {
        let r = run(Duration::from_millis(300));
        shown(&r.responder);
        assert_eq!(
            r.asked.join().unwrap(),
            Err(Ending::Failed("The number expired. Ask again.".into()))
        );
        assert!(!r.answered.join().unwrap());
    }

    /// Someone in the middle answers as the asked PC without its number: the
    /// requester never accepts them.
    #[test]
    fn a_responder_without_the_number_is_not_confirmed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (a, mallory) = (Identity::generate(), Identity::generate());
        let fake = Arc::new(Pairing::new("alice", "Alice", true));
        let p = fake.clone();
        let answered = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let s = accept(tcp, &mallory, "bob").unwrap().unwrap();
            respond(s, &p, &mallory.public, SHOWN_FOR, &|| {})
        });
        let requester = Arc::new(Pairing::new("bob", "Bob", false));
        let p = requester.clone();
        let asked = thread::spawn(move || {
            let s = connect(TcpStream::connect(addr).unwrap(), &a, "alice")
                .unwrap()
                .unwrap();
            request(s, &p, &a.public, &|| {})
        });
        // The person reads out the real PC's number, which Mallory doesn't know.
        let real_number = wrong(shown(&fake));
        for _ in 0..TRIES {
            typing(&requester);
            requester.submit(real_number);
        }
        assert!(matches!(asked.join().unwrap(), Err(Ending::Failed(_))));
        assert!(!answered.join().unwrap());
    }
}
