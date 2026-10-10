//! An update kept in a folder: the installer, `LANShare-Setup-<version>.exe`,
//! and its signed description, `update.json`. The master keeps the update it
//! hands out like this, and every other PC the one it fetched.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ed25519_dalek::VerifyingKey;

use super::{Release, Version};

const DESCRIPTION: &str = "update.json";

/// An installer and its description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub release: Release,
    pub installer: PathBuf,
}

impl Package {
    /// The version, if the description names one (checked when read).
    pub fn version(&self) -> Version {
        self.release.version().unwrap_or(Version([0; 4]))
    }

    /// Whether the master signed this and the installer is unchanged.
    pub fn is_genuine(&self, key: &VerifyingKey) -> bool {
        self.release.is_signed_by(key) && self.release.describes(&self.installer)
    }
}

/// The update kept in `dir`, as stored (not checked).
pub fn stored(dir: &Path) -> Option<Package> {
    let json = fs::read(dir.join(DESCRIPTION)).ok()?;
    let release: Release = serde_json::from_slice(&json).ok()?;
    release.version()?;
    let installer = dir.join(installer_name(&release.version));
    Some(Package { release, installer })
}

/// Keep `part` (in `dir`) as the installer of `release`, in place of the
/// update kept there before.
pub fn store(dir: &Path, release: &Release, part: &Path) -> io::Result<Package> {
    let name = installer_name(&release.version);
    let installer = dir.join(&name);
    fs::rename(part, &installer)?;
    let json = serde_json::to_vec_pretty(release).expect("a release is plain data");
    let tmp = dir.join(format!("{DESCRIPTION}.tmp"));
    fs::write(&tmp, json)?;
    fs::rename(&tmp, dir.join(DESCRIPTION))?;
    // Only this update stays.
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let file = entry.file_name();
        if file != name.as_str() && file != DESCRIPTION {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(Package {
        release: release.clone(),
        installer,
    })
}

/// Where a new installer for `version` is written before [`store`].
pub fn part_file(dir: &Path, version: &str) -> PathBuf {
    dir.join(format!("{}.part", installer_name(version)))
}

/// Remove everything kept in `dir`.
pub fn clear(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let _ = fs::remove_file(entry.path());
    }
}

fn installer_name(version: &str) -> String {
    format!("LANShare-Setup-{version}.exe")
}
