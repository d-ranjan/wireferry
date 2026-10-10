//! Sending side of the transfer engine.

use std::collections::{HashMap, HashSet};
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

use crate::model::{
    Compat, Delivery, Direction, Message, NOT_DELIVERED, Peer, PendingContact, Shared, Status,
    Transfer, lock,
};
use crate::proto::{
    self, CHUNK, ChunkCursor, ContactOp, ContactRequest, FRAME_LEN, Frame, Header, Item,
    PairRequest, TextMessage,
};
use crate::secure::pairing::{self, Ending};
use crate::secure::{self, Key, Pairing, PairingState, SecureStream};
use crate::util;

/// Who to send to.
#[derive(Clone, Debug)]
pub struct Target {
    pub uuid: String,
    pub name: String,
    /// The device's addresses, best first; the first that connects is used.
    pub addrs: Vec<SocketAddr>,
}

/// Send a text message in the background. The returned message is already
/// registered in `shared`; its delivery state updates when the other side answers.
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

/// (Re)try delivering an outgoing message. The id stays the same, so the
/// receiver ignores a copy it already has.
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

/// Tell the other PC to edit or delete something sent earlier, and do the
/// same here once it has. Both PCs must be online: nothing is kept to deliver
/// later, so a failure is reported and nothing changes.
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

/// Start sending `paths` (files and/or directories) in the background.
/// The returned transfer is already registered in `shared`.
pub fn send(shared: &Arc<Shared>, target: Target, paths: Vec<PathBuf>) -> Arc<Transfer> {
    start(shared, target, paths, None)
}

/// Send what `earlier` sent once more, as a new transfer. When the other PC
/// still has what arrived of it, only the rest is sent.
pub fn retry(shared: &Arc<Shared>, target: Target, earlier: &Transfer) -> Arc<Transfer> {
    start(
        shared,
        target,
        earlier.sources.clone(),
        Some(earlier.id.clone()),
    )
}

fn start(
    shared: &Arc<Shared>,
    target: Target,
    paths: Vec<PathBuf>,
    resume_of: Option<String>,
) -> Arc<Transfer> {
    let transfer = new_transfer(&target.uuid, paths);
    shared.add_transfer(transfer.clone());
    run_in_background(shared, transfer.clone(), target, resume_of);
    transfer
}

fn new_transfer(uuid: &str, paths: Vec<PathBuf>) -> Arc<Transfer> {
    let title = match paths.as_slice() {
        [one] => display_name(one),
        many => format!("{} items", many.len()),
    };
    Transfer::new(
        uuid::Uuid::new_v4().to_string(),
        uuid.to_string(),
        Direction::Outgoing,
        title,
        paths,
    )
}

/// Run `transfer` (already registered) on a thread of its own.
fn run_in_background(
    shared: &Arc<Shared>,
    transfer: Arc<Transfer>,
    target: Target,
    resume_of: Option<String>,
) {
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
}

/// How long something sent to everyone waits for an offline device.
pub const WAIT_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// What sending to everyone did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Everyone {
    /// Devices it is being sent to now.
    pub sending: usize,
    /// Devices that are offline (or can't receive yet): they get it when
    /// they are back.
    pub waiting: usize,
}

/// Every device this PC knows (online or not, including remembered
/// conversations), and whether it can receive right now.
pub fn everyone(shared: &Shared) -> Vec<(Target, bool)> {
    let timeout = shared.offline_after();
    let mut all: Vec<(Target, bool)> = lock(&shared.peers)
        .values()
        .map(|p| {
            let ready = p.is_online(timeout) && p.compat() == Compat::Same;
            (target_of(p), ready)
        })
        .collect();
    all.sort_by_key(|(t, _)| t.name.to_lowercase());
    all
}

fn target_of(p: &Peer) -> Target {
    Target {
        uuid: p.uuid.clone(),
        name: p.name.clone(),
        addrs: p.addrs.clone(),
    }
}

/// Send `paths` to every device this PC knows, each as a transfer of its
/// own in that device's conversation. Devices that can't receive now wait
/// (see [`send_waiting`]). Only the update master sends to everyone.
pub fn send_to_everyone(shared: &Arc<Shared>, paths: Vec<PathBuf>) -> Everyone {
    let mut done = Everyone::default();
    if !shared.is_update_master() {
        return done;
    }
    for (target, ready) in everyone(shared) {
        let transfer = new_transfer(&target.uuid, paths.clone());
        if ready {
            shared.add_transfer(transfer.clone());
            run_in_background(shared, transfer, target, None);
            done.sending += 1;
        } else {
            transfer.set_status(Status::Waiting);
            shared.add_transfer(transfer);
            done.waiting += 1;
        }
    }
    log::info!(
        "sending to everyone: {} now, {} waiting",
        done.sending,
        done.waiting
    );
    done
}

/// Send the message `text` to every device this PC knows, like
/// [`send_to_everyone`].
pub fn text_to_everyone(shared: &Arc<Shared>, text: String) -> Everyone {
    let mut done = Everyone::default();
    if !shared.is_update_master() {
        return done;
    }
    for (target, ready) in everyone(shared) {
        let message = Message::new(
            uuid::Uuid::new_v4().to_string(),
            target.uuid.clone(),
            Direction::Outgoing,
            text.clone(),
        );
        if ready {
            shared.add_message(message.clone());
            deliver(shared, message, target);
            done.sending += 1;
        } else {
            message.set_delivery(Delivery::Waiting);
            shared.add_message(message);
            done.waiting += 1;
        }
    }
    log::info!(
        "message to everyone: {} now, {} waiting",
        done.sending,
        done.waiting
    );
    done
}

/// Look at what waits for a device every few seconds (see [`send_waiting`]).
pub fn start_outbox(shared: &Arc<Shared>) {
    let sh = shared.clone();
    let _ = thread::Builder::new().name("outbox".into()).spawn(move || {
        loop {
            send_waiting(&sh);
            thread::sleep(Duration::from_secs(2));
        }
    });
}

/// Start what waits for a device that can receive now, and give up on what
/// has waited longer than [`WAIT_FOR`].
pub fn send_waiting(shared: &Arc<Shared>) {
    let ready: HashMap<String, Target> = everyone(shared)
        .into_iter()
        .filter(|(_, ready)| *ready)
        .map(|(t, _)| (t.uuid.clone(), t))
        .collect();
    let now = chrono::Local::now();
    let expired = |created: chrono::DateTime<chrono::Local>| {
        (now - created).to_std().is_ok_and(|age| age > WAIT_FOR)
    };
    let waiting: Vec<Arc<Transfer>> = lock(&shared.transfers)
        .iter()
        .filter(|t| t.status() == Status::Waiting)
        .cloned()
        .collect();
    for t in waiting {
        if let Some(target) = ready.get(&t.peer_uuid) {
            t.set_status(Status::Preparing);
            run_in_background(shared, t, target.clone(), None);
        } else if expired(t.created) {
            t.set_status(Status::Failed(NOT_DELIVERED.into()));
            shared.notify();
        }
    }
    let waiting: Vec<Arc<Message>> = lock(&shared.messages)
        .iter()
        .filter(|m| m.delivery() == Delivery::Waiting)
        .cloned()
        .collect();
    for m in waiting {
        if let Some(target) = ready.get(&m.peer_uuid) {
            deliver(shared, m, target.clone());
        } else if expired(m.created) {
            m.set_delivery(Delivery::Failed(NOT_DELIVERED.into()));
            shared.notify();
        }
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The receiver's answer when it no longer has what a resumed transfer needs.
const CANT_RESUME: &str = "can't resume";

fn run(
    shared: &Shared,
    t: &Transfer,
    target: &Target,
    resume_of: Option<&str>,
) -> Result<(), String> {
    let (items, sources) = scan(&t.sources, t)?;
    let total: u64 = items.iter().filter(|i| !i.dir).map(|i| i.size).sum();
    let files = items.iter().filter(|i| !i.dir).count();
    let title = match t.sources.as_slice() {
        [one] => display_name(one),
        _ if files == 1 => display_name(sources.iter().flatten().next().unwrap()),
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

/// Ask the receiver where the failed transfer `old` can continue. `None`
/// when it can't (or is a LANShare that doesn't know resuming).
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
    // An older LANShare closes the connection instead of answering.
    proto::read_reply(&mut s).ok()?.ok()?;
    let at = proto::read_position(&mut s).ok()?;
    // Only a position inside the files (or at their very end) makes sense.
    let inside = items
        .get(at.item as usize)
        .is_some_and(|i| !i.dir && at.offset < i.size);
    let end = at.item as usize == items.len() && at.offset == 0;
    (inside || end).then_some(at)
}

/// Send `items`, all of them or from where `resume` says.
fn transfer(
    shared: &Shared,
    t: &Transfer,
    target: &Target,
    items: Vec<Item>,
    sources: &[Option<PathBuf>],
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

/// A chunk ready to send: the frame header is already encoded at the start of the buffer.
type Chunk = Result<(Frame, Vec<u8>), String>;

const ABORTED: &str = "aborted";

/// Open an encrypted connection to the first of `addrs` where `target`
/// answers. With `check_trust`, its key must be the one remembered for it
/// (the first key a device shows is remembered).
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

/// The other side refused the connection or the request.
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

/// Confirm `target`'s key with a number, in the background (after its key
/// changed): it shows a number, which the person here types
/// ([`Pairing::submit`]). The returned request is already registered in
/// `shared`.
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
                // An older LANShare doesn't know this request and closes the connection.
                Err(_) => Err(format!(
                    "{} didn't answer. It may need a newer LANShare.",
                    target.name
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

/// Why a contact request (or its answer) didn't go through.
enum ContactError {
    /// The other PC answered with this reason.
    Refused(String),
    /// What to tell the person here.
    Failed(String),
}

/// Tell `target` `op` about a contact request. Returns its key, and after an
/// ask, what became of it ([`proto::CONTACT_WAITING`] or [`proto::CONTACT_ADDED`]).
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
        // An older LANShare doesn't know this request and closes the connection.
        Err(_) => {
            return Err(ContactError::Failed(format!(
                "{} didn't answer. It may need a newer LANShare.",
                target.name
            )));
        }
    }
    let mut answer = [proto::CONTACT_WAITING];
    if op == ContactOp::Ask {
        s.read_exact(&mut answer).map_err(failed)?;
    }
    Ok((s.remote().key, answer[0]))
}

/// Ask `target` to add this PC to its contacts, in the background. Once it
/// went through, the request waits in `shared.contact_requests` for the
/// other person's answer.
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

/// Answer `target`'s contact request, in the background. Accepting needs it
/// to be online; declining is done here whatever happens.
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

/// Take back the contact request sent to `target`.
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
        | io::ErrorKind::UnexpectedEof => format!("{} stopped the transfer", target.name),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
            format!("{} stopped responding", target.name)
        }
        _ => format!("Network error: {e}"),
    }
}

/// Read every chunk in order from `start` on and queue it for the streams.
fn prefetch(
    items: &[Item],
    start: proto::Resume,
    sources: &[Option<PathBuf>],
    tx: SyncSender<Chunk>,
    pool: Receiver<Vec<u8>>,
    abort: &AtomicBool,
    t: &Transfer,
) {
    let mut open: Option<(u32, File)> = None;
    for frame in ChunkCursor::starting_at(items, CHUNK, start) {
        if abort.load(Ordering::Relaxed) || t.is_cancelled() {
            return;
        }
        let Some(path) = sources[frame.item as usize].as_deref() else {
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
                let mut f = File::open(path)?;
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
                Err(format!("{} changed while sending", path.display()))
            }
            Err(e) => Err(format!("Couldn't read {}: {e}", path.display())),
        };
        let failed = chunk.is_err();
        if tx.send(chunk).is_err() || failed {
            return;
        }
    }
}

/// Send queued chunks until the queue runs dry, then the end marker.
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

/// Build the manifest. Returns the items and, per item, the local file to read.
fn scan(paths: &[PathBuf], t: &Transfer) -> Result<(Vec<Item>, Vec<Option<PathBuf>>), String> {
    let mut items = Vec::new();
    let mut sources = Vec::new();
    let mut used_names = HashSet::new();
    for path in paths {
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        // Two selected items with the same name (from different folders) get distinct names.
        let base = display_name(path);
        let mut name = base.clone();
        let mut n = 1;
        while !used_names.insert(name.to_lowercase()) {
            name = util::with_suffix(&base, n);
            n += 1;
        }
        if !meta.is_dir() {
            items.push(file_item(name, &meta));
            sources.push(Some(path.clone()));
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
                sources.push(Some(entry.into_path()));
            }
            // Symlinks and special files are skipped.
        }
    }
    if items.is_empty() {
        return Err("Nothing to send".into());
    }
    Ok((items, sources))
}

/// A file to send: its size and when it was last changed.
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
