//! Sending side of the transfer engine.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use walkdir::WalkDir;

use crate::model::{Delivery, Direction, Message, Shared, Status, Transfer, lock};
use crate::proto::{self, CHUNK, ChunkCursor, FRAME_LEN, Frame, Header, Item, TextMessage};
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
                text: m.text.clone(),
                app_version: crate::VERSION.into(),
            };
            let result = util::connect_any(&target.addrs)
                .map_err(|e| format!("Couldn't connect to {}: {e}", target.name))
                .and_then(|(mut s, _)| {
                    let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
                    let _ = s.set_write_timeout(Some(Duration::from_secs(15)));
                    proto::write_message(&mut s, &request).map_err(|e| net_error(e, &target))?;
                    match proto::read_reply(&mut s) {
                        Ok(Ok(())) => Ok(()),
                        Ok(Err(msg)) => Err(format!("{} didn't accept it: {msg}", target.name)),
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

/// Start sending `paths` (files and/or directories) in the background.
/// The returned transfer is already registered in `shared`.
pub fn send(shared: &Arc<Shared>, target: Target, paths: Vec<PathBuf>) -> Arc<Transfer> {
    let title = match paths.as_slice() {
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
        let result = run(&sh, &t, &target);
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

fn run(shared: &Shared, t: &Transfer, target: &Target) -> Result<(), String> {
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

    let config = shared.config();
    let streams = proto::stream_count(total, config.streams);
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
        let connected = match addr {
            Some(a) => util::connect(a),
            None => util::connect_any(&target.addrs).map(|(s, a)| {
                addr = Some(a);
                s
            }),
        };
        let mut s = connected.map_err(|e| format!("Couldn't connect to {}: {e}", target.name))?;
        t.add_socket(&s);
        let _ = s.set_write_timeout(Some(Duration::from_secs(60)));
        let _ = s.set_read_timeout(Some(Duration::from_secs(120)));
        proto::write_header(&mut s, &header).map_err(|e| net_error(e, target))?;
        conns.push(s);
    }
    for s in &mut conns {
        match proto::read_reply(s) {
            Ok(Ok(())) => {}
            Ok(Err(msg)) => {
                return Err(match msg.as_str() {
                    "declined" => format!("{} declined", target.name),
                    "no response" => format!("{} didn't respond", target.name),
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
    let (items, sources, rx, abort, first_error) =
        (&header.items, &sources, &rx, &abort, &first_error);
    thread::scope(|scope| {
        scope.spawn(move || prefetch(items, sources, tx, pool_rx, abort, t));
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

/// Read every chunk in order and queue it for the streams.
fn prefetch(
    items: &[Item],
    sources: &[Option<PathBuf>],
    tx: SyncSender<Chunk>,
    pool: Receiver<Vec<u8>>,
    abort: &AtomicBool,
    t: &Transfer,
) {
    let mut open: Option<(u32, File)> = None;
    for frame in ChunkCursor::new(items, CHUNK) {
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
                // Chunks come in file order, so a fresh handle is already at offset 0.
                open = Some((frame.item, File::open(path)?));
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
    mut s: TcpStream,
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
            items.push(Item {
                path: name,
                size: meta.len(),
                dir: false,
            });
            sources.push(Some(path.clone()));
            continue;
        }
        items.push(Item {
            path: name.clone(),
            size: 0,
            dir: true,
        });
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
                items.push(Item {
                    path: item_path,
                    size: 0,
                    dir: true,
                });
                sources.push(None);
            } else if ft.is_file() {
                let size = entry
                    .metadata()
                    .map_err(|e| format!("Couldn't read {}: {e}", entry.path().display()))?
                    .len();
                items.push(Item {
                    path: item_path,
                    size,
                    dir: false,
                });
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
