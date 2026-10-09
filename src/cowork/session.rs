//! One encrypted connection between two PCs that share folders, and the
//! link that keeps one alive.
//!
//! A [`Link`] belongs to a device. While the device is online and nothing is
//! connected, its thread connects, trying the known addresses a little apart
//! and keeping the first that answers. A connection started by the other PC
//! arrives through [`run`] as well. When both PCs connect at once, the
//! connection started by the PC with the lower key is kept.
//!
//! Each [`Session`] has its own writer thread, so no thread that reads can be
//! stuck writing (which would let two busy PCs block each other), and a
//! server thread that sends the files the other PC asks for.

use std::io::{self, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use super::wire::{self, In, Msg, Out};
use super::{Engine, FolderJob, NOT_A_CONTACT};
use crate::model::lock;
use crate::proto::{self, CoworkRequest};
use crate::secure::{self, Key, SecureReader, SecureStream, SecureWriter};
use crate::util;

/// A ping goes out this often; a connection silent for [`DEAD_AFTER`] is dropped.
const PING_EVERY: Duration = Duration::from_secs(15);
const DEAD_AFTER: Duration = Duration::from_secs(45);
/// Another address is tried this long after the previous one.
const STAGGER: Duration = Duration::from_millis(300);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// File data waiting to be written, per connection, before the server waits.
const QUEUE_LIMIT: usize = 1 << 20;
/// A connection to a device with nothing shared is closed after this long.
const IDLE_CLOSE: Duration = Duration::from_secs(30);

/// A live connection.
pub struct Session {
    pub id: u64,
    /// The key of the PC that opened the connection.
    initiator: Key,
    out: Sender<Out>,
    queued: AtomicUsize,
    /// Signals that queued data was sent, for [`Session::send_data`].
    room: (Mutex<()>, Condvar),
    closed: AtomicBool,
    tcp: TcpStream,
    born: Instant,
}

impl Session {
    pub fn send(&self, msg: &Msg) -> bool {
        !self.is_closed() && self.out.send(wire::control(msg)).is_ok()
    }

    /// Queue file data. Waits while a lot is already waiting, so a slow
    /// connection slows the file reader down instead of filling memory.
    pub fn send_data(&self, id: u32, offset: u64, bytes: Vec<u8>) -> bool {
        let mut guard = lock(&self.room.0);
        while self.queued.load(Ordering::Relaxed) > QUEUE_LIMIT && !self.is_closed() {
            // Woken when the writer has sent some (or the session closes);
            // the timeout only guards against a missed wake.
            guard = self
                .room
                .1
                .wait_timeout(guard, Duration::from_millis(100))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        drop(guard);
        self.queued.fetch_add(bytes.len(), Ordering::Relaxed);
        !self.is_closed() && self.out.send(Out::Data { id, offset, bytes }).is_ok()
    }

    /// The writer sent `n` bytes of file data.
    fn sent_data(&self, n: usize) {
        self.queued.fetch_sub(n, Ordering::Relaxed);
        let _guard = lock(&self.room.0);
        self.room.1.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// End the connection; its threads stop.
    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::Relaxed) {
            let _ = self.tcp.shutdown(std::net::Shutdown::Both);
            let _guard = lock(&self.room.0);
            self.room.1.notify_all();
        }
    }
}

/// What keeps a connection to one device alive.
pub struct Link {
    pub peer: String,
    current: Mutex<Option<Arc<Session>>>,
    /// Counts connections, so folders notice a new one.
    generation: AtomicU64,
    thread_running: AtomicBool,
    last_addr: Mutex<Option<SocketAddr>>,
    remote_key: Mutex<Option<Key>>,
    wake: (Mutex<bool>, Condvar),
}

impl Link {
    pub fn new(peer: &str) -> Link {
        Link {
            peer: peer.to_string(),
            current: Mutex::new(None),
            generation: AtomicU64::new(0),
            thread_running: AtomicBool::new(false),
            last_addr: Mutex::new(None),
            remote_key: Mutex::new(None),
            wake: (Mutex::new(false), Condvar::new()),
        }
    }

    /// The live connection, if any.
    pub fn session(&self) -> Option<Arc<Session>> {
        lock(&self.current)
            .as_ref()
            .filter(|s| !s.is_closed())
            .cloned()
    }

    pub fn is_connected(&self) -> bool {
        self.session().is_some()
    }

    /// Changes whenever a new connection is installed.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    /// Send to the other PC; `false` when not connected.
    pub fn send(&self, msg: &Msg) -> bool {
        self.session().is_some_and(|s| s.send(msg))
    }

    /// The other PC's key, once it has connected.
    pub fn remote_key(&self) -> Option<Key> {
        *lock(&self.remote_key)
    }

    /// Wake the link thread, e.g. because a folder was just shared.
    pub fn poke(&self) {
        *lock(&self.wake.0) = true;
        self.wake.1.notify_all();
    }

    fn wait(&self, timeout: Duration) {
        let mut flag = lock(&self.wake.0);
        if !*flag {
            flag = self
                .wake
                .1
                .wait_timeout(flag, timeout)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        *flag = false;
    }

    /// Make `new` the connection, unless the existing one wins the tie.
    fn install(&self, new: &Arc<Session>, remote: Key) -> bool {
        let mut current = lock(&self.current);
        if let Some(old) = current.as_ref().filter(|o| !o.is_closed()) {
            // The connection started by the lower key stays; a second one
            // from the same side is a retry and replaces the old one.
            if new.initiator.0 > old.initiator.0 {
                return false;
            }
            old.close();
        }
        *current = Some(new.clone());
        *lock(&self.remote_key) = Some(remote);
        self.generation.fetch_add(1, Ordering::Relaxed);
        true
    }

    fn uninstall(&self, session: &Arc<Session>) {
        let mut current = lock(&self.current);
        if current.as_ref().is_some_and(|s| s.id == session.id) {
            *current = None;
        }
    }
}

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// Run a connection until it ends, on this thread. `by_me`: this PC opened it.
pub fn run(engine: &Arc<Engine>, link: &Arc<Link>, stream: SecureStream, by_me: bool) {
    let remote = stream.remote().clone();
    let Some(shared) = engine.shared() else {
        return;
    };
    let initiator = if by_me {
        shared.identity.public
    } else {
        remote.key
    };
    let tcp = match stream.tcp().try_clone() {
        Ok(t) => t,
        Err(_) => return,
    };
    stream.set_timeouts(Some(DEAD_AFTER), Some(Duration::from_secs(30)));
    let (reader, writer) = stream.split();
    let (out_tx, out_rx) = mpsc::channel();
    let session = Arc::new(Session {
        id: NEXT_SESSION.fetch_add(1, Ordering::Relaxed),
        initiator,
        out: out_tx,
        queued: AtomicUsize::new(0),
        room: (Mutex::new(()), Condvar::new()),
        closed: AtomicBool::new(false),
        tcp,
        born: Instant::now(),
    });
    if !link.install(&session, remote.key) {
        log::info!("co-work: dropped a second connection with {}", link.peer);
        session.close();
        return;
    }
    log::info!(
        "co-work: connected with {} ({})",
        link.peer,
        if by_me {
            "started here"
        } else {
            "started there"
        }
    );

    let writer_thread = {
        let (session, engine, peer) = (session.clone(), engine.clone(), link.peer.clone());
        thread::Builder::new()
            .name("cowork-write".into())
            .spawn(move || write_loop(writer, out_rx, &session, &engine, &peer))
    };
    let (job_tx, job_rx) = mpsc::channel::<FolderJob>();
    let server_thread = {
        let (session, engine, link) = (session.clone(), engine.clone(), link.clone());
        thread::Builder::new()
            .name("cowork-serve".into())
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    if session.is_closed() {
                        break;
                    }
                    engine.serve(&link, &session, job);
                }
            })
    };
    if writer_thread.is_err() || server_thread.is_err() {
        session.close();
        link.uninstall(&session);
        return;
    }

    engine.session_up(link, &session);
    let result = read_loop(reader, engine, link, &session, &job_tx);
    if let Err(e) = result {
        log::info!("co-work: connection with {} ended: {e}", link.peer);
    }
    session.close();
    link.uninstall(&session);
    drop(job_tx);
    engine.session_down(link);
    shared.notify();
    link.poke();
}

fn read_loop(
    mut reader: SecureReader,
    engine: &Arc<Engine>,
    link: &Arc<Link>,
    session: &Arc<Session>,
    jobs: &Sender<FolderJob>,
) -> io::Result<()> {
    loop {
        match wire::read(&mut reader)? {
            In::Control(msg) => engine.on_message(link, session, msg, jobs),
            In::Data { id, offset, bytes } => engine.on_data(link, id, offset, &bytes),
        }
        if session.is_closed() {
            return Ok(());
        }
    }
}

fn write_loop(
    mut writer: SecureWriter,
    rx: Receiver<Out>,
    session: &Arc<Session>,
    engine: &Arc<Engine>,
    peer: &str,
) {
    let ping = wire::control(&Msg::Ping);
    let result: io::Result<()> = (|| {
        loop {
            match rx.recv_timeout(PING_EVERY) {
                Ok(out) => {
                    if let Out::Data { bytes, .. } = &out {
                        session.sent_data(bytes.len());
                    }
                    wire::write(&mut writer, &out)?;
                    // Flush when nothing else is waiting.
                    writer.flush()?;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if session.is_closed() {
                        return Ok(());
                    }
                    if session.born.elapsed() > IDLE_CLOSE && !engine.has_folders_with(peer) {
                        log::info!("co-work: closing the idle connection with {peer}");
                        return Ok(());
                    }
                    let Out::Control(json) = &ping else {
                        unreachable!()
                    };
                    wire::write(&mut writer, &Out::Control(json.clone()))?;
                    writer.flush()?;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    })();
    if let Err(e) = result {
        log::info!("co-work: couldn't write to {peer}: {e}");
    }
    session.close();
}

/// Open a connection to the device of `link`: all its addresses are tried a
/// little apart, the last one that worked first; the first to finish the
/// handshake is used.
pub fn connect(engine: &Arc<Engine>, link: &Arc<Link>) -> Result<SecureStream, String> {
    let shared = engine.shared().ok_or("closing")?;
    let peer = lock(&shared.peers)
        .get(&link.peer)
        .cloned()
        .ok_or("unknown device")?;
    let mut addrs = peer.addrs.clone();
    if let Some(last) = *lock(&link.last_addr)
        && let Some(i) = addrs.iter().position(|a| *a == last)
    {
        let a = addrs.remove(i);
        addrs.insert(0, a);
    }
    if addrs.is_empty() {
        return Err("no address".into());
    }
    if !engine.may_connect(&shared, &link.peer) {
        return Err("device is not a contact".into());
    }

    let me = shared.config().uuid;
    let (tx, rx) = mpsc::channel();
    let claimed = Arc::new(AtomicBool::new(false));
    let count = addrs.len();
    for (i, addr) in addrs.into_iter().enumerate() {
        let (shared, claimed, tx) = (shared.clone(), claimed.clone(), tx.clone());
        let engine = engine.clone();
        let (me, peer_uuid, version) = (me.clone(), link.peer.clone(), crate::VERSION);
        let name = shared.config().name;
        let port = shared.listen_port.load(Ordering::Relaxed);
        let _ = thread::Builder::new()
            .name("cowork-connect".into())
            .spawn(move || {
                let delay = STAGGER * i as u32;
                let start = Instant::now();
                while start.elapsed() < delay {
                    if claimed.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                if claimed.load(Ordering::Relaxed) {
                    return;
                }
                let attempt = (|| -> Result<(SecureStream, SocketAddr), String> {
                    let tcp = util::connect(addr).map_err(|e| e.to_string())?;
                    let _ = tcp.set_read_timeout(Some(Duration::from_secs(15)));
                    let _ = tcp.set_write_timeout(Some(Duration::from_secs(15)));
                    let mut s = match secure::connect(tcp, &shared.identity, &me) {
                        Ok(Ok(s)) => s,
                        Ok(Err(reason)) => return Err(reason),
                        Err(e) => return Err(e.to_string()),
                    };
                    if s.remote().uuid != peer_uuid {
                        return Err("another device answered".into());
                    }
                    if !shared.trust.check(&peer_uuid, &s.remote().key)
                        || !engine.may_connect(&shared, &peer_uuid)
                    {
                        return Err("the device isn't a contact with this key".into());
                    }
                    // The first to get this far is the connection.
                    if claimed.swap(true, Ordering::Relaxed) {
                        return Err("another connection was faster".into());
                    }
                    let request = CoworkRequest {
                        sender_uuid: me.clone(),
                        sender_name: name,
                        sender_os: std::env::consts::OS.into(),
                        sender_port: port,
                        app_version: version.into(),
                    };
                    proto::write_cowork_request(&mut s, &request).map_err(|e| e.to_string())?;
                    match proto::read_reply(&mut s) {
                        Ok(Ok(())) => Ok((s, addr)),
                        Ok(Err(reason)) => Err(reason),
                        Err(e) => Err(e.to_string()),
                    }
                })();
                let _ = tx.send(attempt);
            });
    }
    drop(tx);
    let mut last = "couldn't connect".to_string();
    for _ in 0..count {
        match rx.recv() {
            Ok(Ok((stream, addr))) => {
                *lock(&link.last_addr) = Some(addr);
                return Ok(stream);
            }
            Ok(Err(e)) => last = e,
            Err(_) => break,
        }
    }
    Err(last)
}

/// The thread of a link: connect whenever the device is online and nothing
/// is connected, waiting longer after each failure.
pub fn link_thread(engine: Weak<Engine>, link: Arc<Link>) {
    let mut backoff = Duration::from_secs(1);
    let mut next_try = Instant::now();
    let mut was_online = false;
    loop {
        let Some(engine) = engine.upgrade() else {
            break;
        };
        if engine.is_stopped() || !engine.has_folders_with(&link.peer) {
            break;
        }
        let online = engine.peer_online(&link.peer);
        if online && !was_online {
            // Seen again: try at once.
            next_try = Instant::now();
        }
        was_online = online;
        if link.is_connected() || !online || Instant::now() < next_try {
            drop(engine);
            link.wait(Duration::from_millis(250));
            continue;
        }
        match connect(&engine, &link) {
            Ok(stream) => {
                let started = Instant::now();
                run(&engine, &link, stream, true);
                backoff = if started.elapsed() > Duration::from_secs(10) {
                    Duration::from_secs(1)
                } else {
                    (backoff * 2).min(MAX_BACKOFF)
                };
                next_try = Instant::now() + backoff.min(Duration::from_secs(2));
            }
            Err(e) if e == NOT_A_CONTACT => {
                log::info!("co-work: {} doesn't have this PC as a contact", link.peer);
                engine.refused_by(&link.peer);
                next_try = Instant::now() + backoff;
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
            Err(e) => {
                log::info!("co-work: couldn't connect to {}: {e}", link.peer);
                next_try = Instant::now() + backoff;
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }
    }
    link.thread_running.store(false, Ordering::Relaxed);
}

/// Start the link's thread unless it is running.
pub fn ensure_thread(engine: &Arc<Engine>, link: &Arc<Link>) {
    if link.thread_running.swap(true, Ordering::Relaxed) {
        link.poke();
        return;
    }
    let (weak, link) = (Arc::downgrade(engine), link.clone());
    if thread::Builder::new()
        .name("cowork-link".into())
        .spawn({
            let link = link.clone();
            move || link_thread(weak, link)
        })
        .is_err()
    {
        link.thread_running.store(false, Ordering::Relaxed);
    }
}
