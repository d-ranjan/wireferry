use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use walkdir::WalkDir;

use crate::model::{Delivery, Direction, Message, PendingContact, Shared, Status, Transfer, lock};
use crate::picked::{self, PickedFiles, PickedItem};
use crate::proto::{
    self, CHUNK, ChunkCursor, ContactOp, ContactRequest, FRAME_LEN, Frame, Header, Item,
    PairRequest, TextMessage,
};
use crate::secure::pairing::{self, Ending};
use crate::secure::{self, Key, Pairing, PairingState, SecureStream};
use crate::util;

#[derive(Clone, Debug)]
pub struct Target {
    pub uuid: String,
    pub name: String,
    /// Best first; the first that connects is used.
    pub addrs: Vec<SocketAddr>,
}

/// In the background. The returned message is already in `shared`.
pub fn send_text(shared: &Arc<Shared>, target: Target, text: String) -> Arc<Message> {
    let message = Message::new(
        uuid::Uuid::new_v4().to_string(),
        target.uuid.clone(),
        Direction::Outgoing,
        text,
    );
    shared.add_message(message.clone());
    deliver(shared, message.clone(), target);
    message
}

/// The id stays the same, so the receiver ignores a copy it already has.
pub fn deliver(shared: &Arc<Shared>, message: Arc<Message>, target: Target) {
    message.set_delivery(Delivery::Sending);
    shared.notify();
    let sh = shared.clone();
    let m = message.clone();
    let spawned = thread::Builder::new()
        .name("message".into())
        .spawn(move || {
            let config = sh.config();
            let request = TextMessage {
                id: m.id.clone(),
                sender_uuid: config.uuid,
                sender_name: config.name,
                sender_os: std::env::consts::OS.into(),
                sender_port: sh.listen_port.load(Ordering::Relaxed),
                text: m.text(),
                app_version: crate::VERSION.into(),
            };
            let result = open(&sh, &target, &target.addrs, true).and_then(|(mut s, _)| {
                proto::write_message(&mut s, &request).map_err(|e| net_error(e, &target))?;
                match proto::read_reply(&mut s) {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(msg)) => Err(refused(&target, &msg)),
                    Err(e) => Err(net_error(e, &target)),
                }
            });
            m.set_delivery(match result {
                Ok(()) => Delivery::Delivered,
                Err(e) => Delivery::Failed(e),
            });
            sh.notify();
        });
    if spawned.is_err() {
        message.set_delivery(Delivery::Failed("Couldn't start sending".into()));
    }
}

/// Edit or delete something sent earlier, there and then here. Nothing is
/// kept to deliver later: a failure is reported and nothing changes.
pub fn change(shared: &Arc<Shared>, target: Target, change: proto::Change) {
    let sh = shared.clone();
    let spawned = thread::Builder::new().name("change".into()).spawn(move || {
        let config = sh.config();
        let request = proto::ChangeRequest {
            sender_uuid: config.uuid,
            sender_name: config.name,
            sender_os: std::env::consts::OS.into(),
            sender_port: sh.listen_port.load(Ordering::Relaxed),
            app_version: crate::VERSION.into(),
            change: change.clone(),
        };
        let result = open(&sh, &target, &target.addrs, true).and_then(|(mut s, _)| {
            proto::write_change(&mut s, &request).map_err(|e| net_error(e, &target))?;
            match proto::read_reply(&mut s) {
                Ok(Ok(())) => Ok(()),
                Ok(Err(msg)) => Err(refused(&target, &msg)),
                Err(e) => Err(net_error(e, &target)),
            }
        });
        match result {
            Ok(()) => {
                sh.apply_change(&target.uuid, &change, Direction::Outgoing);
            }
            Err(e) => sh.toast(e),
        }
    });
    if spawned.is_err() {
        shared.toast("Couldn't start the change");
    }
}

/// In the background. The returned transfer is already in `shared`.
pub fn send(shared: &Arc<Shared>, target: Target, paths: Vec<PathBuf>) -> Arc<Transfer> {
    start(shared, target, paths, None)
}

/// As a new transfer. When the other PC still has what arrived of `earlier`,
/// only the rest is sent.
pub fn retry(shared: &Arc<Shared>, target: Target, earlier: &Transfer) -> Arc<Transfer> {
    let again = start(
        shared,
        target,
        earlier.sources.clone(),
        Some(earlier.id.clone()),
    );
    // The new attempt takes the failed one's place in the chat.
    shared.replace_attempt(&earlier.id);
    again
}

fn start(
    shared: &Arc<Shared>,
    target: Target,
    paths: Vec<PathBuf>,
    resume_of: Option<String>,
) -> Arc<Transfer> {
    let title = match paths.as_slice() {
        // Its name is asked for in the background: that can take a moment.
        [one] if picked::uri(one).is_some() => "1 item".into(),
        [one] => display_name(one),
        many => format!("{} items", many.len()),
    };
    let transfer = Transfer::new(
        uuid::Uuid::new_v4().to_string(),
        target.uuid.clone(),
        Direction::Outgoing,
        title,
        paths,
    );
    shared.add_transfer(transfer.clone());

    let (sh, t) = (shared.clone(), transfer.clone());
    let spawned = thread::Builder::new().name("send".into()).spawn(move || {
        let result = run(&sh, &t, &target, resume_of.as_deref());
        t.set_status(if t.is_cancelled() {
            Status::Cancelled
        } else {
            match result {
                Ok(()) => Status::Done,
                Err(e) => Status::Failed(e),
            }
        });
        sh.notify();
    });
    if let Err(e) = spawned {
        transfer.set_status(Status::Failed(format!("Couldn't start: {e}")));
    }
    transfer
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Where a file's data comes from.
enum Source {
    Path(PathBuf),
    Picked {
        files: Arc<dyn PickedFiles>,
        uri: String,
        /// The item's, for error texts.
        path: String,
    },
}

impl Source {
    fn open(&self) -> io::Result<File> {
        match self {
            Source::Path(path) => File::open(path),
            Source::Picked { files, uri, .. } => files.open(uri),
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Path(path) => path.display().fmt(f),
            Source::Picked { path, .. } => f.write_str(path),
        }
    }
}

/// Android takes back what it let the app read, or the files are gone.
const PICK_AGAIN: &str = "These files can't be read any more. Choose them again.";

/// The receiver's answer when it no longer has what a resumed transfer needs.
const CANT_RESUME: &str = "can't resume";

fn run(
    shared: &Shared,
    t: &Transfer,
    target: &Target,
    resume_of: Option<&str>,
) -> Result<(), String> {
    let (items, sources) = scan(shared, t)?;
    let total: u64 = items.iter().filter(|i| !i.dir).map(|i| i.size).sum();
    let files = items.iter().filter(|i| !i.dir).count();
    let title = match t.sources.as_slice() {
        [_] => items[0].path.clone(),
        _ if files == 1 => {
            let file = items.iter().find(|i| !i.dir).unwrap();
            file.path.rsplit('/').next().unwrap().to_string()
        }
        _ => format!("{files} files"),
    };
    t.set_title(title, files);
    t.total.store(total, Ordering::Relaxed);
    t.set_status(Status::Connecting);
    shared.notify();

    let resume = resume_of.and_then(|old| {
        let at = ask_resume(shared, target, old, &items)?;
        log::info!(
            "resuming a transfer to {}: {} of {total} bytes are there",
            target.name,
            proto::bytes_before(&items, at)
        );
        Some((old, at))
    });
    match transfer(shared, t, target, items.clone(), &sources, resume) {
        // The other PC no longer has it (it may have closed meanwhile): start over.
        Err(e) if resume.is_some() && e == CANT_RESUME && !t.is_cancelled() => {
            t.done.store(0, Ordering::Relaxed);
            transfer(shared, t, target, items, &sources, None)
        }
        other => other,
    }
}

/// `None` when it can't continue (or doesn't know resuming).
fn ask_resume(
    shared: &Shared,
    target: &Target,
    old: &str,
    items: &[Item],
) -> Option<proto::Resume> {
    let config = shared.config();
    let request = proto::ResumeRequest {
        sender_uuid: config.uuid,
        sender_name: config.name,
        sender_os: std::env::consts::OS.into(),
        sender_port: shared.listen_port.load(Ordering::Relaxed),
        app_version: crate::VERSION.into(),
        transfer_id: old.to_string(),
        manifest: proto::manifest_hash(items),
    };
    let (mut s, _) = open(shared, target, &target.addrs, true).ok()?;
    proto::write_resume_request(&mut s, &request).ok()?;
    // An older WireFerry closes the connection instead of answering.
    proto::read_reply(&mut s).ok()?.ok()?;
    let at = proto::read_position(&mut s).ok()?;
    // Only a position inside the files (or at their very end) makes sense.
    let inside = items
        .get(at.item as usize)
        .is_some_and(|i| !i.dir && at.offset < i.size);
    let end = at.item as usize == items.len() && at.offset == 0;
    (inside || end).then_some(at)
}

fn transfer(
    shared: &Shared,
    t: &Transfer,
    target: &Target,
    items: Vec<Item>,
    sources: &[Option<Source>],
    resume: Option<(&str, proto::Resume)>,
) -> Result<(), String> {
    let start = resume.map_or(proto::Resume { item: 0, offset: 0 }, |(_, at)| at);
    let already = proto::bytes_before(&items, start);
    t.add_done(already);
    let total = t.total.load(Ordering::Relaxed);

    let config = shared.config();
    let streams = proto::stream_count(total - already, config.streams);
    t.set_streams(streams);
    let mut header = Header {
        transfer_id: t.id.clone(),
        sender_uuid: config.uuid,
        sender_name: config.name,
        sender_os: std::env::consts::OS.into(),
        sender_port: shared.listen_port.load(Ordering::Relaxed),
        stream: 0,
        streams,
        items,
        app_version: crate::VERSION.into(),
        resume_of: resume.map(|(old, _)| old.to_string()),
        resume: resume.map(|(_, at)| at),
    };

    // Open every stream and get it accepted before any data flows, so the
    // receiver knows all streams exist before the first one can finish.
    let mut conns = Vec::with_capacity(streams as usize);
    // The first stream finds an address that works; the others reuse it.
    let mut addr: Option<SocketAddr> = None;
    for i in 0..streams {
        if t.is_cancelled() {
            return Err("Cancelled".into());
        }
        header.stream = i;
        let (mut s, a) = match addr {
            Some(a) => open(shared, target, &[a], true)?,
            None => open(shared, target, &target.addrs, true)?,
        };
        addr = Some(a);
        t.add_socket(s.tcp());
        // Both directions: the person may take a while to accept.
        s.set_timeouts(
            Some(Duration::from_secs(120)),
            Some(Duration::from_secs(60)),
        );
        proto::write_header(&mut s, &header).map_err(|e| net_error(e, target))?;
        conns.push(s);
    }
    for s in &mut conns {
        match proto::read_reply(s) {
            Ok(Ok(())) => {}
            Ok(Err(msg)) => {
                return Err(match msg.as_str() {
                    CANT_RESUME => CANT_RESUME.to_string(),
                    "declined" => format!("{} declined", target.name),
                    "no response" => format!("{} didn't respond", target.name),
                    _ if msg == secure::UNCONFIRMED => refused(target, &msg),
                    _ => format!("{} refused the transfer: {msg}", target.name),
                });
            }
            Err(e) => return Err(net_error(e, target)),
        }
    }
    t.set_status(Status::Running);
    shared.notify();

    // One thread reads the files sequentially (disk friendly) while the
    // streams only push bytes to the network.
    let (tx, rx) = mpsc::sync_channel::<Chunk>(streams as usize * 2);
    let (pool_tx, pool_rx) = mpsc::channel::<Vec<u8>>();
    let rx = Mutex::new(Some(rx));
    let abort = AtomicBool::new(false);
    let first_error: Mutex<Option<String>> = Mutex::new(None);
    let (items, rx, abort, first_error) = (&header.items, &rx, &abort, &first_error);
    thread::scope(|scope| {
        scope.spawn(move || prefetch(items, start, sources, tx, pool_rx, abort, t));
        for s in conns {
            let pool_tx = pool_tx.clone();
            scope.spawn(move || {
                if let Err(e) = pump(s, rx, pool_tx, t, abort, target) {
                    if !abort.swap(true, Ordering::Relaxed) {
                        // First failure: remember the root cause and stop everything.
                        *lock(first_error) = Some(e);
                        t.shutdown_sockets();
                    }
                    // Unblocks the prefetcher if it is waiting on a full queue.
                    lock(rx).take();
                }
            });
        }
    });
    match lock(first_error).take() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The frame header is already at the start of the buffer.
type Chunk = Result<(Frame, Vec<u8>), String>;

const ABORTED: &str = "aborted";

/// With `check_trust`, the key must be the one remembered for `target` (the
/// first key a device shows is remembered).
fn open(
    shared: &Shared,
    target: &Target,
    addrs: &[SocketAddr],
    check_trust: bool,
) -> Result<(SecureStream, SocketAddr), String> {
    let me = shared.config().uuid;
    let (s, addr) = match secure::connect_any(addrs, &shared.identity, &me, &target.uuid) {
        Ok(Ok(connected)) => connected,
        Ok(Err(reason)) => return Err(refused(target, &reason)),
        Err(e) => return Err(format!("Couldn't connect to {}: {e}", target.name)),
    };
    if check_trust && !shared.trust.check(&target.uuid, &s.remote().key) {
        shared.notify();
        return Err(format!(
            "Couldn't confirm this is {}. Confirm it again to send.",
            target.name
        ));
    }
    Ok((s, addr))
}

fn refused(target: &Target, reason: &str) -> String {
    if reason == secure::UNCONFIRMED {
        format!(
            "{0} doesn't recognise this PC any more. {0} has to confirm it again.",
            target.name
        )
    } else {
        format!("{} didn't accept it: {reason}", target.name)
    }
}

/// Confirm `target`'s changed key, in the background: it shows a number that
/// the person here types ([`Pairing::submit`]). Already in `shared`.
pub fn pair(shared: &Arc<Shared>, target: Target) -> Arc<Pairing> {
    let check = Arc::new(Pairing::new(&target.uuid, &target.name, false));
    shared.add_pairing(check.clone());
    let (sh, p) = (shared.clone(), check.clone());
    let spawned = thread::Builder::new().name("pair".into()).spawn(move || {
        let config = sh.config();
        // The key doesn't have to match: this is how a changed key is confirmed.
        let opened = open(&sh, &target, &target.addrs, false).and_then(|(mut s, _)| {
            let request = PairRequest {
                sender_uuid: config.uuid,
                sender_name: config.name,
                sender_os: std::env::consts::OS.into(),
                sender_port: sh.listen_port.load(Ordering::Relaxed),
                app_version: crate::VERSION.into(),
            };
            proto::write_pair_request(&mut s, &request).map_err(|e| net_error(e, &target))?;
            match proto::read_reply(&mut s) {
                Ok(Ok(())) => Ok(s),
                Ok(Err(reason)) => Err(refused(&target, &reason)),
                // An older WireFerry doesn't know this request and closes the connection.
                Err(_) => Err(format!(
                    "{} didn't answer. It may need a newer {}.",
                    target.name,
                    crate::NAME
                )),
            }
        });
        let notify = || sh.notify();
        let me = sh.identity.public;
        let result = opened.map_err(Ending::Failed).and_then(|s| {
            let key = s.remote().key;
            pairing::request(s, &p, &me, &notify).map(|()| key)
        });
        match result {
            Ok(key) => {
                sh.trust.confirm(&target.uuid, &key);
                p.update(PairingState::Confirmed);
            }
            Err(Ending::Closed) => p.update(PairingState::Dismissed),
            Err(Ending::Failed(e)) => {
                log::warn!("confirming {}: {e}", target.name);
                p.update(PairingState::Failed(e));
            }
        }
        sh.notify();
    });
    if spawned.is_err() {
        check.update(PairingState::Failed("Couldn't start".into()));
    }
    check
}

enum ContactError {
    Refused(String),
    /// What to tell the person here.
    Failed(String),
}

/// Returns `target`'s key and, after an ask, [`proto::CONTACT_WAITING`] or
/// [`proto::CONTACT_ADDED`].
fn contact_op(shared: &Shared, target: &Target, op: ContactOp) -> Result<(Key, u8), ContactError> {
    let (mut s, _) = open(shared, target, &target.addrs, true).map_err(ContactError::Failed)?;
    let config = shared.config();
    let request = ContactRequest {
        sender_uuid: config.uuid,
        sender_name: config.name,
        sender_os: std::env::consts::OS.into(),
        sender_port: shared.listen_port.load(Ordering::Relaxed),
        app_version: crate::VERSION.into(),
        op,
    };
    let failed = |e: io::Error| ContactError::Failed(net_error(e, target));
    proto::write_contact_request(&mut s, &request).map_err(failed)?;
    match proto::read_reply(&mut s) {
        Ok(Ok(())) => {}
        Ok(Err(reason)) => return Err(ContactError::Refused(reason)),
        // An older WireFerry doesn't know this request and closes the connection.
        Err(_) => {
            return Err(ContactError::Failed(format!(
                "{} didn't answer. It may need a newer {}.",
                target.name,
                crate::NAME
            )));
        }
    }
    let mut answer = [proto::CONTACT_WAITING];
    if op == ContactOp::Ask {
        s.read_exact(&mut answer).map_err(failed)?;
    }
    Ok((s.remote().key, answer[0]))
}

/// In the background. Once it went through, the request waits in
/// `shared.contact_requests` for the answer.
pub fn ask_contact(shared: &Arc<Shared>, target: Target) {
    let sh = shared.clone();
    let _ = thread::Builder::new()
        .name("contact".into())
        .spawn(move || {
            match contact_op(&sh, &target, ContactOp::Ask) {
                Ok((key, proto::CONTACT_ADDED)) => {
                    lock(&sh.contact_requests).remove(&target.uuid);
                    if sh.trust.add_contact(&target.uuid, &key) {
                        sh.stop_findable();
                        sh.toast(format!("{} is a contact now", target.name));
                    }
                }
                Ok(_) => {
                    lock(&sh.contact_requests).insert(
                        target.uuid.clone(),
                        PendingContact {
                            id: uuid::Uuid::new_v4().to_string(),
                            name: target.name.clone(),
                            incoming: false,
                        },
                    );
                }
                Err(ContactError::Refused(reason)) => sh.toast(refused(&target, &reason)),
                Err(ContactError::Failed(e)) => sh.toast(e),
            }
            sh.notify();
        });
}

/// Accepting needs `target` online; declining is done here whatever happens.
pub fn answer_contact(shared: &Arc<Shared>, target: Target, accept: bool) {
    if !accept {
        lock(&shared.contact_requests).remove(&target.uuid);
        shared.notify();
    }
    let sh = shared.clone();
    let _ = thread::Builder::new()
        .name("contact".into())
        .spawn(move || {
            let op = if accept {
                ContactOp::Accept
            } else {
                ContactOp::Decline
            };
            let result = contact_op(&sh, &target, op);
            if !accept {
                return;
            }
            match result {
                Ok((key, _)) => {
                    lock(&sh.contact_requests).remove(&target.uuid);
                    if sh.trust.add_contact(&target.uuid, &key) {
                        sh.stop_findable();
                        sh.toast(format!("{} is a contact now", target.name));
                    }
                }
                Err(ContactError::Refused(_)) => {
                    lock(&sh.contact_requests).remove(&target.uuid);
                    sh.toast(format!(
                        "{}'s request has ended. It can send a new one.",
                        target.name
                    ));
                }
                Err(ContactError::Failed(e)) => sh.toast(e),
            }
            sh.notify();
        });
}

pub fn withdraw_contact(shared: &Arc<Shared>, target: Target) {
    lock(&shared.contact_requests).remove(&target.uuid);
    shared.notify();
    let sh = shared.clone();
    let _ = thread::Builder::new()
        .name("contact".into())
        .spawn(move || {
            let _ = contact_op(&sh, &target, ContactOp::Withdraw);
        });
}

fn net_error(e: io::Error, target: &Target) -> String {
    match e.kind() {
        io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe
        | io::ErrorKind::UnexpectedEof => {
            // Also what a crash or a dropped network looks like, not only a cancel.
            format!("The connection to {} was lost", target.name)
        }
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
            format!("{} stopped responding", target.name)
        }
        _ => format!("Network error: {e}"),
    }
}

fn prefetch(
    items: &[Item],
    start: proto::Resume,
    sources: &[Option<Source>],
    tx: SyncSender<Chunk>,
    pool: Receiver<Vec<u8>>,
    abort: &AtomicBool,
    t: &Transfer,
) {
    thread::scope(|scope| {
        let mut ahead = OpenAhead::start(scope, items, start, sources);
        let mut open: Option<(u32, File)> = None;
        for frame in ChunkCursor::starting_at(items, CHUNK, start) {
            if abort.load(Ordering::Relaxed) || t.is_cancelled() {
                return;
            }
            let Some(source) = &sources[frame.item as usize] else {
                return;
            };
            let len = frame.len as usize;
            let mut buf = pool
                .try_recv()
                .unwrap_or_else(|_| vec![0u8; FRAME_LEN + CHUNK as usize]);
            let read = (|| {
                if open.as_ref().map(|(i, _)| *i) != Some(frame.item) {
                    // Chunks come in file order: a file is read from its start,
                    // or from where a resumed transfer continues.
                    let mut f = match &mut ahead {
                        Some(ahead) => ahead.next()?,
                        None => source.open()?,
                    };
                    if frame.offset > 0 {
                        f.seek(SeekFrom::Start(frame.offset))?;
                    }
                    open = Some((frame.item, f));
                }
                open.as_mut()
                    .unwrap()
                    .1
                    .read_exact(&mut buf[FRAME_LEN..FRAME_LEN + len])
            })();
            let chunk = match read {
                Ok(()) => {
                    frame.encode(&mut buf[..FRAME_LEN]);
                    Ok((frame, buf))
                }
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    Err(format!("{source} changed while sending"))
                }
                Err(e) => Err(format!("Couldn't read {source}: {e}")),
            };
            let failed = chunk.is_err();
            if tx.send(chunk).is_err() || failed {
                return;
            }
        }
    });
}

/// How many picked files are opened at the same time.
const OPENERS: usize = 8;

/// Opens files before their turn, when some were picked on a phone: Android
/// asks the app that owns a file to open it, which takes longer than reading
/// a small one. Dropping this ends its threads.
struct OpenAhead {
    /// One queue per thread; the `n`th file comes from queue `n % OPENERS`.
    queues: Vec<Receiver<io::Result<File>>>,
    next: usize,
}

impl OpenAhead {
    /// `None` when nothing was picked: plain paths open fast.
    fn start<'scope>(
        scope: &'scope thread::Scope<'scope, '_>,
        items: &[Item],
        start: proto::Resume,
        sources: &'scope [Option<Source>],
    ) -> Option<Self> {
        if !sources
            .iter()
            .any(|source| matches!(source, Some(Source::Picked { .. })))
        {
            return None;
        }
        // The files as the chunks will ask for them.
        let mut order: Vec<u32> = ChunkCursor::starting_at(items, CHUNK, start)
            .map(|frame| frame.item)
            .collect();
        order.dedup();
        let queues = (0..OPENERS)
            .map(|first| {
                let mine: Vec<u32> = order.iter().copied().skip(first).step_by(OPENERS).collect();
                // Short, so that few files are open at once.
                let (tx, rx) = mpsc::sync_channel(1);
                scope.spawn(move || {
                    for item in mine {
                        let Some(source) = &sources[item as usize] else {
                            return;
                        };
                        if tx.send(source.open()).is_err() {
                            return;
                        }
                    }
                });
                rx
            })
            .collect();
        Some(Self { queues, next: 0 })
    }

    fn next(&mut self) -> io::Result<File> {
        let queue = &self.queues[self.next % OPENERS];
        self.next += 1;
        queue
            .recv()
            .unwrap_or_else(|_| Err(io::Error::other("it couldn't be opened")))
    }
}

fn pump(
    mut s: SecureStream,
    rx: &Mutex<Option<Receiver<Chunk>>>,
    pool: Sender<Vec<u8>>,
    t: &Transfer,
    abort: &AtomicBool,
    target: &Target,
) -> Result<(), String> {
    loop {
        if abort.load(Ordering::Relaxed) || t.is_cancelled() {
            return Err(ABORTED.into());
        }
        let next = match lock(rx).as_ref() {
            Some(rx) => rx.recv().ok(),
            None => return Err(ABORTED.into()),
        };
        let Some(chunk) = next else { break };
        let (frame, buf) = chunk?;
        // Header and payload go out in one write.
        s.write_all(&buf[..FRAME_LEN + frame.len as usize])
            .map_err(|e| net_error(e, target))?;
        t.add_done(frame.len as u64);
        let _ = pool.send(buf);
    }
    if abort.load(Ordering::Relaxed) || t.is_cancelled() {
        return Err(ABORTED.into());
    }
    let mut end = [0u8; FRAME_LEN];
    Frame::END.encode(&mut end);
    s.write_all(&end)
        .and_then(|_| s.flush())
        .map_err(|e| net_error(e, target))?;
    match proto::read_reply(&mut s) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(msg)) => Err(format!("{}: {msg}", target.name)),
        Err(e) => Err(net_error(e, target)),
    }
}

/// `base`, or `base (1)`, `base (2)`… whichever isn't in `used` yet.
fn unused(base: String, used: &mut HashSet<String>) -> String {
    let mut name = base.clone();
    let mut n = 1;
    while !used.insert(name.to_lowercase()) {
        name = util::with_suffix(&base, n);
        n += 1;
    }
    name
}

/// The items and, per item, the local file to read.
fn scan(shared: &Shared, t: &Transfer) -> Result<(Vec<Item>, Vec<Option<Source>>), String> {
    let mut items = Vec::new();
    let mut sources = Vec::new();
    // Two selected items with the same name (from different folders) get distinct names.
    let mut used_names = HashSet::new();
    for path in &t.sources {
        if let Some(uri) = picked::uri(path) {
            let files = shared.picked.get().ok_or(PICK_AGAIN)?;
            let top = files.describe(uri).map_err(|e| match e.kind() {
                io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound => PICK_AGAIN.to_string(),
                _ => format!("Couldn't read what you chose: {e}"),
            })?;
            let name = unused(picked::safe_name(&top.name), &mut used_names);
            if t.sources.len() == 1 {
                // Going through a big folder takes a while.
                t.set_title(name.clone(), 1);
                shared.notify();
            }
            add_picked(files, top, name, t, &mut items, &mut sources)?;
            continue;
        }
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        let name = unused(display_name(path), &mut used_names);
        if !meta.is_dir() {
            items.push(file_item(name, &meta));
            sources.push(Some(Source::Path(path.clone())));
            continue;
        }
        items.push(Item::dir(name.clone()));
        sources.push(None);
        for entry in WalkDir::new(path)
            .min_depth(1)
            .follow_links(false)
            .sort_by_file_name()
        {
            if t.is_cancelled() {
                return Err("Cancelled".into());
            }
            let entry = entry.map_err(|e| format!("Couldn't read folder: {e}"))?;
            let rel = entry.path().strip_prefix(path).map_err(|e| e.to_string())?;
            let rel: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            let item_path = format!("{name}/{}", rel.join("/"));
            let ft = entry.file_type();
            if ft.is_dir() {
                items.push(Item::dir(item_path));
                sources.push(None);
            } else if ft.is_file() {
                let meta = entry
                    .metadata()
                    .map_err(|e| format!("Couldn't read {}: {e}", entry.path().display()))?;
                items.push(file_item(item_path, &meta));
                sources.push(Some(Source::Path(entry.into_path())));
            }
            // Symlinks and special files are skipped.
        }
    }
    if items.is_empty() {
        return Err("Nothing to send".into());
    }
    Ok((items, sources))
}

/// A picked file, or a picked folder with everything in it, as `path`. In
/// name order, so that a retry finds the same list and can resume.
fn add_picked(
    files: &Arc<dyn PickedFiles>,
    item: PickedItem,
    path: String,
    t: &Transfer,
    items: &mut Vec<Item>,
    sources: &mut Vec<Option<Source>>,
) -> Result<(), String> {
    if t.is_cancelled() {
        return Err("Cancelled".into());
    }
    if !item.dir {
        items.push(Item {
            modified: item.modified,
            ..Item::file(path.clone(), item.size)
        });
        sources.push(Some(Source::Picked {
            files: files.clone(),
            uri: item.uri,
            path,
        }));
        return Ok(());
    }
    // An error rather than a folder with files missing: nobody would notice.
    let mut inside = files
        .list(&item.uri)
        .map_err(|e| format!("Couldn't read {path}: {e}"))?;
    items.push(Item::dir(path.clone()));
    sources.push(None);
    inside.sort_by(|a, b| (&a.name, &a.uri).cmp(&(&b.name, &b.uri)));
    let mut used = HashSet::new();
    for child in inside {
        let name = unused(picked::safe_name(&child.name), &mut used);
        add_picked(files, child, format!("{path}/{name}"), t, items, sources)?;
    }
    Ok(())
}

fn file_item(path: String, meta: &std::fs::Metadata) -> Item {
    let modified = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64);
    Item {
        modified,
        ..Item::file(path, meta.len())
    }
}
