//! End-to-end tests of shared folders: two engines in one process, talking
//! over loopback, each with its own folder in a temporary directory.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use wireferry::config::Config;
use wireferry::cowork::wire::{self, Entry, In, Msg};
use wireferry::cowork::{Attention, Engine, FileState, Folder, SyncState, Tuning};
use wireferry::model::{Shared, lock};
use wireferry::proto::{self, CoworkRequest};
use wireferry::recv;
use wireferry::secure;

/// Listeners in tests: Windows Firewall only asks about other addresses.
const LOOPBACK: std::net::IpAddr = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

struct Node {
    shared: Arc<Shared>,
    engine: Arc<Engine>,
    port: u16,
    dir: tempfile::TempDir,
}

fn tuning() -> Tuning {
    Tuning {
        settle: Duration::from_millis(150),
        scan_every: Duration::from_secs(600),
        edit_every: Duration::from_millis(200),
        retry_every: Duration::from_millis(200),
    }
}

impl Node {
    fn new(name: &str) -> Node {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            uuid: format!("uuid-{name}"),
            name: name.into(),
            download_dir: dir.path().join("downloads"),
            offline_after: 3600,
            ..Config::default()
        };
        let shared = Shared::new(config);
        let port = recv::start_on(&shared, LOOPBACK, 0).unwrap();
        let engine = Engine::start(&shared, None, tuning()).unwrap();
        Node {
            shared,
            engine,
            port,
            dir,
        }
    }

    fn uuid(&self) -> String {
        self.shared.config().uuid
    }

    fn addr(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.port))
    }

    /// Know `other`, and have it as a contact.
    fn know(&self, other: &Node) {
        self.shared.upsert_peer(
            &other.uuid(),
            &other.shared.config().name,
            "windows",
            vec![other.addr()],
        );
        self.shared
            .trust
            .add_contact(&other.uuid(), &other.shared.identity.public);
    }

    fn folder(&self, name: &str) -> PathBuf {
        let p = self.dir.path().join(name);
        fs::create_dir_all(&p).unwrap();
        p
    }

    /// Pretend the device isn't there: nothing connects to it.
    fn forget(&self, other: &Node) {
        lock(&self.shared.peers)
            .get_mut(&other.uuid())
            .unwrap()
            .last_seen = None;
    }

    fn restore(&self, other: &Node) {
        self.know(other);
    }
}

/// Cut the connection between two nodes for good, until `restore` is called
/// on both. Both stop connecting first: otherwise one side reconnects the
/// moment the other drops it.
fn disconnect(a: &Node, b: &Node) {
    a.forget(b);
    b.forget(a);
    for _ in 0..4 {
        for (x, y) in [(a, b), (b, a)] {
            if let Some(s) = x.engine.link(&y.uuid()).session() {
                s.close();
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    wait_for("the connection to end", || {
        (!a.engine.link(&b.uuid()).is_connected() && !b.engine.link(&a.uuid()).is_connected())
            .then_some(())
    });
}

fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A document open in an office program, until dropped.
struct Editor {
    _file: fs::File,
    /// Linux: LibreOffice's lock file.
    #[cfg(unix)]
    lock: PathBuf,
}

#[cfg(unix)]
impl Drop for Editor {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.lock);
    }
}

/// Windows: the way Word opens it (others may read, not write). Linux doesn't
/// lock open files: LibreOffice's lock file next to it says it's open.
fn open_in_office(path: &Path) -> Editor {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(windows)]
    options.share_mode(1);
    let file = options.open(path).unwrap();
    #[cfg(unix)]
    {
        let name = path.file_name().unwrap().to_str().unwrap();
        let lock = path.with_file_name(format!(".~lock.{name}#"));
        fs::write(&lock, b",ana,pc,01.01.2026 10:00,file:///home/ana;").unwrap();
        Editor { _file: file, lock }
    }
    #[cfg(windows)]
    Editor { _file: file }
}

fn wait_file(path: &Path, content: &[u8]) {
    wait_for(&format!("{}", path.display()), || {
        (fs::read(path).ok().as_deref() == Some(content)).then_some(())
    });
}

fn wait_gone(path: &Path) {
    wait_for(&format!("{} to go", path.display()), || {
        (!path.exists()).then_some(())
    });
}

fn settled(f: &Folder) -> bool {
    f.view().state == SyncState::UpToDate && f.pending() == 0
}

/// A shares `a_dir` with B, B accepts it into `b_dir`; both folders are up to date.
fn pair(a: &Node, b: &Node, a_dir: &Path, b_dir: &Path) -> (Arc<Folder>, Arc<Folder>) {
    a.know(b);
    b.know(a);
    a.engine.share(&b.uuid(), a_dir).unwrap();
    let request = wait_for("the request", || b.engine.requests(&a.uuid()).pop());
    assert_eq!(
        request.name,
        a_dir.file_name().unwrap().to_string_lossy().as_ref()
    );
    b.engine.accept(&request.id, b_dir).unwrap();
    let fa = wait_for("A's folder", || a.engine.folders_with(&b.uuid()).pop());
    let fb = wait_for("B's folder", || b.engine.folders_with(&a.uuid()).pop());
    wait_for("both up to date", || {
        (settled(&fa) && settled(&fb)).then_some(())
    });
    (fa, fb)
}

#[test]
fn a_share_request_is_answered_and_files_sync_both_ways() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("Reports"), b.folder("Copy"));
    fs::write(ad.join("one.txt"), b"first").unwrap();
    fs::create_dir_all(ad.join("sub/deeper")).unwrap();
    fs::write(ad.join("sub/two.txt"), b"second").unwrap();
    fs::create_dir_all(ad.join("empty")).unwrap();
    let (fa, fb) = pair(&a, &b, &ad, &bd);

    // What was there is on the other PC, empty folders too.
    wait_file(&bd.join("one.txt"), b"first");
    wait_file(&bd.join("sub/two.txt"), b"second");
    wait_for("empty folders", || {
        (bd.join("empty").is_dir() && bd.join("sub/deeper").is_dir()).then_some(())
    });
    assert_eq!(fa.name, "Reports");

    // New files, changes and deletions in both directions.
    fs::write(bd.join("from-ben.txt"), b"hello ana").unwrap();
    wait_file(&ad.join("from-ben.txt"), b"hello ana");
    fs::write(ad.join("one.txt"), b"first, edited").unwrap();
    wait_file(&bd.join("one.txt"), b"first, edited");
    fs::remove_file(bd.join("sub/two.txt")).unwrap();
    wait_gone(&ad.join("sub/two.txt"));

    // Replaced and deleted files are kept as old versions on the PC that replaced them.
    wait_for("settled", || (settled(&fa) && settled(&fb)).then_some(()));
    let kept = fb.versions();
    assert!(
        kept.iter().any(|v| v.path == "one.txt" && !v.deleted),
        "{kept:?}"
    );
    let kept = fa.versions();
    assert!(
        kept.iter().any(|v| v.path == "sub/two.txt" && v.deleted),
        "{kept:?}"
    );
    // Only files that came from the other PC are versioned.
    assert!(fb.versions().iter().all(|v| v.path != "from-ben.txt"));
}

#[test]
fn a_device_that_is_not_a_contact_cannot_open_a_session() {
    let (a, c) = (Node::new("ana"), Node::new("cat"));
    // Ana remembers Cat's key but never added it to her contacts.
    a.shared
        .upsert_peer(&c.uuid(), "cat", "windows", vec![c.addr()]);
    assert!(a.shared.trust.check(&c.uuid(), &c.shared.identity.public));

    let tcp = TcpStream::connect(a.addr()).unwrap();
    let mut s = secure::connect(tcp, &c.shared.identity, &c.uuid())
        .unwrap()
        .unwrap();
    let request = CoworkRequest {
        sender_uuid: c.uuid(),
        sender_name: "cat".into(),
        sender_os: "windows".into(),
        sender_port: c.port,
        app_version: "test".into(),
    };
    proto::write_cowork_request(&mut s, &request).unwrap();
    let reply = proto::read_reply(&mut s).unwrap();
    assert!(
        reply.is_err(),
        "a device that isn't a contact was let in: {reply:?}"
    );
    assert!(a.engine.link(&c.uuid()).session().is_none());

    // Sharing with it is refused too.
    let dir = a.folder("x");
    assert!(a.engine.share(&c.uuid(), &dir).is_err());
}

#[test]
fn both_changing_a_file_leaves_exactly_one_conflict_copy() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("doc.txt"), b"original").unwrap();
    let (fa, fb) = pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("doc.txt"), b"original");

    disconnect(&a, &b);
    fs::write(ad.join("doc.txt"), b"ana's edit").unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    fs::write(bd.join("doc.txt"), b"ben's edit, later").unwrap();
    std::thread::sleep(Duration::from_millis(600));
    a.restore(&b);
    b.restore(&a);

    // The newer save keeps the name on both PCs; the older one is a copy on both.
    wait_file(&ad.join("doc.txt"), b"ben's edit, later");
    wait_file(&bd.join("doc.txt"), b"ben's edit, later");
    let copies = |dir: &Path| -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("doc (")
            })
            .collect()
    };
    wait_for("the copy on both PCs", || {
        (copies(&ad).len() == 1 && copies(&bd).len() == 1).then_some(())
    });
    let name = copies(&ad)[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        name.contains("ana"),
        "named after the PC it came from: {name}"
    );
    assert_eq!(fs::read(copies(&ad)[0].clone()).unwrap(), b"ana's edit");
    assert_eq!(fs::read(copies(&bd)[0].clone()).unwrap(), b"ana's edit");
    wait_for("settled", || (settled(&fa) && settled(&fb)).then_some(()));
    assert_eq!(copies(&ad).len(), 1);
    assert_eq!(copies(&bd).len(), 1);
    assert!(
        fa.view()
            .attention
            .iter()
            .any(|x| matches!(x, Attention::Conflict { .. })),
        "the PC that lost the name says so"
    );
}

#[test]
fn a_conflict_copy_is_named_after_when_it_was_saved() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("doc.txt"), b"original").unwrap();
    pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("doc.txt"), b"original");

    disconnect(&a, &b);
    // Ana saved long before the PCs met again. Moved in complete, so the
    // folder never sees it with today's time.
    let saved = Local.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
    let edit = a.dir.path().join("edit.txt");
    fs::write(&edit, b"ana's edit").unwrap();
    OpenOptions::new()
        .write(true)
        .open(&edit)
        .unwrap()
        .set_modified(saved.into())
        .unwrap();
    fs::rename(&edit, ad.join("doc.txt")).unwrap();
    fs::write(bd.join("doc.txt"), b"ben's edit").unwrap();
    std::thread::sleep(Duration::from_millis(600));
    a.restore(&b);
    b.restore(&a);

    let copy = "doc (ana 2026-01-02 03.04).txt";
    wait_file(&ad.join(copy), b"ana's edit");
    wait_file(&bd.join(copy), b"ana's edit");
    wait_file(&ad.join("doc.txt"), b"ben's edit");
}

#[test]
fn a_change_beats_a_deletion_and_an_unchanged_file_is_deleted() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("changed.txt"), b"v1").unwrap();
    fs::write(ad.join("gone.txt"), b"bye").unwrap();
    let (fa, fb) = pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("changed.txt"), b"v1");
    wait_file(&bd.join("gone.txt"), b"bye");

    disconnect(&a, &b);
    fs::remove_file(ad.join("changed.txt")).unwrap();
    fs::write(bd.join("changed.txt"), b"v2").unwrap();
    fs::remove_file(ad.join("gone.txt")).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    a.restore(&b);
    b.restore(&a);

    wait_file(&ad.join("changed.txt"), b"v2");
    wait_gone(&bd.join("gone.txt"));
    wait_for("settled", || (settled(&fa) && settled(&fb)).then_some(()));
    assert!(bd.join("changed.txt").exists());
}

#[test]
fn a_large_file_arrives_intact_even_when_the_connection_drops() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    let (_fa, fb) = pair(&a, &b, &ad, &bd);

    let mut x = 88172645463325252u64;
    let data: Vec<u8> = (0..24 << 20)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect();
    fs::write(ad.join("big.bin"), &data).unwrap();
    // Drop the connection while it is on its way.
    wait_for("the transfer to start", || {
        fb.view().downloading.filter(|d| d.done > 1 << 20)
    });
    if let Some(s) = b.engine.link(&a.uuid()).session() {
        s.close();
    }
    wait_for("the whole file", || {
        (fs::read(bd.join("big.bin")).ok().as_deref() == Some(&data[..])).then_some(())
    });
    wait_for("settled", || settled(&fb).then_some(()));
    // Nothing is left half-done.
    let leftovers: Vec<_> = fs::read_dir(bd.join(".lanshare/incoming"))
        .unwrap()
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn an_update_waits_for_a_file_that_is_open_and_then_applies() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("report.docx"), b"v1").unwrap();
    let (_fa, fb) = pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("report.docx"), b"v1");

    // Ben has it open the way Word does.
    let editor = open_in_office(&bd.join("report.docx"));
    fs::write(ad.join("report.docx"), b"v2").unwrap();
    wait_for("the waiting notice", || {
        fb.view()
            .attention
            .iter()
            .any(|x| matches!(x, Attention::Waiting(p) if p == "report.docx"))
            .then_some(())
    });
    assert_eq!(fs::read(bd.join("report.docx")).unwrap(), b"v1");
    drop(editor);
    wait_file(&bd.join("report.docx"), b"v2");
    wait_for("the notice to go", || {
        fb.view().attention.is_empty().then_some(())
    });
}

#[test]
fn paths_outside_the_folder_and_oversized_messages_are_refused() {
    let (a, evil) = (Node::new("ana"), Node::new("eve"));
    let ad = a.folder("W");
    fs::write(a.dir.path().join("secret.txt"), b"secret").unwrap();
    fs::write(ad.join("fine.txt"), b"fine").unwrap();
    a.know(&evil);
    evil.know(&a);
    // Eve is a contact, so she can open a session and share a folder with Ana...
    let tcp = TcpStream::connect(a.addr()).unwrap();
    let mut s = secure::connect(tcp, &evil.shared.identity, &evil.uuid())
        .unwrap()
        .unwrap();
    let request = CoworkRequest {
        sender_uuid: evil.uuid(),
        sender_name: "eve".into(),
        sender_os: "windows".into(),
        sender_port: evil.port,
        app_version: "test".into(),
    };
    proto::write_cowork_request(&mut s, &request).unwrap();
    proto::read_reply(&mut s).unwrap().unwrap();
    // On the session itself: a timeout set on a copy of the socket handle
    // doesn't reach the reader. Every read below says what a timeout means.
    s.set_timeouts(Some(Duration::from_secs(1)), None);
    let timed_out = |e: &std::io::Error| {
        matches!(
            e.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        )
    };
    let (mut reader, mut writer) = s.split();
    let send = |w: &mut secure::SecureWriter, m: &Msg| {
        wire::write(w, &wire::control(m)).unwrap();
        w.flush().unwrap();
    };
    send(
        &mut writer,
        &Msg::ShareRequest {
            folder: "evil".into(),
            name: "..\\..\\Windows".into(),
        },
    );
    let req = wait_for("the request", || a.engine.requests(&evil.uuid()).pop());
    assert_eq!(req.name, "....Windows", "folder names are cleaned");
    a.engine.accept(&req.id, &ad).unwrap();
    let id = req.id;

    // ... but asking for files outside it, or naming them, gets nothing.
    for bad in [
        "../secret.txt",
        "..\\secret.txt",
        "C:/Windows/win.ini",
        ".lanshare/id",
        "a/../../secret.txt",
    ] {
        send(
            &mut writer,
            &Msg::Get {
                folder: id.clone(),
                id: 1,
                path: bad.into(),
                hash: "x".into(),
                offset: 0,
            },
        );
    }
    send(
        &mut writer,
        &Msg::State {
            folder: id.clone(),
            page: 0,
            last: true,
            entries: vec![
                Entry {
                    path: "../planted.txt".into(),
                    id: "00".into(),
                    size: 1,
                    mtime: 1,
                },
                Entry {
                    path: "CON".into(),
                    id: "00".into(),
                    size: 1,
                    mtime: 1,
                },
                // A fine path, but an id that would name a file elsewhere.
                Entry {
                    path: "fine2.txt".into(),
                    id: "..\\..\\..\\planted".into(),
                    size: 1,
                    mtime: 1,
                },
            ],
        },
    );
    // Everything asked for was refused, and nothing was asked of Eve.
    let mut refused = 0;
    let mut asked_for_bad_path = false;
    let start = Instant::now();
    while refused < 5 {
        match wire::read(&mut reader) {
            Ok(In::Control(Msg::GetFailed { .. })) => refused += 1,
            Ok(In::Control(Msg::Get { path, .. })) => {
                asked_for_bad_path |= path.contains("..") || path == "CON" || path == "fine2.txt"
            }
            Ok(_) => {}
            Err(e) if timed_out(&e) && start.elapsed() < Duration::from_secs(10) => {}
            Err(e) => panic!("connection ended early after {refused} refusals: {e}"),
        }
    }
    // Ana would ask for the file with the bad id once she has the list:
    // read until she has been quiet for a second.
    while let Ok(msg) = wire::read(&mut reader) {
        if let In::Control(Msg::Get { path, .. }) = msg {
            asked_for_bad_path |= path == "fine2.txt";
        }
    }
    assert!(!a.dir.path().join("planted.part").exists());
    assert!(!asked_for_bad_path);
    assert!(!a.dir.path().join("planted.txt").exists());
    assert!(!ad.parent().unwrap().join("planted.txt").exists());
    let fa = wait_for("the folder", || a.engine.folder(&id));
    assert!(fa.files().iter().all(|f| f.path != "../planted.txt"));

    // A message that is far too large ends the connection.
    let mut huge = vec![1u8];
    huge.extend_from_slice(&(wire::MAX_CONTROL as u32 + 1).to_be_bytes());
    writer.write_all(&huge).unwrap();
    writer.flush().unwrap();
    wait_for("the connection to end", || {
        let mut buf = [0u8; 1];
        match reader.read(&mut buf) {
            Err(e) if timed_out(&e) => None,
            Ok(0) | Err(_) => Some(()),
            Ok(_) => None,
        }
    });
}

#[test]
fn editing_an_office_file_makes_the_other_copy_read_only() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("Budget.xlsx"), b"v1").unwrap();
    let (fa, fb) = pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("Budget.xlsx"), b"v1");

    // Ana opens it: Office makes an owner file and keeps the document open.
    let editor = open_in_office(&ad.join("Budget.xlsx"));
    fs::write(ad.join("~$Budget.xlsx"), b"owner").unwrap();
    wait_for("Ben's copy to be read-only", || {
        fs::metadata(bd.join("Budget.xlsx"))
            .unwrap()
            .permissions()
            .readonly()
            .then_some(())
    });
    assert_eq!(fb.view().remote_editing, vec!["Budget.xlsx".to_string()]);
    assert!(
        fb.files()
            .iter()
            .any(|f| f.path == "Budget.xlsx" && f.state == FileState::Editing)
    );
    // The owner file itself never syncs.
    assert!(!bd.join("~$Budget.xlsx").exists());

    // Ana saves: the read-only copy still gets the new version, and is marked again.
    drop(editor);
    fs::write(ad.join("Budget.xlsx"), b"v2").unwrap();
    let editor = open_in_office(&ad.join("Budget.xlsx"));
    wait_file(&bd.join("Budget.xlsx"), b"v2");

    // She closes it: the mark goes.
    drop(editor);
    fs::remove_file(ad.join("~$Budget.xlsx")).unwrap();
    wait_for("Ben's copy to be writable", || {
        (!fs::metadata(bd.join("Budget.xlsx"))
            .unwrap()
            .permissions()
            .readonly())
        .then_some(())
    });
    wait_for("settled", || (settled(&fa) && settled(&fb)).then_some(()));
    assert!(fb.view().remote_editing.is_empty());
}

#[test]
fn an_offline_editor_can_be_unlocked_and_both_editing_is_noticed() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("Plan.docx"), b"v1").unwrap();
    let (_fa, fb) = pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("Plan.docx"), b"v1");

    let _editor = open_in_office(&ad.join("Plan.docx"));
    fs::write(ad.join("~$Plan.docx"), b"owner").unwrap();
    wait_for("the mark", || {
        fs::metadata(bd.join("Plan.docx"))
            .unwrap()
            .permissions()
            .readonly()
            .then_some(())
    });
    // Ana's PC goes away: the mark stays, and Unlock lifts it.
    disconnect(&a, &b);
    assert!(
        fs::metadata(bd.join("Plan.docx"))
            .unwrap()
            .permissions()
            .readonly()
    );
    fb.unlock();
    wait_for("unlocked", || {
        (!fs::metadata(bd.join("Plan.docx"))
            .unwrap()
            .permissions()
            .readonly())
        .then_some(())
    });
}

#[test]
fn old_versions_can_be_restored_and_the_restore_syncs() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("n.txt"), b"one").unwrap();
    let (_fa, fb) = pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("n.txt"), b"one");
    fs::write(ad.join("n.txt"), b"two").unwrap();
    wait_file(&bd.join("n.txt"), b"two");

    let version = wait_for("the old version", || {
        fb.versions().into_iter().find(|v| v.path == "n.txt")
    });
    assert!(fb.version_path(version.id).unwrap().exists());
    fb.restore(version.id);
    wait_file(&bd.join("n.txt"), b"one");
    wait_file(&ad.join("n.txt"), b"one");
    // What was replaced by the restore is kept too.
    wait_for("both versions kept", || {
        (fb.versions().iter().filter(|v| v.path == "n.txt").count() >= 2).then_some(())
    });
}

#[test]
fn stopping_ends_syncing_on_both_pcs_and_keeps_the_files() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("keep.txt"), b"kept").unwrap();
    let (fa, _fb) = pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("keep.txt"), b"kept");

    a.engine.stop(&fa.id);
    wait_for("Ben's side to end", || {
        b.engine.folders_with(&a.uuid()).is_empty().then_some(())
    });
    wait_for("Ana's side to end", || {
        (a.engine.folders_with(&b.uuid()).is_empty() && a.engine.offers(&b.uuid()).is_empty())
            .then_some(())
    });
    assert!(!b.engine.take_notices().is_empty());
    assert_eq!(fs::read(ad.join("keep.txt")).unwrap(), b"kept");
    assert_eq!(fs::read(bd.join("keep.txt")).unwrap(), b"kept");
    // Changes no longer travel.
    fs::write(ad.join("later.txt"), b"x").unwrap();
    std::thread::sleep(Duration::from_millis(800));
    assert!(!bd.join("later.txt").exists());
}

/// Removing a contact stops every folder shared with it, on both PCs, and
/// later share requests from it are declined.
#[test]
fn removing_a_contact_stops_sharing_on_both_pcs_and_keeps_the_files() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("keep.txt"), b"kept").unwrap();
    pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("keep.txt"), b"kept");

    a.shared.remove_contact(&b.uuid());
    assert!(!a.shared.trust.is_contact(&b.uuid()));
    wait_for("Ben's side to end", || {
        b.engine.folders_with(&a.uuid()).is_empty().then_some(())
    });
    assert!(a.engine.folders_with(&b.uuid()).is_empty());
    assert_eq!(fs::read(ad.join("keep.txt")).unwrap(), b"kept");
    assert_eq!(fs::read(bd.join("keep.txt")).unwrap(), b"kept");

    // The connection from before ends (it would close itself after a while
    // with nothing shared); nothing is left to reconnect for.
    for (x, y) in [(&a, &b), (&b, &a)] {
        if let Some(s) = x.engine.link(&y.uuid()).session() {
            s.close();
        }
    }
    // Ben still has Ana as a contact, but Ana doesn't take his folders.
    let other = b.folder("X");
    b.engine.share(&a.uuid(), &other).unwrap();
    wait_for("the refusal", || {
        b.engine.offers(&a.uuid()).is_empty().then_some(())
    });
    assert!(a.engine.requests(&b.uuid()).is_empty());
    assert!(b.engine.folders_with(&a.uuid()).is_empty());
}

#[test]
fn a_declined_request_goes_away() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let ad = a.folder("W");
    a.know(&b);
    b.know(&a);
    a.engine.share(&b.uuid(), &ad).unwrap();
    let request = wait_for("the request", || b.engine.requests(&a.uuid()).pop());
    assert_eq!(a.engine.offers(&b.uuid()).len(), 1);
    b.engine.decline(&request.id);
    wait_for("the answer", || {
        a.engine.offers(&b.uuid()).is_empty().then_some(())
    });
    assert!(a.engine.folders_with(&b.uuid()).is_empty());
    assert!(!a.engine.take_notices().is_empty());
    // The folder is free to share again.
    a.engine.share(&b.uuid(), &ad).unwrap();
}

#[test]
fn folders_can_not_overlap_and_sharing_needs_a_contact() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let outer = a.folder("Outer");
    let inner = outer.join("Inner");
    fs::create_dir_all(&inner).unwrap();
    // Not a contact yet.
    a.shared
        .upsert_peer(&b.uuid(), "ben", "windows", vec![b.addr()]);
    assert!(a.engine.share(&b.uuid(), &outer).is_err());
    a.know(&b);
    a.engine.share(&b.uuid(), &outer).unwrap();
    assert!(a.engine.share(&b.uuid(), &inner).is_err());
    assert!(a.engine.share(&b.uuid(), a.dir.path()).is_err());
    assert!(
        a.engine
            .share(&b.uuid(), &a.dir.path().join("missing"))
            .is_err()
    );
}

#[test]
fn a_missing_folder_is_never_read_as_everything_deleted() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    for i in 0..15 {
        fs::write(ad.join(format!("f{i}.txt")), b"x").unwrap();
    }
    let (_fa, fb) = pair(&a, &b, &ad, &bd);
    wait_for("the files", || {
        (fs::read_dir(&bd).unwrap().count() >= 16).then_some(())
    });
    // Ben's folder disappears (a drive unplugged, say).
    let moved = b.dir.path().join("moved");
    fs::rename(&bd, &moved).unwrap();
    wait_for("the missing notice", || {
        (fb.view().state == SyncState::Missing).then_some(())
    });
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        fs::read_dir(&ad).unwrap().count(),
        16,
        "nothing was deleted on Ana's PC"
    );
}

#[test]
fn a_big_deletion_waits_for_approval() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    for i in 0..20 {
        fs::write(ad.join(format!("f{i}.txt")), b"x").unwrap();
    }
    let (fa, fb) = pair(&a, &b, &ad, &bd);
    wait_for("the files", || {
        (fs::read_dir(&bd)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with('f')
            })
            .count()
            == 20)
            .then_some(())
    });
    // Ben is away; Ana deletes nearly everything.
    disconnect(&a, &b);
    for i in 0..18 {
        fs::remove_file(ad.join(format!("f{i}.txt"))).unwrap();
    }
    std::thread::sleep(Duration::from_millis(800));
    a.restore(&b);
    b.restore(&a);
    wait_for("the question", || {
        fb.view()
            .attention
            .iter()
            .any(|x| matches!(x, Attention::Deletions(n) if *n == 18))
            .then_some(())
    });
    assert!(bd.join("f0.txt").exists(), "nothing deleted before the yes");
    fb.approve_deletes();
    wait_gone(&bd.join("f0.txt"));
    wait_for("settled", || (settled(&fa) && settled(&fb)).then_some(()));
    assert!(bd.join("f19.txt").exists());
}

#[test]
fn a_renamed_file_is_copied_locally_not_fetched() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("old-name.bin"), vec![7u8; 3 << 20]).unwrap();
    let (fa, fb) = pair(&a, &b, &ad, &bd);
    wait_for("the file", || {
        (fs::metadata(bd.join("old-name.bin"))
            .map(|m| m.len())
            .unwrap_or(0)
            == 3 << 20)
            .then_some(())
    });
    fs::rename(ad.join("old-name.bin"), ad.join("new-name.bin")).unwrap();
    wait_for("the rename", || {
        (bd.join("new-name.bin").exists() && !bd.join("old-name.bin").exists()).then_some(())
    });
    wait_for("settled", || (settled(&fa) && settled(&fb)).then_some(()));
    // Nothing needed fetching: the data came from the copy already here.
    assert!(fb.view().downloading.is_none());
}

/// Linux and macOS allow names Windows can't hold: they stay on that PC, and
/// the folder says so. Linux's disks also tell capitals apart; Mac disks
/// usually don't, so there `notes.txt` would be `Notes.txt` itself.
#[cfg(unix)]
#[test]
fn names_windows_cannot_hold_stay_here_and_are_reported() {
    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("ok.txt"), b"shared").unwrap();
    fs::write(ad.join("a:b.txt"), b"colon").unwrap();
    fs::create_dir(ad.join("CON")).unwrap();
    fs::write(ad.join("CON").join("inside.txt"), b"x").unwrap();
    let case_twins = cfg!(target_os = "linux");
    fs::write(ad.join("Notes.txt"), b"first").unwrap();
    if case_twins {
        fs::write(ad.join("notes.txt"), b"second").unwrap();
    }
    let (fa, _fb) = pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("ok.txt"), b"shared");
    // Of the two that differ only in capitals, the first is shared.
    wait_file(&bd.join("Notes.txt"), b"first");
    assert!(!bd.join("a:b.txt").exists());
    assert!(!bd.join("CON").exists());
    if case_twins {
        assert!(!bd.join("notes.txt").exists());
    }
    let problems: Vec<String> = fa
        .view()
        .attention
        .into_iter()
        .filter_map(|x| match x {
            Attention::Problem { path, .. } => Some(path),
            _ => None,
        })
        .collect();
    let wanted: &[&str] = if case_twins {
        &["a:b.txt", "CON", "notes.txt"]
    } else {
        &["a:b.txt", "CON"]
    };
    for want in wanted {
        assert!(problems.iter().any(|p| p == want), "{want}: {problems:?}");
    }
    // Only where the name is, not for what such a folder holds.
    assert!(
        !problems.iter().any(|p| p == "CON/inside.txt"),
        "{problems:?}"
    );

    // Renamed to a name Windows can use: shared, and the notice goes.
    fs::rename(ad.join("a:b.txt"), ad.join("a-b.txt")).unwrap();
    wait_file(&bd.join("a-b.txt"), b"colon");
    wait_for("the notice to go", || {
        (!fa.view()
            .attention
            .iter()
            .any(|x| matches!(x, Attention::Problem { path, .. } if path == "a:b.txt")))
        .then_some(())
    });
}

/// The other PC's capitals find the file here; renaming in capitals only
/// isn't a deletion; a replaced file keeps who may run it.
#[cfg(unix)]
#[test]
fn capitals_and_permissions_follow_the_file_here() {
    use std::os::unix::fs::PermissionsExt;

    let (a, b) = (Node::new("ana"), Node::new("ben"));
    let (ad, bd) = (a.folder("W"), b.folder("W"));
    fs::write(ad.join("Report.txt"), b"v1").unwrap();
    fs::write(ad.join("run.sh"), b"echo 1").unwrap();
    let (fa, fb) = pair(&a, &b, &ad, &bd);
    wait_file(&bd.join("Report.txt"), b"v1");
    wait_file(&bd.join("run.sh"), b"echo 1");

    // Ben renames it in capitals only: nothing is deleted on Ana's PC.
    fs::rename(bd.join("Report.txt"), bd.join("report.txt")).unwrap();
    wait_for("settled", || (settled(&fa) && settled(&fb)).then_some(()));
    assert_eq!(fs::read(ad.join("Report.txt")).unwrap(), b"v1");

    // Ana changes it: Ben's file under its own capitals gets it.
    fs::write(ad.join("Report.txt"), b"v2").unwrap();
    wait_file(&bd.join("report.txt"), b"v2");
    // Linux: no second file in Ana's capitals. (A Mac disk finds the same
    // file under either.)
    #[cfg(target_os = "linux")]
    assert!(!bd.join("Report.txt").exists());

    // Ben's script stays runnable when Ana changes it.
    fs::set_permissions(bd.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(ad.join("run.sh"), b"echo 2").unwrap();
    wait_file(&bd.join("run.sh"), b"echo 2");
    let mode = fs::metadata(bd.join("run.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755);
}
