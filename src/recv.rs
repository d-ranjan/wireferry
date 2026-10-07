//! Receiving side of the transfer engine.
//!
//! Each TCP stream only reads chunks off its socket. One writer thread per
//! transfer puts the chunks back in order and writes every file strictly
//! sequentially: disk writes overlap network reads, and the filesystem never
//! sees out-of-order writes (which NTFS answers by zero-filling the gap).
//!
//! Files are received into a hidden staging folder inside the download folder
//! and only moved into place once everything arrived, so a failed transfer
//! never leaves half-written files behind or touches existing ones.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::model::{Direction, Message, Shared, Status, Transfer, lock};
use crate::proto::{
    self, ChangeRequest, CoworkRequest, FRAME_LEN, Frame, Header, Item, MAX_CHUNK, PairRequest,
    Request, TextMessage,
};
use crate::secure::{self, DeviceTrust, Pairing, SecureStream, pairing};
use crate::util;

/// Chunks buffered while waiting for an earlier chunk from a slower stream.
const REORDER_LIMIT: usize = 96 << 20;
/// Give up when no data arrives for this long.
const STALL_TIMEOUT: Duration = Duration::from_secs(120);
const TICK: Duration = Duration::from_millis(200);
/// How long an incoming request waits for the user (the sender gives up at 120 s).
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(110);
/// Prefix of per-transfer staging folders in the download folder.
const STAGING_PREFIX: &str = ".lanshare-incoming-";

/// Remove staging folders left behind by a crash (call before receiving).
pub fn clean_staging(download_dir: &Path) {
    let Ok(entries) = fs::read_dir(download_dir) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with(STAGING_PREFIX) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// Bind the transfer listener to exactly `port` (0 = any free port) and accept
/// connections in the background. Returns the bound port.
///
/// There is deliberately no fallback to another port: firewalls usually only
/// allow the configured one, so a silent switch would just stop files arriving.
pub fn start(shared: &Arc<Shared>, port: u16) -> io::Result<u16> {
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    let port = listener.local_addr()?.port();
    shared.listen_port.store(port, Ordering::Relaxed);

    let sh = shared.clone();
    let registry = Arc::new(Registry::default());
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
                        let (sh, reg) = (sh.clone(), registry.clone());
                        let _ = thread::Builder::new()
                            .name("recv".into())
                            .spawn(move || handle(&sh, &reg, stream));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
            }
        })?;
    Ok(port)
}

/// Move the listener to `port`. The old port keeps working if the new one
/// can't be bound; transfers already in progress are not interrupted.
pub fn restart(shared: &Arc<Shared>, port: u16) -> io::Result<u16> {
    let old = shared.listen_port.load(Ordering::Relaxed);
    if old != 0 && old == port {
        return Ok(port);
    }
    let new = start(shared, port)?;
    if old != 0 {
        // Wake the old accept loop so it notices it was replaced.
        let _ = TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], old)),
            Duration::from_secs(1),
        );
    }
    Ok(new)
}

/// Transfers by id, so the parallel streams of one transfer find each other.
#[derive(Default)]
struct Registry {
    map: Mutex<HashMap<String, Entry>>,
}

enum Entry {
    /// The first stream is waiting for the user to accept.
    Waiting(Arc<Transfer>),
    Ready(Arc<Incoming>),
    /// Declined or failed to set up; later streams are turned away.
    Failed,
}

struct Incoming {
    transfer: Arc<Transfer>,
    streams: u32,
    items: Vec<Item>,
    /// Where every item is written while receiving (inside `staging`).
    paths: Vec<PathBuf>,
    staging: PathBuf,
    /// The download folder the finished items are moved into.
    dest: PathBuf,
    /// Top-level names, in order.
    tops: Vec<String>,
    overwrite: bool,
    streams_state: Mutex<StreamState>,
    writer: Mutex<WriteState>,
    /// Signals changes to `writer`.
    wake: Condvar,
}

#[derive(Default)]
struct StreamState {
    arrived: u32,
    active: u32,
    finalized: bool,
}

struct WriteState {
    /// Position of the next byte to write; `None` once everything is written.
    next: Option<(u32, u64)>,
    pending: BTreeMap<(u32, u64), Vec<u8>>,
    pending_bytes: usize,
    /// Spare buffers, recycled to avoid reallocating 4 MB per chunk.
    pool: Vec<Vec<u8>>,
    /// Streams that may still deliver data.
    open_streams: u32,
    failed: Option<String>,
    /// The writer thread has exited.
    done: bool,
}

fn handle(shared: &Shared, registry: &Registry, tcp: TcpStream) {
    util::tune_socket(&tcp);
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(60)));
    let Ok(peer) = tcp.peer_addr() else { return };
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
    let request = match proto::read_request(&mut s) {
        Ok(r) => r,
        Err(e) => {
            log::info!("ignored a request from {peer}: {e}");
            return;
        }
    };
    // Requests speak for the device the handshake proved.
    let sender = match &request {
        Request::Transfer(h) => &h.sender_uuid,
        Request::Message(m) => &m.sender_uuid,
        Request::Pair(p) => &p.sender_uuid,
        Request::Cowork(c) => &c.sender_uuid,
        Request::Change(c) => &c.sender_uuid,
    };
    if *sender != s.remote().uuid {
        let _ = proto::write_reply(&mut s, Err("invalid request"));
        return;
    }
    let header = match request {
        // Checking the code is how a changed key is accepted, so it skips the key check.
        Request::Pair(p) => return receive_pairing(shared, &mut s, peer, p),
        _ if !shared.trust.check(&s.remote().uuid, &s.remote().key) => {
            shared.notify();
            let _ = proto::write_reply(&mut s, Err(secure::UNCONFIRMED));
            return;
        }
        Request::Message(m) => return receive_message(shared, &mut s, peer, m),
        Request::Cowork(c) => return receive_cowork(shared, s, peer, c),
        Request::Change(c) => return receive_change(shared, &mut s, peer, c),
        Request::Transfer(h) => h,
    };
    let comps = match proto::validate(&header) {
        Ok(c) => c,
        Err(e) => {
            let _ = proto::write_reply(&mut s, Err(&e));
            return;
        }
    };
    // Make sure the sender shows up as a contact even before its first broadcast.
    if header.sender_port != 0 {
        shared.remember_peer(
            &header.sender_uuid,
            &header.sender_name,
            &header.sender_os,
            SocketAddr::new(peer.ip(), header.sender_port),
        );
        shared.set_peer_version(&header.sender_uuid, proto::PROTOCOL, &header.app_version);
    }

    let incoming = match join(shared, registry, &header, comps) {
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
    let _ = proto::write_reply(&mut s, outcome.as_ref().map(|_| ()).map_err(String::as_str));
}

/// A shared-folder session. Only a device whose code was checked may open one:
/// remembering its key on first contact is enough for chat, but a shared
/// folder keeps exchanging files for as long as it exists.
fn receive_cowork(shared: &Shared, mut s: SecureStream, peer: SocketAddr, c: CoworkRequest) {
    let uuid = s.remote().uuid.clone();
    let Some(engine) = shared.cowork.get() else {
        let _ = proto::write_reply(&mut s, Err("Working on folders together isn't available"));
        return;
    };
    if shared.trust.state(&uuid) != DeviceTrust::Verified {
        log::warn!("refused a shared-folder session from an unverified device");
        let _ = proto::write_reply(&mut s, Err("This PC isn't verified. Check the code first."));
        return;
    }
    if c.sender_port != 0 {
        shared.remember_peer(
            &c.sender_uuid,
            &c.sender_name,
            &c.sender_os,
            SocketAddr::new(peer.ip(), c.sender_port),
        );
        shared.set_peer_version(&c.sender_uuid, proto::PROTOCOL, &c.app_version);
    }
    if proto::write_reply(&mut s, Ok(())).is_err() {
        return;
    }
    engine.accept_session(s, &c);
}

/// Answer a request to check the pairing code. The code shows up once both
/// random values are exchanged; the person here then compares it.
fn receive_pairing(shared: &Shared, s: &mut SecureStream, peer: SocketAddr, p: PairRequest) {
    let remote = s.remote().clone();
    if p.sender_port != 0 {
        shared.remember_peer(
            &p.sender_uuid,
            &p.sender_name,
            &p.sender_os,
            SocketAddr::new(peer.ip(), p.sender_port),
        );
        shared.set_peer_version(&p.sender_uuid, proto::PROTOCOL, &p.app_version);
    }
    let mine = pairing::nonce();
    match pairing::responder_exchange(s, &mine, &p.commitment) {
        Ok(Ok(theirs)) => {
            let check = Pairing::new(&remote.uuid, &p.sender_name, true);
            check.show_code(
                remote.key,
                pairing::code(&remote.key, &shared.identity.public, &theirs, &mine),
            );
            log::info!("{} wants to check the code", p.sender_name);
            shared.add_pairing(Arc::new(check));
        }
        Ok(Err(e)) => log::warn!("code check from {}: {e}", p.sender_name),
        Err(e) => log::info!("code check from {} stopped: {e}", p.sender_name),
    }
}

/// The other side edited or deleted something it sent.
fn receive_change(shared: &Shared, s: &mut SecureStream, peer: SocketAddr, c: ChangeRequest) {
    if let proto::Change::EditMessage { text, .. } = &c.change
        && (text.trim().is_empty() || text.len() > proto::MAX_TEXT)
    {
        let _ = proto::write_reply(s, Err("invalid message"));
        return;
    }
    if c.sender_port != 0 {
        shared.remember_peer(
            &c.sender_uuid,
            &c.sender_name,
            &c.sender_os,
            SocketAddr::new(peer.ip(), c.sender_port),
        );
        shared.set_peer_version(&c.sender_uuid, proto::PROTOCOL, &c.app_version);
    }
    let result = if shared.apply_change(&c.sender_uuid, &c.change, Direction::Incoming) {
        log::info!("{} changed an earlier item", c.sender_name);
        Ok(())
    } else {
        Err("it could not be changed")
    };
    let _ = proto::write_reply(s, result);
}

/// Store an incoming text message and acknowledge it.
fn receive_message(shared: &Shared, s: &mut SecureStream, peer: SocketAddr, m: TextMessage) {
    if m.text.trim().is_empty() || m.text.len() > proto::MAX_TEXT || m.id.is_empty() {
        let _ = proto::write_reply(s, Err("invalid message"));
        return;
    }
    if m.sender_port != 0 {
        shared.remember_peer(
            &m.sender_uuid,
            &m.sender_name,
            &m.sender_os,
            SocketAddr::new(peer.ip(), m.sender_port),
        );
        shared.set_peer_version(&m.sender_uuid, proto::PROTOCOL, &m.app_version);
    }
    // A retry of a message that did arrive (its acknowledgement got lost).
    let duplicate = lock(&shared.messages).iter().any(|x| x.id == m.id);
    if !duplicate {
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

/// Attach this stream to its transfer. The first stream creates the transfer,
/// asks the user (if enabled) and creates the files.
fn join(
    shared: &Shared,
    registry: &Registry,
    h: &Header,
    comps: Vec<Vec<String>>,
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

    let config = shared.config();
    let unverified = config.ask_unverified
        && shared.trust.state(&h.sender_uuid) != crate::secure::DeviceTrust::Verified;
    if config.ask_before_receiving || unverified {
        transfer.set_status(Status::Pending);
        map.insert(h.transfer_id.clone(), Entry::Waiting(transfer.clone()));
        drop(map);
        shared.add_transfer(transfer.clone());
        let answer = transfer.wait_decision(APPROVAL_TIMEOUT);
        map = lock(&registry.map);
        if answer != Some(true) {
            map.insert(h.transfer_id.clone(), Entry::Failed);
            transfer.set_status(match answer {
                Some(_) => Status::Declined,
                None => Status::Failed("Not accepted in time".into()),
            });
            shared.notify();
            return Err(if answer.is_some() {
                "declined"
            } else {
                "no response"
            }
            .into());
        }
    } else {
        shared.add_transfer(transfer.clone());
    }

    // Files from each device go in a folder of their own.
    let dest = shared.chat_folder(&h.sender_name);
    if let Err(e) = fs::create_dir_all(&dest) {
        let e = format!("Couldn't create {}: {e}", dest.display());
        transfer.set_status(Status::Failed(e.clone()));
        shared.notify();
        map.insert(h.transfer_id.clone(), Entry::Failed);
        return Err(e);
    }
    let staging = config
        .download_dir
        .join(format!("{STAGING_PREFIX}{}", h.transfer_id));
    let paths = match prepare(&staging, &h.items, &comps) {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            transfer.set_status(Status::Failed(e.clone()));
            shared.notify();
            // Sibling streams of this transfer must not retry the setup.
            map.insert(h.transfer_id.clone(), Entry::Failed);
            return Err(e);
        }
    };

    let inc = Arc::new(Incoming {
        transfer,
        streams: h.streams,
        writer: Mutex::new(WriteState {
            next: next_position(&h.items, 0),
            pending: BTreeMap::new(),
            pending_bytes: 0,
            pool: Vec::new(),
            open_streams: h.streams,
            failed: None,
            done: false,
        }),
        items: h.items.clone(),
        paths,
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

/// The first byte of data at or after item `from`.
fn next_position(items: &[Item], from: usize) -> Option<(u32, u64)> {
    items
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, i)| !i.dir && i.size > 0)
        .map(|(idx, _)| (idx as u32, 0))
}

/// Create every directory and (preallocated) file inside the staging folder.
fn prepare(staging: &Path, items: &[Item], comps: &[Vec<String>]) -> Result<Vec<PathBuf>, String> {
    fs::create_dir_all(staging)
        .map_err(|e| format!("Couldn't create {}: {e}", staging.display()))?;
    let mut paths = Vec::with_capacity(items.len());
    for (item, c) in items.iter().zip(comps) {
        let mut p = staging.to_path_buf();
        p.extend(c);
        if item.dir {
            fs::create_dir_all(&p).map_err(|e| format!("Couldn't create {}: {e}", p.display()))?;
        } else {
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Couldn't create {}: {e}", parent.display()))?;
            }
            let f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&p)
                .map_err(|e| format!("Couldn't create {}: {e}", p.display()))?;
            // Reserves the space up front: fails fast when the disk is full
            // and keeps the file contiguous.
            f.set_len(item.size)
                .map_err(|e| format!("Not enough space for {}: {e}", p.display()))?;
        }
        paths.push(p);
    }
    Ok(paths)
}

/// Move the received top-level items from staging into the download folder.
/// Returns where they ended up (the item itself if there is just one).
fn finalize(inc: &Incoming) -> Result<PathBuf, String> {
    let mut placed = Vec::new();
    for top in &inc.tops {
        let src = inc.staging.join(top);
        let dst = if inc.overwrite {
            inc.dest.join(top)
        } else {
            unique_in(&inc.dest, top)
        };
        let moved = if inc.overwrite {
            merge_move(&src, &dst)
        } else {
            fs::rename(&src, &dst)
        };
        moved.map_err(|e| format!("Couldn't save {top}: {e}"))?;
        placed.push(dst);
    }
    let _ = fs::remove_dir_all(&inc.staging);
    Ok(if placed.len() == 1 {
        placed.remove(0)
    } else {
        inc.dest.clone()
    })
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

/// Move `src` to `dst`, replacing files and merging into existing folders.
/// A file/folder clash keeps both (the incoming one gets a ` (n)` name).
fn merge_move(src: &Path, dst: &Path) -> io::Result<()> {
    let Ok(existing) = fs::symlink_metadata(dst) else {
        return fs::rename(src, dst);
    };
    let src_is_dir = src.is_dir();
    if src_is_dir && existing.is_dir() {
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            merge_move(&entry.path(), &dst.join(entry.file_name()))?;
        }
        fs::remove_dir(src)
    } else if !src_is_dir && existing.is_file() {
        // Replaces the existing file (atomically on the same volume).
        fs::rename(src, dst)
    } else {
        let parent = dst.parent().unwrap_or(Path::new("."));
        let name = dst
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        fs::rename(src, unique_in(parent, &name))
    }
}

/// Read frames until the end marker and hand them to the writer.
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
        | io::ErrorKind::ConnectionAborted => "The sender stopped the transfer".into(),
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

    /// Queue a chunk for the writer. Blocks while the reorder buffer is full,
    /// unless this is the chunk the writer is waiting for.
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

    /// Writer thread: write chunks strictly in order.
    fn write_loop(&self) {
        let mut file: Option<(u32, File)> = None;
        let mut w = lock(&self.writer);
        let mut idle = Instant::now();
        loop {
            if w.failed.is_some() {
                break;
            }
            let Some(next) = w.next else { break };
            if let Some(data) = w.pending.remove(&next) {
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
        // Close the file before reporting, so a failed transfer can be deleted on Windows.
        drop(file);
        w.done = true;
        self.wake.notify_all();
    }

    fn write_chunk(
        &self,
        key: (u32, u64),
        data: &[u8],
        file: &mut Option<(u32, File)>,
    ) -> Result<(), String> {
        let path = &self.paths[key.0 as usize];
        let result = (|| {
            if file.as_ref().map(|(i, _)| *i) != Some(key.0) {
                // Chunks arrive in order, so a file is always opened at offset 0.
                *file = Some((key.0, OpenOptions::new().write(true).open(path)?));
            }
            file.as_mut().unwrap().1.write_all(data)
        })();
        result.map_err(|e| format!("Couldn't write {}: {e}", path.display()))
    }

    /// Called when a stream stops reading. Returns the reply for that stream:
    /// the last stream waits for the writer and reports the final outcome.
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
        let failed = lock(&self.writer).failed.is_some();
        if st.active > 0 || st.finalized || !(st.arrived == self.streams || failed) {
            return error.map_or(Ok(()), Err);
        }
        st.finalized = true;
        drop(st);

        let mut w = lock(&self.writer);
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
        w.pending.clear();
        w.pool.clear();
        drop(w);
        // Everything arrived: move it out of staging into the download folder.
        let status = match status {
            Status::Done => match finalize(self) {
                Ok(location) => {
                    self.transfer.set_location(location);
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
        if status != Status::Done {
            let _ = fs::remove_dir_all(&self.staging);
        }
        self.transfer.set_status(status);
        shared.notify();
        outcome
    }
}
