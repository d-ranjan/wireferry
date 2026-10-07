//! The keys of devices this PC has talked to.
//!
//! The first key a device shows is remembered. Later a different key for the
//! same device is refused until the two people check the pairing code
//! together, which also marks the device as verified.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::Key;
use crate::model::lock;

/// What this PC knows about a device's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceTrust {
    /// Never talked to it.
    Unknown,
    /// Its key was remembered on first contact.
    Remembered,
    /// The pairing code was checked with it.
    Verified,
    /// It showed a different key than the remembered one.
    Changed,
}

#[derive(Clone, Serialize, Deserialize)]
struct Known {
    key: Key,
    #[serde(default)]
    verified: bool,
}

pub struct Trust {
    /// Where the keys are stored; `None` keeps them in memory (tests).
    path: Option<PathBuf>,
    known: Mutex<HashMap<String, Known>>,
    /// Devices that showed another key during this run.
    changed: Mutex<HashSet<String>>,
}

impl Trust {
    pub fn in_memory() -> Self {
        Self {
            path: None,
            known: Mutex::new(HashMap::new()),
            changed: Mutex::new(HashSet::new()),
        }
    }

    /// The keys stored in `%APPDATA%\lanshare\config\devices[-profile].json`.
    pub fn load() -> Self {
        let path = crate::config::data_file("devices", "json");
        let known = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            known: Mutex::new(known),
            changed: Mutex::new(HashSet::new()),
        }
    }

    /// Whether `key` may speak for the device `uuid`. The first key a device
    /// shows is remembered; a different one later is refused (and the device
    /// is reported as [`DeviceTrust::Changed`]).
    pub fn check(&self, uuid: &str, key: &Key) -> bool {
        let mut known = lock(&self.known);
        match known.get(uuid) {
            Some(k) if k.key == *key => {
                drop(known);
                lock(&self.changed).remove(uuid);
                true
            }
            Some(_) => {
                drop(known);
                if lock(&self.changed).insert(uuid.to_string()) {
                    log::warn!("device {uuid} showed a different key than before; refused");
                }
                false
            }
            None => {
                known.insert(
                    uuid.to_string(),
                    Known {
                        key: *key,
                        verified: false,
                    },
                );
                self.save(&known);
                log::info!("remembered the key of device {uuid}");
                true
            }
        }
    }

    pub fn state(&self, uuid: &str) -> DeviceTrust {
        if lock(&self.changed).contains(uuid) {
            return DeviceTrust::Changed;
        }
        match lock(&self.known).get(uuid) {
            None => DeviceTrust::Unknown,
            Some(k) if k.verified => DeviceTrust::Verified,
            Some(_) => DeviceTrust::Remembered,
        }
    }

    /// The people checked the pairing code: `key` is `uuid`'s key.
    pub fn confirm(&self, uuid: &str, key: &Key) {
        let mut known = lock(&self.known);
        known.insert(
            uuid.to_string(),
            Known {
                key: *key,
                verified: true,
            },
        );
        self.save(&known);
        drop(known);
        lock(&self.changed).remove(uuid);
        log::info!("pairing code checked with device {uuid}");
    }

    fn save(&self, known: &HashMap<String, Known>) {
        let Some(path) = &self.path else { return };
        let Ok(bytes) = serde_json::to_vec_pretty(known) else {
            return;
        };
        // Write a copy, then swap it in, so a crash never leaves half a file.
        let tmp = path.with_extension("json.tmp");
        let saved = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&tmp, bytes))
            .and_then(|()| std::fs::rename(&tmp, path));
        if let Err(e) = saved {
            log::warn!("couldn't save device keys to {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secure::Identity;

    #[test]
    fn first_key_is_remembered_and_a_different_one_refused_until_confirmed() {
        let trust = Trust::in_memory();
        let (k1, k2) = (Identity::generate().public, Identity::generate().public);
        assert_eq!(trust.state("ana"), DeviceTrust::Unknown);
        assert!(trust.check("ana", &k1));
        assert_eq!(trust.state("ana"), DeviceTrust::Remembered);
        assert!(trust.check("ana", &k1));

        assert!(!trust.check("ana", &k2));
        assert_eq!(trust.state("ana"), DeviceTrust::Changed);
        // The old key still works, and clears the warning.
        assert!(trust.check("ana", &k1));
        assert_eq!(trust.state("ana"), DeviceTrust::Remembered);

        assert!(!trust.check("ana", &k2));
        trust.confirm("ana", &k2);
        assert_eq!(trust.state("ana"), DeviceTrust::Verified);
        assert!(trust.check("ana", &k2));
        assert!(!trust.check("ana", &k1));
    }
}
