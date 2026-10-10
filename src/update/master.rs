//! The update master: the PC that holds the secret update key, publishes
//! updates (Settings → Updates) and hands the latest one out.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ed25519_dalek::SigningKey;

use super::store::{self, Package};
use super::{Release, Version, master_key, parse_secret, version_info};
use crate::model::lock;
use crate::secure::{protect, unprotect};

/// Mixed into DPAPI, so other blobs can't be passed off as the update key.
const ENTROPY: &[u8] = b"LANShare update key";
/// What Inno Setup calls LANShare's installer (`VersionInfoDescription`).
const SETUP_DESCRIPTION: &str = "LANShare Setup";

/// This PC as the update master.
pub struct Master {
    key: SigningKey,
    /// The update handed out, once checked.
    offer: Mutex<Option<Package>>,
}

impl Master {
    /// A master that hands nothing out yet.
    pub fn new(key: SigningKey) -> Self {
        Self {
            key,
            offer: Mutex::new(None),
        }
    }

    /// The update key stored on this PC, if it is the one built into this
    /// LANShare: then this PC is the update master. It hands out the update
    /// published last, if that is still intact.
    pub fn load() -> Option<Self> {
        let builtin = master_key()?;
        let blob = fs::read(key_file()?).ok()?;
        let secret: [u8; 32] = unprotect(&blob, ENTROPY)?.try_into().ok()?;
        let key = SigningKey::from_bytes(&secret);
        if key.verifying_key() != builtin {
            return None;
        }
        let master = Self::new(key);
        match published() {
            Some(p) if p.is_genuine(&builtin) => *lock(&master.offer) = Some(p),
            Some(p) => log::warn!(
                "the published update (LANShare {}) has been changed; publish it again",
                p.release.version
            ),
            None => {}
        }
        Some(master)
    }

    /// Make this PC the update master with the secret key in `file` (as
    /// written by `update-key`). It is stored encrypted for this Windows user.
    pub fn import(file: &Path) -> Result<(), String> {
        let builtin = master_key().ok_or("This LANShare has no update key built in.")?;
        let text = fs::read_to_string(file)
            .map_err(|e| format!("Couldn't read {}: {e}", file.display()))?;
        let key = parse_secret(&text)
            .filter(|k| k.verifying_key() == builtin)
            .ok_or("That file isn't the update key for this LANShare.")?;
        let path = key_file().ok_or("Couldn't find the folder for LANShare's settings.")?;
        let saved = protect(&key.to_bytes(), ENTROPY).and_then(|blob| {
            fs::create_dir_all(path.parent()?).ok()?;
            fs::write(&path, blob).ok()
        });
        saved.ok_or_else(|| "Couldn't save the update key.".to_string())
    }

    /// The update handed out.
    pub fn offer(&self) -> Option<Package> {
        lock(&self.offer).clone()
    }

    /// Sign the installer at `installer` and hand it out from now on, in
    /// place of the update published before.
    pub fn publish(&self, installer: &Path) -> Result<Package, String> {
        let dir = super::dir().ok_or("Couldn't find the folder for updates.")?;
        let version = installer_version(installer)?;
        self.publish_in(&dir, installer, version)
    }

    /// [`Self::publish`] into `dir`, as `version` (tests use any folder).
    pub fn publish_in(
        &self,
        dir: &Path,
        installer: &Path,
        version: Version,
    ) -> Result<Package, String> {
        if let Some(current) = store::stored(dir)
            && version <= current.version()
        {
            return Err(format!(
                "LANShare {} is already published. Choose a newer installer.",
                current.version()
            ));
        }
        let failed = |e: std::io::Error| {
            log::warn!("publishing an update in {}: {e}", dir.display());
            format!("Couldn't publish LANShare {version}.")
        };
        fs::create_dir_all(dir).map_err(failed)?;
        let part = store::part_file(dir, &version.to_string());
        fs::copy(installer, &part).map_err(failed)?;
        // Signed as copied, so the signature is for exactly what is handed out.
        let release = Release::sign(&self.key, version, &part).map_err(failed)?;
        let package = store::store(dir, &release, &part).map_err(failed)?;
        log::info!(
            "published LANShare {} ({} bytes)",
            release.version,
            release.size
        );
        *lock(&self.offer) = Some(package.clone());
        Ok(package)
    }
}

/// The update this PC publishes, as stored (not checked).
pub fn published() -> Option<Package> {
    store::stored(&super::dir()?)
}

/// `%APPDATA%\lanshare\config\update-key[-profile].dat`.
fn key_file() -> Option<PathBuf> {
    crate::config::data_file("update-key", "dat")
}

/// The version of the LANShare installer at `path`.
fn installer_version(path: &Path) -> Result<Version, String> {
    let info = version_info::read(path)
        .filter(|i| i.description == SETUP_DESCRIPTION)
        .ok_or("That isn't a LANShare installer.")?;
    if info.version == Version([0; 4]) {
        return Err("That installer doesn't name its version. Build it again.".into());
    }
    Ok(info.version)
}

#[cfg(test)]
mod tests {
    use super::super::generate_key;
    use super::*;

    fn installer(dir: &Path, contents: &str) -> PathBuf {
        let path = dir.join(format!("{contents}.exe"));
        fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn publishing_hands_out_only_the_newest_signed_installer() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("update");
        let key = generate_key();
        let master = Master::new(key.clone());
        let v = |s| Version::parse(s).unwrap();
        assert_eq!(master.offer(), None);

        let first = installer(tmp.path(), "first");
        let published = master.publish_in(&dir, &first, v("0.1.5")).unwrap();
        let found = store::stored(&dir).unwrap();
        assert_eq!(found, published);
        assert_eq!(master.offer(), Some(published.clone()));
        assert_eq!(found.installer, dir.join("LANShare-Setup-0.1.5.exe"));
        assert!(found.is_genuine(&key.verifying_key()));

        // Not newer: refused, and the published update stays.
        let again = installer(tmp.path(), "again");
        let refused = master.publish_in(&dir, &again, v("0.1.5")).unwrap_err();
        assert_eq!(
            refused,
            "LANShare 0.1.5 is already published. Choose a newer installer."
        );
        assert!(master.publish_in(&dir, &again, v("0.1.4")).is_err());
        assert_eq!(store::stored(&dir).unwrap(), published);
        assert_eq!(master.offer(), Some(published));

        // Newer: replaces it, and the old installer is gone.
        let second = installer(tmp.path(), "second");
        let newer = master.publish_in(&dir, &second, v("0.1.6")).unwrap();
        let found = store::stored(&dir).unwrap();
        assert_eq!(found, newer);
        assert_eq!(master.offer(), Some(newer));
        assert_eq!(fs::read_to_string(&found.installer).unwrap(), "second");
        let mut files: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        files.sort();
        assert_eq!(files, ["LANShare-Setup-0.1.6.exe", "update.json"]);
    }

    #[test]
    fn only_a_lanshare_installer_with_a_version_can_be_published() {
        let tmp = tempfile::tempdir().unwrap();
        let plain = installer(tmp.path(), "plain");
        assert_eq!(
            installer_version(&plain).unwrap_err(),
            "That isn't a LANShare installer."
        );
        // A program, but not LANShare's installer.
        let kernel32 = Path::new(&std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("kernel32.dll");
        assert!(installer_version(&kernel32).is_err());
    }
}
