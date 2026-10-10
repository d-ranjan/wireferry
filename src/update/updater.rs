//! Getting this PC updated: fetching a newer update the master announces,
//! keeping it until it is installed, and starting Setup.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ed25519_dalek::VerifyingKey;

use super::store::{self, Package};
use super::{Version, fetch};
use crate::model::{Shared, Status, lock};

/// After a failed fetch, the next one waits this long.
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// Where installing the update stands.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Install {
    #[default]
    Idle,
    /// Update now was pressed; transfers are still running.
    WaitingForTransfers,
    /// Windows is asking for administrator approval.
    Starting,
    /// Setup runs; it closes LANShare and starts the new version.
    Started,
    /// Setup couldn't be started; why, for the person.
    Failed(String),
}

#[derive(Default)]
struct State {
    /// The key updates must be signed with, and where fetched ones go.
    /// Without them nothing is fetched (tests, builds without a key).
    trusted: Option<(VerifyingKey, PathBuf)>,
    /// A checked update newer than this LANShare: LANShare can't be used
    /// until it is installed.
    ready: Option<Package>,
    fetching: bool,
    failed_at: Option<Instant>,
    install: Install,
}

/// This PC's updates. Lives in [`Shared::updater`].
#[derive(Default)]
pub struct Updater {
    state: Mutex<State>,
}

impl Updater {
    /// Fetch updates signed with `key` into `dir` from now on.
    pub fn trust(&self, key: VerifyingKey, dir: PathBuf) {
        lock(&self.state).trusted = Some((key, dir));
    }

    /// The update waiting to be installed. While there is one, LANShare
    /// shows only the update screen.
    pub fn ready(&self) -> Option<Package> {
        lock(&self.state).ready.clone()
    }

    /// Make `package` the update to install (checked by the caller).
    pub fn set_ready(&self, package: Package) {
        lock(&self.state).ready = Some(package);
    }

    pub fn install_state(&self) -> Install {
        lock(&self.state).install.clone()
    }
}

/// At startup: trust the built-in key, and pick up the update this PC
/// publishes or fetched before, if it is newer than this LANShare. Older
/// ones are deleted.
pub fn init(shared: &Arc<Shared>) {
    let (Some(key), Some(dir)) = (super::master_key(), super::download_dir()) else {
        return;
    };
    shared.updater.trust(key, dir.clone());
    let current = Version::current();
    if let Some(offer) = shared.update_master.get().and_then(|m| m.offer())
        && offer.version() > current
    {
        log::info!(
            "LANShare {} is published here; update",
            offer.release.version
        );
        shared.updater.set_ready(offer);
        return;
    }
    match store::stored(&dir) {
        Some(p) if p.version() > current && p.is_genuine(&key) => {
            log::info!("LANShare {} was fetched before; update", p.release.version);
            shared.updater.set_ready(p);
        }
        Some(_) => store::clear(&dir),
        None => {}
    }
}

/// The master installs the update it just published as well, if it is newer.
pub fn after_publishing(shared: &Shared, package: Package) {
    if package.version() > Version::current() {
        shared.updater.set_ready(package);
        shared.notify();
    }
}

/// A device announced that it hands out LANShare `offered` at `addrs`.
/// Fetch it in the background if it is newer than this LANShare and than
/// the update already waiting, unless a fetch is running or just failed.
pub fn noticed(shared: &Arc<Shared>, offered: &str, addrs: Vec<SocketAddr>) {
    let Some(version) = Version::parse(offered) else {
        return;
    };
    let (key, dir, newer_than) = {
        let mut s = lock(&shared.updater.state);
        let Some((key, dir)) = s.trusted.clone() else {
            return;
        };
        let newer_than = s
            .ready
            .as_ref()
            .map_or(Version::current(), Package::version)
            .max(Version::current());
        let installing = !matches!(s.install, Install::Idle | Install::Failed(_));
        let resting = s.failed_at.is_some_and(|t| t.elapsed() < RETRY_AFTER);
        if version <= newer_than || s.fetching || installing || resting {
            return;
        }
        s.fetching = true;
        (key, dir, newer_than)
    };
    let sh = shared.clone();
    let spawned = thread::Builder::new()
        .name("update".into())
        .spawn(move || run_fetch(&sh, &addrs, &key, newer_than, &dir));
    if spawned.is_err() {
        lock(&shared.updater.state).fetching = false;
    }
}

fn run_fetch(
    shared: &Shared,
    addrs: &[SocketAddr],
    key: &VerifyingKey,
    newer_than: Version,
    dir: &Path,
) {
    log::info!("fetching an update");
    let result = fetch::fetch(addrs, key, newer_than, dir);
    let mut s = lock(&shared.updater.state);
    s.fetching = false;
    match result {
        Ok(package) => {
            log::info!(
                "fetched LANShare {} ({} bytes)",
                package.release.version,
                package.release.size
            );
            s.failed_at = None;
            s.ready = Some(package);
        }
        Err(e) => {
            log::warn!("couldn't fetch the update: {e}");
            s.failed_at = Some(Instant::now());
        }
    }
    drop(s);
    shared.notify();
}

/// Update now: once no transfer is running, check the installer once more
/// and start it. Windows asks for administrator approval; Setup then closes
/// LANShare, installs the new version and starts it.
pub fn install(shared: &Arc<Shared>) {
    let (package, key) = {
        let mut s = lock(&shared.updater.state);
        if !matches!(s.install, Install::Idle | Install::Failed(_)) {
            return;
        }
        let Some(package) = s.ready.clone() else {
            return;
        };
        s.install = Install::WaitingForTransfers;
        (package, s.trusted.as_ref().map(|(k, _)| *k))
    };
    shared.notify();
    let shared = shared.clone();
    let _ = thread::Builder::new()
        .name("install".into())
        .spawn(move || {
            while busy(&shared) {
                thread::sleep(Duration::from_millis(500));
            }
            set_install(&shared, Install::Starting);
            if !key.is_some_and(|k| package.is_genuine(&k)) {
                // Changed on this PC since it was checked: fetch it again.
                log::warn!("the update's installer has changed; fetching it again");
                if let Some(dir) = package.installer.parent() {
                    store::clear(dir);
                }
                let mut s = lock(&shared.updater.state);
                s.ready = None;
                s.install = Install::Idle;
                drop(s);
                shared.notify();
                return;
            }
            log::info!("starting Setup for LANShare {}", package.release.version);
            let next = match run_setup(&package.installer) {
                Ok(()) => Install::Started,
                Err(e) if e == "cancelled" => {
                    log::info!("the update wasn't allowed");
                    Install::Failed("Windows didn't allow the update. Try again.".into())
                }
                Err(e) => {
                    log::warn!("couldn't start Setup: {e}");
                    Install::Failed("The update couldn't start. Try again.".into())
                }
            };
            set_install(&shared, next);
        });
}

fn set_install(shared: &Shared, install: Install) {
    lock(&shared.updater.state).install = install;
    shared.notify();
}

/// Transfers moving data. Ones waiting for Accept/Decline don't count:
/// nobody can answer them behind the update screen.
fn busy(shared: &Shared) -> bool {
    lock(&shared.transfers).iter().any(|t| {
        matches!(
            t.status(),
            Status::Preparing | Status::Connecting | Status::Running
        )
    })
}

/// Start the installer silently as administrator, without waiting for it.
/// `/RELAUNCH=1` makes it start LANShare again when it is done.
fn run_setup(installer: &Path) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    const ERROR_CANCELLED: u32 = 1223;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let verb = wide("runas");
    let file = wide(&installer.display().to_string());
    let params = wide("/SILENT /SUPPRESSMSGBOXES /NORESTART /RELAUNCH=1");
    // SAFETY: an all-zero SHELLEXECUTEINFOW is valid (null pointers/handles);
    // the strings outlive the call, and no process handle is asked for.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(match GetLastError() {
                ERROR_CANCELLED => "cancelled".to_string(),
                code => format!("error {code}"),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_fetched_without_a_trusted_key() {
        let shared = Shared::new(crate::config::Config::default());
        noticed(&shared, "99.0.0", vec!["127.0.0.1:9".parse().unwrap()]);
        assert!(!lock(&shared.updater.state).fetching);
        assert_eq!(shared.updater.ready(), None);
    }

    #[test]
    fn only_newer_versions_are_fetched() {
        let shared = Shared::new(crate::config::Config::default());
        let dir = tempfile::tempdir().unwrap();
        shared.updater.trust(
            super::super::generate_key().verifying_key(),
            dir.path().into(),
        );
        // Nothing listens on the discard port: a fetch fails quickly.
        let addrs = vec!["127.0.0.1:9".parse().unwrap()];
        let tried = || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while lock(&shared.updater.state).fetching && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            lock(&shared.updater.state).failed_at
        };
        noticed(&shared, crate::VERSION, addrs.clone());
        noticed(&shared, "0.0.1", addrs.clone());
        noticed(&shared, "not a version", addrs.clone());
        assert_eq!(tried(), None);
        noticed(&shared, "99.0.0", addrs.clone());
        let failed = tried().expect("a newer version is fetched");
        // Not again straight after a failure.
        noticed(&shared, "99.0.0", addrs);
        assert_eq!(tried(), Some(failed));
        assert_eq!(shared.updater.ready(), None);
    }
}
