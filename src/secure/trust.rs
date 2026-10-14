//! See `docs/security.md#remembering-devices` and `#contacts`.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::Key;
use crate::model::lock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceTrust {
    Unknown,
    /// On first contact.
    Remembered,
    /// With the remembered key.
    Contact,
    /// It showed another key. It may still be a contact, but nothing is
    /// exchanged until the key is confirmed.
    Changed,
}

#[derive(Clone, Serialize, Deserialize)]
struct Known {
    key: Key,
    /// Devices verified before contacts existed become contacts.
    #[serde(default, alias = "verified")]
    contact: bool,
    /// A contact's last addresses, so that two hidden contacts find each
    /// other again after a restart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ips: Vec<IpAddr>,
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

    /// From `devices[-profile].json` next to the config.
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

    /// A refused key makes the device [`DeviceTrust::Changed`].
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
                        contact: false,
                        ips: Vec::new(),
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
            Some(k) if k.contact => DeviceTrust::Contact,
            Some(_) => DeviceTrust::Remembered,
        }
    }

    /// Confirmed with a number: replaces a changed key. Whether it is a
    /// contact stays as it was.
    pub fn confirm(&self, uuid: &str, key: &Key) {
        let mut known = lock(&self.known);
        let (contact, ips) = known
            .get(uuid)
            .map_or((false, Vec::new()), |k| (k.contact, k.ips.clone()));
        known.insert(
            uuid.to_string(),
            Known {
                key: *key,
                contact,
                ips,
            },
        );
        self.save(&known);
        drop(known);
        lock(&self.changed).remove(uuid);
        log::info!("the key of device {uuid} was confirmed");
    }

    /// Nothing changes if `key` isn't its remembered key.
    pub fn add_contact(&self, uuid: &str, key: &Key) -> bool {
        let mut known = lock(&self.known);
        let known_key = known.get(uuid).map(|k| k.key);
        if known_key.is_some_and(|k| k != *key) {
            return false;
        }
        let ips = known.get(uuid).map(|k| k.ips.clone()).unwrap_or_default();
        known.insert(
            uuid.to_string(),
            Known {
                key: *key,
                contact: true,
                ips,
            },
        );
        self.save(&known);
        log::info!("device {uuid} is a contact now");
        true
    }

    /// Its key stays remembered.
    pub fn remove_contact(&self, uuid: &str) {
        let mut known = lock(&self.known);
        if let Some(k) = known.get_mut(uuid).filter(|k| k.contact) {
            k.contact = false;
            self.save(&known);
            log::info!("device {uuid} is no longer a contact");
        }
    }

    /// Saved only when they changed.
    pub fn note_ips(&self, uuid: &str, ips: &[IpAddr]) {
        let mut known = lock(&self.known);
        if let Some(k) = known.get_mut(uuid).filter(|k| k.contact && k.ips != ips) {
            k.ips = ips.to_vec();
            self.save(&known);
        }
    }

    pub fn contact_ips(&self) -> Vec<IpAddr> {
        lock(&self.known)
            .values()
            .filter(|k| k.contact)
            .flat_map(|k| k.ips.iter().copied())
            .collect()
    }

    /// Even while its key is changed.
    pub fn in_contacts(&self, uuid: &str) -> bool {
        lock(&self.known).get(uuid).is_some_and(|k| k.contact)
    }

    /// And its key hasn't changed.
    pub fn is_contact(&self, uuid: &str) -> bool {
        self.state(uuid) == DeviceTrust::Contact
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
        assert_eq!(trust.state("ana"), DeviceTrust::Remembered);
        assert!(trust.check("ana", &k2));
        assert!(!trust.check("ana", &k1));
    }

    #[test]
    fn contacts_are_added_for_their_key_and_removed_without_forgetting_it() {
        let trust = Trust::in_memory();
        let (k1, k2) = (Identity::generate().public, Identity::generate().public);
        assert!(trust.add_contact("ana", &k1));
        assert!(trust.is_contact("ana"));
        // Another key can't become this device's contact.
        assert!(!trust.add_contact("ana", &k2));

        // A changed key suspends the contact until it is confirmed.
        assert!(!trust.check("ana", &k2));
        assert_eq!(trust.state("ana"), DeviceTrust::Changed);
        assert!(!trust.is_contact("ana"));
        trust.confirm("ana", &k2);
        assert!(trust.is_contact("ana"));

        trust.remove_contact("ana");
        assert_eq!(trust.state("ana"), DeviceTrust::Remembered);
        assert!(trust.check("ana", &k2));
    }

    #[test]
    fn verified_devices_from_before_contacts_are_contacts() {
        let key = Identity::generate().public;
        let json = format!(r#"{{"ana": {{"key": "{key}", "verified": true}}}}"#);
        let known: HashMap<String, Known> = serde_json::from_str(&json).unwrap();
        assert!(known["ana"].contact);
        let saved = serde_json::to_string(&known).unwrap();
        assert!(saved.contains(r#""contact":true"#), "{saved}");
        assert!(!saved.contains("ips"), "no addresses yet: {saved}");
    }

    #[test]
    fn only_contacts_addresses_are_remembered() {
        let trust = Trust::in_memory();
        let (k1, k2) = (Identity::generate().public, Identity::generate().public);
        let ip: IpAddr = "192.168.1.7".parse().unwrap();
        assert!(trust.check("stranger", &k1));
        trust.note_ips("stranger", &[ip]);
        assert!(trust.contact_ips().is_empty());
        trust.add_contact("ana", &k2);
        trust.note_ips("ana", &[ip]);
        assert_eq!(trust.contact_ips(), [ip]);
        // Confirming a changed key keeps them.
        trust.confirm("ana", &k1);
        assert_eq!(trust.contact_ips(), [ip]);
        trust.remove_contact("ana");
        assert!(trust.contact_ips().is_empty());
    }
}
