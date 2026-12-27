//! See `docs/architecture.md#why-its-fast` (the writer thread),
//! `docs/security.md#what-the-receiver-guards-against` and
//! `docs/protocol.md#resuming` (the staging folder).

mod in_place;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use self::in_place::InPlace;
use crate::model::{Direction, Message, PendingContact, Shared, Status, Transfer, lock};
use crate::proto::{
    self, ChangeRequest, ContactOp, ContactRequest, CoworkRequest, FRAME_LEN, Frame, Header, Item,
    MAX_CHUNK, PairRequest, Request, Resume, ResumeRequest, TextMessage,
};
use crate::secure::{self, Pairing, PairingState, SecureStream, pairing};
use crate::util;

/// Chunks buffered while waiting for an earlier chunk from a slower stream.
const REORDER_LIMIT: usize = 96 << 20;
/// Give up when no data arrives for this long.
const STALL_TIMEOUT: Duration = Duration::from_secs(120);
const TICK: Duration = Duration::from_millis(200);
/// How long an incoming request waits for the user (the sender gives up at 120 s).
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(110);
const STAGING_PREFIX: &str = ".wireferry-incoming-";
/// A connection must have finished its handshake and said what it wants by then.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Once a connection has made its request.
const IO_TIMEOUT: Duration = Duration::from_secs(60);
/// Connections handled at once, in all and from one address (a transfer
/// uses up to 16, a shared-folder session one).
const MAX_CONNECTIONS: usize = 256;
pub const MAX_PER_ADDRESS: usize = 48;
/// How many small files are written at the same time, when they go straight
/// into the download folder.
const SAVERS: usize = 8;
/// Files at least this big get their full size reserved when they are created.
const PREALLOCATE: u64 = 4 << 20;
/// Failed transfers kept for resuming; the oldest goes first.
const MAX_PARTIALS: usize = 8;
pub const KEEP_PARTIALS: Duration = Duration::from_secs(7 * 24 * 3600);

/// Before receiving: staging folders of transfers interrupted by closing
/// WireFerry, and of failed ones kept longer than `keep`.
pub fn clean_staging(download_dir: &Path, keep: Duration) {
    let Ok(entries) = fs::read_dir(download_dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with(STAGING_PREFIX) {
            continue;
        }
        let staging = if path.extension().is_some_and(|x| x == "json") {
            path.with_extension("")
        } else {
            path.clone()
        };
        if !Partial::read(&staging).is_some_and(|p| p.fresh(keep)) {
            let _ = fs::remove_dir_all(&staging);
            let _ = fs::remove_file(Partial::info_path(&staging));
        }
    }
}

/// Exactly `port` (0: any free one); returns the bound port. Deliberately no
/// fallback to another port: firewalls usually only allow the configured one,
/// so a silent switch would just stop files arriving.
pub fn start(shared: &Arc<Shared>, port: u16) -> io::Result<u16> {
    start_on(shared, Ipv4Addr::UNSPECIFIED.into(), port)
}

/// Tests listen on 127.0.0.1: Windows Firewall doesn't ask about programs
/// that only listen there.
pub fn start_on(shared: &Arc<Shared>, ip: IpAddr, port: u16) -> io::Result<u16> {
    let listener = TcpListener::bind((ip, port))?;
    let port = listener.local_addr()?.port();
    shared.listen_port.store(port, Ordering::Relaxed);

    let sh = shared.clone();
    let registry = Arc::new(Registry::default());
    registry.load(shared);
    let slots = Arc::new(Slots::default());
    thread::Builder::new()
        .name("listen".into())
        .spawn(move || {
            for conn in listener.incoming() {
                // A newer listener replaced this one (see `restart`): close the port.
                if sh.listen_port.load(Ordering::Relaxed) != port {
                    break;
                }
                match conn {
                    Ok(stream) => {
                        let Ok(peer) = stream.peer_addr() else {
                            continue;
                        };
                        // Too many at once: dropped straight away.
                        let Some(slot) = slots.take(peer.ip()) else {
                            continue;
                        };
                        let (sh, reg) = (sh.clone(), registry.clone());
                        let _ = thread::Builder::new().name("recv".into()).spawn(move || {
                            handle(&sh, &reg, stream, peer);
                            drop(slot);
                        });
                    }
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
            }
        })?;
    Ok(port)
}

/// The old port keeps working if the new one can't be bound; running
/// transfers aren't interrupted.
pub fn restart(shared: &Arc<Shared>, port: u16) -> io::Result<u16> {
    restart_on(shared, Ipv4Addr::UNSPECIFIED.into(), port)
}

pub fn restart_on(shared: &Arc<Shared>, ip: IpAddr, port: u16) -> io::Result<u16> {
    let old = shared.listen_port.load(Ordering::Relaxed);
    if old != 0 && old == port {
        return Ok(port);
    }
    let new = start_on(shared, ip, port)?;
    if old != 0 {
        // Wake the old accept loop so it notices it was replaced.
        let _ = TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], old)),
            Duration::from_secs(1),
        );
    }
    Ok(new)
}

/// Connections being handled, so one PC can't tie up every thread.
#[derive(Default)]
struct Slots {
    /// In all, and per address.
    open: Mutex<(usize, HashMap<IpAddr, usize>)>,
}

impl Slots {
    fn take(self: &Arc<Self>, ip: IpAddr) -> Option<Slot> {
        let mut open = lock(&self.open);
        let from_ip = open.1.get(&ip).copied().unwrap_or(0);
        if open.0 >= MAX_CONNECTIONS || from_ip >= MAX_PER_ADDRESS {
            log::warn!("too many connections; one from {ip} was closed");
            return None;
        }
        open.0 += 1;
        open.1.insert(ip, from_ip + 1);
        Some(Slot {
            slots: self.clone(),
            ip,
        })
    }
}

/// Given back when dropped.
struct Slot {
    slots: Arc<Slots>,
    ip: IpAddr,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = lock(&self.slots.open);
        open.0 -= 1;
        if let Some(n) = open.1.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                open.1.remove(&self.ip);
            }
        }
    }
}

/// Transfers by id, so the streams of one find each other, and what failed
/// ones left, for resuming.
#[derive(Default)]
struct Registry {
    map: Mutex<HashMap<String, Entry>>,
    partials: Mutex<HashMap<String, Partial>>,
}

enum Entry {
    /// The first stream is waiting for the user to accept.
    Waiting(Arc<Transfer>),
    Ready(Arc<Incoming>),
    /// Declined, failed to set up or finished; later streams are turned away.
    Failed,
}

/// What a failed transfer received, kept in its staging folder. Described in
/// `<staging>.json`, so it survives a restart.
#[derive(Serialize, Deserialize)]
struct Partial {
    id: String,
    sender: String,
    /// [`proto::manifest_hash`] of its items.
    manifest: String,
    /// The next byte the writer needed.
    at: Resume,
    /// Milliseconds since 1970.
    kept: i64,
    /// Received in place (see `in_place`): the folders it made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folders: Option<in_place::Folders>,
    /// Written when it started, and never replaced if the app ended while
    /// receiving: then the journal says how far it got.
    #[serde(default)]
    running: bool,
    #[serde(skip)]
    journal: in_place::Journal,
    #[serde(skip)]
    staging: PathBuf,
}

impl Partial {
    fn info_path(staging: &Path) -> PathBuf {
        // Transfer ids have no dots, so this only appends ".json".
        staging.with_extension("json")
    }

    /// If both it and `staging` are there.
    fn read(staging: &Path) -> Option<Partial> {
        let bytes = fs::read(Self::info_path(staging)).ok()?;
        let mut partial: Partial = serde_json::from_slice(&bytes).ok()?;
        if !staging.is_dir() {
            return None;
        }
        partial.staging = staging.to_path_buf();
        if partial.folders.is_some() {
            partial.journal = in_place::read_journal(staging);
        }
        Some(partial)
    }

    /// After a start of the app. If it ended while this was being received,
    /// that counts as failed from here on.
    fn recover(&mut self, shared: &Shared) {
        if self.folders.is_none() {
            return;
        }
        if self.running {
            self.at = in_place::recover(&mut self.journal, self.at);
            self.running = false;
            self.save();
        } else {
            in_place::drop_unfinished(&mut self.journal);
        }
        in_place::forget_registered(&self.staging, shared.media_list.get());
    }

    fn save(&self) {
        let saved = serde_json::to_vec(self)
            .map_err(io::Error::from)
            .and_then(|json| fs::write(Self::info_path(&self.staging), json));
        if let Err(e) = saved {
            log::warn!("couldn't keep a failed transfer for resuming: {e}");
        }
    }

    fn fresh(&self, keep: Duration) -> bool {
        let age = now_ms().saturating_sub(self.kept);
        u128::try_from(age).is_ok_and(|age| age < keep.as_millis())
    }

    /// Not the files received in place: those can be seen, so they are the
    /// person's to keep or delete.
    fn delete(&self) {
        let _ = fs::remove_dir_all(&self.staging);
        let _ = fs::remove_file(Self::info_path(&self.staging));
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl Registry {
    fn load(&self, shared: &Shared) {
        let Ok(entries) = fs::read_dir(shared.config().download_dir) else {
            return;
        };
        let mut partials = lock(&self.partials);
        for e in entries.flatten() {
            let path = e.path();
            if e.file_name().to_string_lossy().starts_with(STAGING_PREFIX)
                && path.is_dir()
                && let Some(mut p) = Partial::read(&path)
                && p.fresh(KEEP_PARTIALS)
                // Being received right now: the port was changed meanwhile.
                && !(p.running && shared.is_running(&p.id))
            {
                p.recover(shared);
                partials.insert(p.id.clone(), p);
            }
        }
    }

    fn keep(&self, partial: Partial) {
        partial.save();
        let mut partials = lock(&self.partials);
        partials.insert(partial.id.clone(), partial);
        while partials.len() > MAX_PARTIALS {
            let Some(oldest) = partials
                .iter()
                .min_by_key(|(_, p)| p.kept)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            if let Some(p) = partials.remove(&oldest) {
                p.delete();
            }
        }
    }

    /// If its files are still the same.
    fn resumable(&self, id: &str, sender: &str, manifest: &str) -> Option<Resume> {
        lock(&self.partials)
            .get(id)
            .filter(|p| p.sender == sender && p.manifest == manifest)
            .filter(|p| in_place::intact(&p.journal, p.at))
            .map(|p| p.at)
    }

    /// For the transfer `h` that continues `id`.
    fn take_partial(&self, id: &str, h: &Header) -> Option<Partial> {
        let mut partials = lock(&self.partials);
        let fits = partials.get(id).is_some_and(|p| {
            p.sender == h.sender_uuid
                && p.manifest == proto::manifest_hash(&h.items)
                && Some(p.at) == h.resume
        });
        if !fits {
            return None;
        }
        let partial = partials.remove(id)?;
        // Its folder now belongs to the new transfer, which describes it
        // again if it fails too.
        let _ = fs::remove_file(Partial::info_path(&partial.staging));
        Some(partial)
    }

    fn drop_partial(&self, id: &str) {
        if let Some(p) = lock(&self.partials).remove(id) {
            p.delete();
        }
    }
}

struct Incoming {
    transfer: Arc<Transfer>,
    registry: Arc<Registry>,
    streams: u32,
    items: Vec<Item>,
    /// Inside `staging`.
    paths: Vec<PathBuf>,
    in_place: Option<InPlace>,
    staging: PathBuf,
    dest: PathBuf,
    /// Top-level names, in order.
    tops: Vec<String>,
    overwrite: bool,
    streams_state: Mutex<StreamState>,
    writer: Mutex<WriteState>,
    wake: Condvar,
}

#[derive(Default)]
struct StreamState {
    arrived: u32,
    active: u32,
    finalized: bool,
}

struct WriteState {
    /// `None` once everything is written.
    next: Option<(u32, u64)>,
    pending: BTreeMap<(u32, u64), Vec<u8>>,
    pending_bytes: usize,
    /// Recycled, not to allocate 4 MB per chunk.
    pool: Vec<Vec<u8>>,
    open_streams: u32,
    failed: Option<String>,
    /// The first file that couldn't be saved, of those saved several at a time.
    unsaved: Option<u32>,
    done: bool,
}

fn handle(shared: &Shared, registry: &Arc<Registry>, tcp: TcpStream, peer: SocketAddr) {
    // A hidden PC isn't there for anyone else: not even the handshake, which
    // would say who this is.
    if shared.hidden() && !shared.may_connect_from(peer.ip()) {
        return;
    }
    util::tune_socket(&tcp);
    // A connection that doesn't get to its request quickly is closed.
    let _ = tcp.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let _ = tcp.set_write_timeout(Some(IO_TIMEOUT));
    let me = shared.config().uuid;
    let mut s = match secure::accept(tcp, &shared.identity, &me) {
        Ok(Some(s)) => s,
        // Another protocol; it has been told so.
        Ok(None) => return,
        Err(e) => {
            log::info!("ignored a connection from {peer}: {e}");
            return;
        }
    };
    if shared.hidden() && !shared.may_reach(&s.remote().uuid) {
        return;
    }
    let request = match proto::read_request(&mut s) {
        Ok(r) => r,
        Err(e) => {
            log::info!("ignored a request from {peer}: {e}");
            return;
        }
    };
    s.set_timeouts(Some(IO_TIMEOUT), Some(IO_TIMEOUT));
    // Requests speak for the device the handshake proved.
    let from = request.origin();
    if from.uuid != s.remote().uuid {
        let _ = proto::write_reply(&mut s, Err("invalid request"));
        return;
    }
    // Confirming with a number is how a changed key is accepted, so it skips the key check.
    let asking_trust = matches!(request, Request::Pair(_));
    if !asking_trust && !shared.trust.check(&s.remote().uuid, &s.remote().key) {
        shared.notify();
        let _ = proto::write_reply(&mut s, Err(secure::UNCONFIRMED));
        return;
    }
    // The sender shows up even before its first broadcast.
    if from.port != 0 {
        shared.remember_peer(
            from.uuid,
            from.name,
            from.os,
            SocketAddr::new(peer.ip(), from.port),
        );
        shared.set_peer_version(from.uuid, proto::PROTOCOL, from.version);
    }
    match request {
        Request::Pair(p) => receive_pairing(shared, s, p),
        Request::Contact(c) => receive_contact(shared, &mut s, c),
        Request::Message(m) => receive_message(shared, &mut s, m),
        Request::Cowork(c) => receive_cowork(shared, s, c),
        Request::Change(c) => receive_change(shared, &mut s, c),
        Request::Resume(r) => answer_resume(registry, &mut s, r),
        Request::Transfer(h) => receive_transfer(shared, registry, s, h),
    }
}

fn receive_transfer(
    shared: &Shared,
    registry: &Arc<Registry>,
    mut s: SecureStream,
    header: Header,
) {
    let comps = match proto::validate(&header) {
        Ok(c) => c,
        Err(e) => {
            let _ = proto::write_reply(&mut s, Err(&e));
            return;
        }
    };
    let incoming = match join(shared, registry, &header, comps, s.tcp()) {
        Ok(i) => i,
        Err(e) => {
            let _ = proto::write_reply(&mut s, Err(&e));
            return;
        }
    };
    incoming.transfer.add_socket(s.tcp());
    let received = proto::write_reply(&mut s, Ok(()))
        .map_err(|e| e.to_string())
        .and_then(|()| {
            incoming.transfer.set_status(Status::Running);
            shared.notify();
            receive(&mut s, &incoming)
        });
    // The last stream reports the outcome of the whole transfer.
    let outcome = incoming.stream_finished(shared, received.err());
    if lock(&incoming.streams_state).finalized {
        // Keep only a marker that turns late streams away, not the whole transfer.
        lock(&registry.map).insert(header.transfer_id.clone(), Entry::Failed);
    }
    let _ = proto::write_reply(&mut s, outcome.as_ref().map(|_| ()).map_err(String::as_str));
}

fn answer_resume(registry: &Registry, s: &mut SecureStream, r: ResumeRequest) {
    match registry.resumable(&r.transfer_id, &r.sender_uuid, &r.manifest) {
        Some(at) => {
            if proto::write_reply(s, Ok(())).is_ok() {
                let _ = proto::write_position(s, at);
            }
        }
        None => {
            let _ = proto::write_reply(s, Err("nothing to resume"));
        }
    }
}

const COWORK_UNAVAILABLE: &str = "Working on folders together isn't available";

/// The phone app has no shared folders.
#[cfg(target_os = "android")]
fn receive_cowork(_: &Shared, mut s: SecureStream, _: CoworkRequest) {
    let _ = proto::write_reply(&mut s, Err(COWORK_UNAVAILABLE));
}

/// Contacts only (`Engine::may_connect`): a remembered key is enough for
/// chat, but a shared folder keeps exchanging files for as long as it exists.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn receive_cowork(shared: &Shared, mut s: SecureStream, c: CoworkRequest) {
    let uuid = s.remote().uuid.clone();
    let Some(engine) = shared.cowork.get() else {
        let _ = proto::write_reply(&mut s, Err(COWORK_UNAVAILABLE));
        return;
    };
    if !engine.may_connect(shared, &uuid) {
        log::warn!("refused a shared-folder session from a device that isn't a contact");
        let _ = proto::write_reply(&mut s, Err(crate::cowork::NOT_A_CONTACT));
        return;
    }
    if proto::write_reply(&mut s, Ok(())).is_err() {
        return;
    }
    engine.accept_session(s, &c);
}

/// A request from another PC, or the answer to one sent from here.
fn receive_contact(shared: &Shared, s: &mut SecureStream, r: ContactRequest) {
    let (uuid, key) = (s.remote().uuid.clone(), s.remote().key);
    let name = r.sender_name.clone();
    let mut requests = lock(&shared.contact_requests);
    let asked_them = requests.get(&uuid).is_some_and(|p| !p.incoming);
    match r.op {
        ContactOp::Ask => {
            // Already a contact here, or both asked each other: done.
            let added = shared.trust.is_contact(&uuid) || asked_them;
            if added {
                requests.remove(&uuid);
            } else {
                requests.insert(
                    uuid.clone(),
                    PendingContact {
                        id: uuid::Uuid::new_v4().to_string(),
                        name: name.clone(),
                        incoming: true,
                    },
                );
                log::info!("{name} asks to be a contact");
            }
            drop(requests);
            let answer = if added {
                proto::CONTACT_ADDED
            } else {
                proto::CONTACT_WAITING
            };
            let sent = proto::write_reply(s, Ok(())).and_then(|()| s.write_all(&[answer]));
            if added && sent.is_ok() && shared.trust.add_contact(&uuid, &key) {
                shared.stop_findable();
                if asked_them {
                    shared.toast(format!("{name} is a contact now"));
                }
            }
        }
        ContactOp::Accept if asked_them => {
            requests.remove(&uuid);
            drop(requests);
            if proto::write_reply(s, Ok(())).is_ok() && shared.trust.add_contact(&uuid, &key) {
                shared.stop_findable();
                shared.toast(format!("{name} accepted. {name} is a contact now."));
            }
        }
        ContactOp::Accept => {
            drop(requests);
            let _ = proto::write_reply(s, Err("the request has ended"));
        }
        ContactOp::Decline => {
            if asked_them {
                requests.remove(&uuid);
                drop(requests);
                shared.toast(format!("{name} declined your contact request"));
            } else {
                drop(requests);
            }
            let _ = proto::write_reply(s, Ok(()));
        }
        ContactOp::Withdraw => {
            if requests.get(&uuid).is_some_and(|p| p.incoming) {
                requests.remove(&uuid);
            }
            drop(requests);
            let _ = proto::write_reply(s, Ok(()));
        }
    }
    shared.notify();
}

/// Shows a number until the other PC's person types it.
fn receive_pairing(shared: &Shared, mut s: SecureStream, p: PairRequest) {
    let remote = s.remote().clone();
    if proto::write_reply(&mut s, Ok(())).is_err() {
        return;
    }
    log::info!("{} asks to confirm its key", p.sender_name);
    let check = Arc::new(Pairing::new(&remote.uuid, &p.sender_name, true));
    shared.add_pairing(check.clone());
    let notify = || shared.notify();
    let me = shared.identity.public;
    if pairing::respond(s, &check, &me, pairing::SHOWN_FOR, &notify) {
        shared.trust.confirm(&remote.uuid, &remote.key);
        check.update(PairingState::Confirmed);
    } else {
        check.update(PairingState::Dismissed);
    }
    shared.notify();
}

fn receive_change(shared: &Shared, s: &mut SecureStream, c: ChangeRequest) {
    if let proto::Change::EditMessage { text, .. } = &c.change
        && (text.trim().is_empty() || text.len() > proto::MAX_TEXT)
    {
        let _ = proto::write_reply(s, Err("invalid message"));
        return;
    }
    let result = if shared.apply_change(&c.sender_uuid, &c.change, Direction::Incoming) {
        log::info!("{} changed an earlier item", c.sender_name);
        Ok(())
    } else {
        Err("it could not be changed")
    };
    let _ = proto::write_reply(s, result);
}

fn receive_message(shared: &Shared, s: &mut SecureStream, m: TextMessage) {
    if m.text.trim().is_empty() || m.text.len() > proto::MAX_TEXT || m.id.is_empty() {
        let _ = proto::write_reply(s, Err("invalid message"));
        return;
    }
    // A retry of a message that did arrive (its acknowledgement got lost).
    if !shared.has_message(&m.id) {
        log::info!("message from {} ({} bytes)", m.sender_name, m.text.len());
        shared.add_message(Message::new(
            m.id,
            m.sender_uuid,
            Direction::Incoming,
            m.text,
        ));
    }
    let _ = proto::write_reply(s, Ok(()));
}

/// The first stream creates the transfer, asks the person (if enabled) and
/// prepares the staging folder.
fn join(
    shared: &Shared,
    registry: &Arc<Registry>,
    h: &Header,
    comps: Vec<Vec<String>>,
    tcp: &TcpStream,
) -> Result<Arc<Incoming>, String> {
    let mut map = lock(&registry.map);
    loop {
        match map.get(&h.transfer_id) {
            None => break,
            Some(Entry::Failed) => return Err("declined".into()),
            Some(Entry::Waiting(t)) => {
                // A sibling stream arrived while the user is still deciding.
                let t = t.clone();
                drop(map);
                t.wait_decision(APPROVAL_TIMEOUT);
                thread::sleep(Duration::from_millis(20));
                map = lock(&registry.map);
            }
            Some(Entry::Ready(inc)) => {
                if inc.transfer.peer_uuid != h.sender_uuid
                    || inc.streams != h.streams
                    || inc.items != h.items
                {
                    return Err("stream does not match its transfer".into());
                }
                let mut st = lock(&inc.streams_state);
                if st.finalized || st.arrived >= inc.streams {
                    return Err("transfer already finished".into());
                }
                st.arrived += 1;
                st.active += 1;
                return Ok(inc.clone());
            }
        }
    }
    // History keeps transfers by id: reusing one would replace another transfer.
    if shared.has_transfer(&h.transfer_id) {
        return Err("invalid transfer id".into());
    }
    // A resumed transfer continues where the failed one stopped.
    let resume = match (&h.resume_of, h.resume) {
        (Some(old), Some(at)) => {
            let manifest = proto::manifest_hash(&h.items);
            if registry.resumable(old, &h.sender_uuid, &manifest) != Some(at) {
                return Err("can't resume".into());
            }
            Some((old.clone(), at))
        }
        _ => None,
    };

    let files = h.items.iter().filter(|i| !i.dir).count();
    let tops: Vec<String> = {
        let mut seen = HashSet::new();
        comps
            .iter()
            .map(|c| c[0].clone())
            .filter(|t| seen.insert(t.clone()))
            .collect()
    };
    let title = match tops.as_slice() {
        [one] => one.clone(),
        _ if files == 1 => comps[h.items.iter().position(|i| !i.dir).unwrap()]
            .last()
            .unwrap()
            .clone(),
        _ => format!("{files} files"),
    };
    let transfer = Transfer::new(
        h.transfer_id.clone(),
        h.sender_uuid.clone(),
        Direction::Incoming,
        title.clone(),
        Vec::new(),
    );
    transfer.set_title(title, files);
    transfer.total.store(h.total(), Ordering::Relaxed);
    transfer.set_streams(h.streams);
    let already = resume
        .as_ref()
        .map_or(0, |(_, at)| proto::bytes_before(&h.items, *at));
    transfer.add_done(already);

    // Fails the transfer before any data flows; siblings must not retry the setup.
    let fail = |map: &mut HashMap<String, Entry>, e: String| {
        if let Some((old, _)) = &resume {
            registry.drop_partial(old);
        }
        transfer.set_status(Status::Failed(e.clone()));
        shared.notify();
        map.insert(h.transfer_id.clone(), Entry::Failed);
        Err(e)
    };

    // The sender's retry takes the failed attempt's place here too.
    if let Some((old, _)) = &resume {
        shared.replace_attempt(old);
    }

    let config = shared.config();
    let stranger = config.ask_unverified && !shared.trust.is_contact(&h.sender_uuid);
    if config.ask_before_receiving || stranger {
        transfer.set_status(Status::Pending);
        map.insert(h.transfer_id.clone(), Entry::Waiting(transfer.clone()));
        drop(map);
        shared.add_transfer(transfer.clone());
        let answer = wait_for_answer(&transfer, tcp);
        map = lock(&registry.map);
        if answer != Answer::Accepted {
            if let Some((old, _)) = &resume {
                registry.drop_partial(old);
            }
            map.insert(h.transfer_id.clone(), Entry::Failed);
            let (status, reply) = match answer {
                Answer::Declined => (Status::Declined, "declined"),
                Answer::SenderGone => (
                    Status::Failed("The sender stopped the transfer".into()),
                    "stopped",
                ),
                _ => (Status::Failed("Not accepted in time".into()), "no response"),
            };
            transfer.set_status(status);
            // Wakes sibling streams still waiting for the answer.
            transfer.decide(false);
            shared.notify();
            return Err(reply.into());
        }
    } else {
        shared.add_transfer(transfer.clone());
    }

    // Files from each device go in a folder of their own.
    let dest = shared.chat_folder(&h.sender_name);
    if let Err(e) = fs::create_dir_all(&dest) {
        return fail(&mut map, format!("Couldn't create {}: {e}", dest.display()));
    }
    // Replacing files waits until everything is there, so not in place. A
    // resumed transfer goes on as it began.
    let (staging, in_place, earlier) = match &resume {
        Some((old, at)) => match registry.take_partial(old, h) {
            Some(p) => {
                let earlier = p.folders.map(|folders| (folders, p.journal, *at));
                (p.staging, earlier.is_some(), earlier)
            }
            None => return fail(&mut map, "can't resume".into()),
        },
        None => (
            config
                .download_dir
                .join(format!("{STAGING_PREFIX}{}", h.transfer_id)),
            shared.receive_in_place.load(Ordering::Relaxed) && !config.overwrite,
            None,
        ),
    };
    let needed = h.total() - already;
    if util::free_space(&config.download_dir).is_some_and(|free| free < needed) {
        let _ = fs::remove_dir_all(&staging);
        return fail(
            &mut map,
            format!("Not enough space: {} needed", util::format_bytes(needed)),
        );
    }
    let prepared = if in_place {
        let list = shared.media_list.get().cloned();
        InPlace::start(&staging, &dest, &h.items, &comps, earlier, list).map(|p| {
            // Only for what doesn't arrive in one chunk.
            let paths = (0..h.items.len()).map(|i| staging.join(i.to_string()));
            (paths.collect(), Some(p))
        })
    } else {
        prepare(&staging, &h.items, &comps).map(|paths| (paths, None))
    };
    let (paths, in_place) = match prepared {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            return fail(&mut map, e);
        }
    };

    let inc = Arc::new(Incoming {
        transfer,
        registry: registry.clone(),
        streams: h.streams,
        writer: Mutex::new(WriteState {
            next: match &resume {
                Some((_, at)) if at.offset > 0 => Some((at.item, at.offset)),
                Some((_, at)) => next_position(&h.items, at.item as usize),
                None => next_position(&h.items, 0),
            },
            pending: BTreeMap::new(),
            pending_bytes: 0,
            pool: Vec::new(),
            open_streams: h.streams,
            failed: None,
            unsaved: None,
            done: false,
        }),
        items: h.items.clone(),
        paths,
        in_place,
        staging,
        dest,
        tops,
        overwrite: config.overwrite,
        streams_state: Mutex::new(StreamState {
            arrived: 1,
            active: 1,
            finalized: false,
        }),
        wake: Condvar::new(),
    });
    if inc.in_place.is_some() {
        // In case the app ends before this transfer does.
        let next = lock(&inc.writer).next;
        inc.describe(true, next).save();
    }
    let writer = inc.clone();
    if let Err(e) = thread::Builder::new()
        .name("write".into())
        .spawn(move || writer.write_loop())
    {
        let _ = fs::remove_dir_all(&inc.staging);
        inc.transfer.set_status(Status::Failed(e.to_string()));
        map.insert(h.transfer_id.clone(), Entry::Failed);
        return Err(e.to_string());
    }
    map.insert(h.transfer_id.clone(), Entry::Ready(inc.clone()));
    Ok(inc)
}

#[derive(PartialEq, Eq)]
enum Answer {
    Accepted,
    Declined,
    TimedOut,
    /// The sender closed the connection while the person here was deciding.
    SenderGone,
}

/// While watching that the sender is still there.
fn wait_for_answer(transfer: &Transfer, tcp: &TcpStream) -> Answer {
    let deadline = Instant::now() + APPROVAL_TIMEOUT;
    loop {
        match transfer.wait_decision(Duration::from_millis(500)) {
            Some(true) => return Answer::Accepted,
            Some(false) => return Answer::Declined,
            None if closed(tcp) => return Answer::SenderGone,
            None if Instant::now() >= deadline => return Answer::TimedOut,
            None => {}
        }
    }
}

/// Nothing is read: the sender sends nothing more until it gets the reply.
fn closed(tcp: &TcpStream) -> bool {
    if tcp.set_nonblocking(true).is_err() {
        return false;
    }
    let result = tcp.peek(&mut [0u8; 1]);
    let _ = tcp.set_nonblocking(false);
    match result {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) => e.kind() != io::ErrorKind::WouldBlock,
    }
}

/// The first byte of data at or after item `from`.
fn next_position(items: &[Item], from: usize) -> Option<(u32, u64)> {
    items
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, i)| !i.dir && i.size > 0)
        .map(|(idx, _)| (idx as u32, 0))
}

/// Folders and empty files; files with data are created by the writer at
/// their first chunk. What is already there (a resumed transfer) is kept.
fn prepare(staging: &Path, items: &[Item], comps: &[Vec<String>]) -> Result<Vec<PathBuf>, String> {
    let create_dir = |p: &Path| {
        fs::create_dir_all(p).map_err(|e| format!("Couldn't create {}: {e}", p.display()))
    };
    create_dir(staging)?;
    let mut paths = Vec::with_capacity(items.len());
    let mut made = HashSet::new();
    for (item, c) in items.iter().zip(comps) {
        let mut p = staging.to_path_buf();
        p.extend(c);
        let dir = if item.dir {
            Some(p.as_path())
        } else {
            p.parent()
        };
        if let Some(dir) = dir
            && made.insert(dir.to_path_buf())
        {
            create_dir(dir)?;
        }
        if !item.dir && item.size == 0 {
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(&p)
                .map_err(|e| format!("Couldn't create {}: {e}", p.display()))?;
        }
        paths.push(p);
    }
    Ok(paths)
}

/// Returns where the items ended up (the item itself if there is just one),
/// and everything this transfer put there (what deleting it removes).
fn finalize(inc: &Incoming) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let mut tops = Vec::new();
    let mut placed = Vec::new();
    for top in &inc.tops {
        let src = inc.staging.join(top);
        let dst = if inc.overwrite {
            inc.dest.join(top)
        } else {
            unique_in(&inc.dest, top)
        };
        let moved = if inc.overwrite {
            merge_move(&src, &dst, &mut placed)
        } else {
            fs::rename(&src, &dst).map(|()| {
                placed.push(dst.clone());
                dst
            })
        };
        tops.push(moved.map_err(|e| format!("Couldn't save {top}: {e}"))?);
    }
    let _ = fs::remove_dir_all(&inc.staging);
    let location = if tops.len() == 1 {
        tops.remove(0)
    } else {
        inc.dest.clone()
    };
    Ok((location, placed))
}

/// `name`, or `name (1)`, `name (2)`… whichever doesn't exist in `dir` yet.
fn unique_in(dir: &Path, name: &str) -> PathBuf {
    let mut candidate = dir.join(name);
    let mut n = 1;
    while fs::symlink_metadata(&candidate).is_ok() {
        candidate = dir.join(util::with_suffix(name, n));
        n += 1;
    }
    candidate
}

/// Replaces files and merges into existing folders; a file/folder clash
/// keeps both (the incoming one gets a ` (n)` name). Folders that were
/// already there aren't added to `placed`. Returns where `src` ended up.
fn merge_move(src: &Path, dst: &Path, placed: &mut Vec<PathBuf>) -> io::Result<PathBuf> {
    let Ok(existing) = fs::symlink_metadata(dst) else {
        fs::rename(src, dst)?;
        placed.push(dst.to_path_buf());
        return Ok(dst.to_path_buf());
    };
    let src_is_dir = src.is_dir();
    if src_is_dir && existing.is_dir() {
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            merge_move(&entry.path(), &dst.join(entry.file_name()), placed)?;
        }
        fs::remove_dir(src)?;
        return Ok(dst.to_path_buf());
    }
    if !src_is_dir && existing.is_file() {
        // Replaces the existing file (atomically on the same volume).
        match fs::rename(src, dst) {
            Ok(()) => {
                placed.push(dst.to_path_buf());
                return Ok(dst.to_path_buf());
            }
            // Android protects files the app didn't create: keep both.
            Err(e)
                if cfg!(target_os = "android") && e.kind() == io::ErrorKind::PermissionDenied => {}
            Err(e) => return Err(e),
        }
    }
    let parent = dst.parent().unwrap_or(Path::new("."));
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let target = unique_in(parent, &name);
    fs::rename(src, &target)?;
    placed.push(target.clone());
    Ok(target)
}

fn receive(s: &mut SecureStream, inc: &Incoming) -> Result<(), String> {
    let mut head = [0u8; FRAME_LEN];
    loop {
        s.read_exact(&mut head).map_err(read_error)?;
        let frame = Frame::decode(&head);
        if frame.item == proto::END_ITEM {
            return Ok(());
        }
        let valid = inc.items.get(frame.item as usize).is_some_and(|item| {
            !item.dir
                && frame.len > 0
                && frame.len <= MAX_CHUNK
                && frame
                    .offset
                    .checked_add(frame.len as u64)
                    .is_some_and(|end| end <= item.size)
        });
        if !valid {
            return Err("Protocol error: invalid chunk".into());
        }
        let mut buf = inc.take_buffer(frame.len as usize);
        s.read_exact(&mut buf).map_err(read_error)?;
        inc.push(frame, buf)?;
    }
}

fn read_error(e: io::Error) -> String {
    match e.kind() {
        io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted => "The connection to the sender was lost".into(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
            "The sender stopped responding".into()
        }
        _ => format!("Network error: {e}"),
    }
}

impl Incoming {
    fn take_buffer(&self, len: usize) -> Vec<u8> {
        let mut buf = lock(&self.writer).pool.pop().unwrap_or_default();
        buf.resize(len, 0);
        buf
    }

    /// Blocks while the reorder buffer is full, unless this is the chunk the
    /// writer is waiting for.
    fn push(&self, frame: Frame, data: Vec<u8>) -> Result<(), String> {
        let key = (frame.item, frame.offset);
        let mut w = lock(&self.writer);
        let since = Instant::now();
        loop {
            if let Some(e) = &w.failed {
                return Err(e.clone());
            }
            if self.transfer.is_cancelled() {
                return Err("Cancelled".into());
            }
            match w.next {
                Some(next) if key >= next => {}
                _ => return Err("Protocol error: unexpected chunk".into()),
            }
            if Some(key) == w.next || w.pending_bytes + data.len() <= REORDER_LIMIT {
                break;
            }
            if since.elapsed() > STALL_TIMEOUT {
                return Err("Transfer stalled".into());
            }
            w = self
                .wake
                .wait_timeout(w, TICK)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        if w.pending.contains_key(&key) {
            return Err("Protocol error: duplicate chunk".into());
        }
        w.pending_bytes += data.len();
        w.pending.insert(key, data);
        self.wake.notify_all();
        Ok(())
    }

    fn fail(&self, w: &mut WriteState, message: String) {
        w.failed.get_or_insert(message);
        self.wake.notify_all();
        // Unblock every stream so the sender learns about it right away.
        self.transfer.shutdown_sockets();
    }

    fn write_loop(&self) {
        match &self.in_place {
            Some(p) => self.write_in_place(p),
            None => self.write_chunks(None),
        }
        let mut w = lock(&self.writer);
        if let Some(item) = w.unsaved {
            // Everything before it is there.
            w.next = Some((item, 0));
        }
        w.done = true;
        self.wake.notify_all();
    }

    /// Files that arrive in one chunk are saved by several threads: on
    /// Android most of the time goes into creating them.
    fn write_in_place(&self, p: &InPlace) {
        thread::scope(|scope| {
            let spawn = |name: &str| thread::Builder::new().name(name.into());
            let registering =
                spawn("register").spawn_scoped(scope, || p.register_ahead(&self.items));
            if registering.is_err() {
                p.stop_registering();
            }
            // Short: what waits in it is in memory.
            let (tx, rx) = mpsc::sync_channel(SAVERS);
            let rx = Arc::new(Mutex::new(rx));
            let mut savers = 0;
            for _ in 0..SAVERS {
                let rx = rx.clone();
                let saver = spawn("save").spawn_scoped(scope, move || {
                    loop {
                        let job = lock(&rx).recv();
                        let Ok((item, data)) = job else { return };
                        self.save(p, item, data);
                    }
                });
                savers += usize::from(saver.is_ok());
            }
            // Only the threads keep it, so sending fails should they all end.
            drop(rx);
            self.write_chunks((savers > 0).then_some(&tx));
            drop(tx);
            p.stop_registering();
        });
        p.forget_rest();
    }

    fn save(&self, p: &InPlace, item: u32, data: Vec<u8>) {
        // Nothing of it will stay.
        let result = if self.transfer.is_cancelled() {
            Err("Cancelled".into())
        } else {
            p.save(item, &data)
        };
        let mut w = lock(&self.writer);
        w.pending_bytes -= data.len();
        match result {
            Ok(()) => self.transfer.add_done(data.len() as u64),
            Err(e) => {
                w.unsaved = Some(w.unsaved.map_or(item, |i| i.min(item)));
                self.fail(&mut w, e);
            }
        }
        if w.pool.len() < 8 {
            w.pool.push(data);
        }
        self.wake.notify_all();
    }

    fn write_chunks(&self, savers: Option<&SyncSender<(u32, Vec<u8>)>>) {
        let mut file: Option<(u32, File)> = None;
        let mut w = lock(&self.writer);
        let mut idle = Instant::now();
        loop {
            if w.failed.is_some() {
                break;
            }
            let Some(next) = w.next else { break };
            if let Some(data) = w.pending.remove(&next) {
                let whole = data.len() as u64 == self.items[next.0 as usize].size;
                if let (Some(p), Some(savers), true) = (&self.in_place, savers, whole) {
                    // Counts as pending until it is saved.
                    drop(w);
                    let claimed = p.claim(next.0, data.len() as u64);
                    let result = match claimed {
                        Ok(true) => savers
                            .send((next.0, data))
                            .map_err(|_| "Couldn't write files".to_string()),
                        Ok(false) => {
                            // There already.
                            lock(&self.writer).pending_bytes -= data.len();
                            self.transfer.add_done(data.len() as u64);
                            Ok(())
                        }
                        Err(e) => Err(e),
                    };
                    w = lock(&self.writer);
                    match result {
                        Ok(()) => w.next = next_position(&self.items, next.0 as usize + 1),
                        Err(e) => self.fail(&mut w, e),
                    }
                    self.wake.notify_all();
                    idle = Instant::now();
                    continue;
                }
                w.pending_bytes -= data.len();
                self.wake.notify_all();
                drop(w);
                let result = self.write_chunk(next, &data, &mut file);
                w = lock(&self.writer);
                match result {
                    Ok(()) => {
                        self.transfer.add_done(data.len() as u64);
                        let idx = next.0 as usize;
                        let end = next.1 + data.len() as u64;
                        w.next = if end < self.items[idx].size {
                            Some((next.0, end))
                        } else {
                            next_position(&self.items, idx + 1)
                        };
                        if w.pool.len() < 8 {
                            w.pool.push(data);
                        }
                    }
                    Err(e) => self.fail(&mut w, e),
                }
                idle = Instant::now();
                continue;
            }
            if self.transfer.is_cancelled() {
                self.fail(&mut w, "Cancelled".into());
            } else if w.open_streams == 0 {
                // Every stream has ended but data is missing.
                self.fail(&mut w, "Transfer incomplete".into());
            } else if idle.elapsed() > STALL_TIMEOUT {
                self.fail(&mut w, "Transfer stalled".into());
            } else {
                w = self
                    .wake
                    .wait_timeout(w, TICK)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        }
        if w.failed.is_none() && !w.pending.is_empty() {
            self.fail(&mut w, "Protocol error: overlapping chunks".into());
        }
        // Closed before `write_loop` reports, so a failed transfer can be deleted on Windows.
        drop(w);
        drop(file);
    }

    fn write_chunk(
        &self,
        key: (u32, u64),
        data: &[u8],
        file: &mut Option<(u32, File)>,
    ) -> Result<(), String> {
        let path = &self.paths[key.0 as usize];
        let size = self.items[key.0 as usize].size;
        if let Some(p) = &self.in_place
            && data.len() as u64 == size
        {
            return match p.claim(key.0, size)? {
                true => p.save(key.0, data),
                false => Ok(()),
            };
        }
        let result = (|| {
            if file.as_ref().map(|(i, _)| *i) != Some(key.0) {
                // Chunks arrive in order: a file is created at its first
                // chunk, or continued where a failed transfer stopped.
                let mut f = OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(path)?;
                if key.1 == 0 && size >= PREALLOCATE {
                    // Keeps a big file in one piece on disk.
                    f.set_len(size)?;
                }
                f.seek(SeekFrom::Start(key.1))?;
                *file = Some((key.0, f));
            }
            file.as_mut().unwrap().1.write_all(data)
        })();
        let Some(p) = &self.in_place else {
            return result.map_err(|e| format!("Couldn't write {}: {e}", path.display()));
        };
        result.map_err(|e| p.error(key.0, e))?;
        if key.1 + data.len() as u64 == size {
            // Closed first: Windows doesn't move an open file.
            *file = None;
            p.move_in(key.0, size, path)?;
        }
        Ok(())
    }

    /// For resuming. `next`: the byte the writer needs next.
    fn describe(&self, running: bool, next: Option<(u32, u64)>) -> Partial {
        let (folders, journal) = self.in_place.as_ref().map(InPlace::left).unzip();
        Partial {
            id: self.transfer.id.clone(),
            sender: self.transfer.peer_uuid.clone(),
            manifest: proto::manifest_hash(&self.items),
            at: match next {
                Some((item, offset)) => Resume { item, offset },
                None => Resume {
                    item: self.items.len() as u32,
                    offset: 0,
                },
            },
            kept: now_ms(),
            folders,
            running,
            journal: journal.unwrap_or_default(),
            staging: self.staging.clone(),
        }
    }

    /// Returns the reply for that stream: the last one waits for the writer
    /// and reports the outcome.
    fn stream_finished(&self, shared: &Shared, error: Option<String>) -> Result<(), String> {
        {
            let mut w = lock(&self.writer);
            w.open_streams -= 1;
            if let Some(e) = &error {
                self.fail(&mut w, e.clone());
            }
            self.wake.notify_all();
        }
        let mut st = lock(&self.streams_state);
        st.active -= 1;
        if st.active > 0 || st.finalized {
            return error.map_or(Ok(()), Err);
        }
        st.finalized = true;
        // A sender starts sending only once every stream was accepted, so
        // one that never arrived won't come any more.
        let missing = st.arrived < self.streams;
        drop(st);

        let mut w = lock(&self.writer);
        if missing {
            self.fail(&mut w, "Transfer incomplete".into());
        }
        while !w.done {
            w = self
                .wake
                .wait_timeout(w, TICK)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        let done = self.transfer.done.load(Ordering::Relaxed);
        let total = self.transfer.total.load(Ordering::Relaxed);
        let status = if self.transfer.is_cancelled() {
            Status::Cancelled
        } else if let Some(e) = &w.failed {
            Status::Failed(e.clone())
        } else if done != total || w.next.is_some() {
            Status::Failed("Transfer incomplete".into())
        } else {
            Status::Done
        };
        // What a failed transfer received stays for resuming (not what the
        // person here cancelled).
        let keep = matches!(status, Status::Failed(_)).then(|| self.describe(false, w.next));
        w.pending.clear();
        w.pool.clear();
        drop(w);
        // Everything arrived: move it out of staging into the download folder.
        let status = match status {
            Status::Done if let Some(p) = &self.in_place => {
                let (location, placed) = p.result();
                self.transfer.set_location(location);
                self.transfer.set_placed(placed);
                Status::Done
            }
            Status::Done => match finalize(self) {
                Ok((location, placed)) => {
                    self.transfer.set_location(location);
                    self.transfer.set_placed(placed);
                    Status::Done
                }
                Err(e) => Status::Failed(e),
            },
            other => other,
        };
        let outcome = match &status {
            Status::Done => Ok(()),
            Status::Cancelled => Err("Cancelled by the receiver".to_string()),
            Status::Failed(e) => Err(e.clone()),
            _ => unreachable!(),
        };
        if let Some(partial) = keep {
            if let Some(p) = &self.in_place {
                p.remove_empty_folders();
                // So the chat can delete what did arrive.
                let there = p.result().1.into_iter().filter(|path| path.exists());
                self.transfer.set_placed(there.collect());
            }
            self.registry.keep(partial);
        } else if let Some(p) = &self.in_place {
            if status != Status::Done {
                p.undo();
            }
            self.describe(false, None).delete();
        } else if status != Status::Done {
            let _ = fs::remove_dir_all(&self.staging);
        }
        self.transfer.set_status(status);
        shared.notify();
        outcome
    }
}
