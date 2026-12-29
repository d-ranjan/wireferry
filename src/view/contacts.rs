//! The device list: which devices show, in what order, their unread counts,
//! and why sending to one is refused.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use crate::model::{Compat, Message, PendingContact, Shared, Transfer, lock};
use crate::secure::DeviceTrust;
use crate::send::Target;
use chrono::{DateTime, Local};

#[derive(Clone)]
pub struct Contact {
    pub uuid: String,
    pub name: String,
    pub online: bool,
    pub compat: Compat,
    pub trust: DeviceTrust,
    /// Even while its key is changed.
    pub in_contacts: bool,
    pub request: Option<PendingContact>,
    /// As it announces itself: "windows", "linux", "android".
    pub os: String,
    addrs: Vec<SocketAddr>,
    pub last: Option<Activity>,
    pub unread: usize,
}

impl Contact {
    /// The phone app.
    pub fn is_phone(&self) -> bool {
        self.os == "android"
    }

    /// WireFerry on Windows and Linux works on folders together; the phone
    /// app doesn't.
    pub fn has_shared_folders(&self) -> bool {
        matches!(self.os.as_str(), "windows" | "linux")
    }

    pub fn target(&self) -> Target {
        Target {
            uuid: self.uuid.clone(),
            name: self.name.clone(),
            addrs: self.addrs.clone(),
        }
    }

    pub fn cannot_send(&self) -> Option<String> {
        self.cannot_pair().or_else(|| {
            (self.trust == DeviceTrust::Changed)
                .then(|| format!("Confirm {} again before sending", self.name))
        })
    }

    /// For a contact request or confirming its key.
    pub fn cannot_pair(&self) -> Option<String> {
        if !self.online {
            return Some(format!("{} is offline", self.name));
        }
        match self.compat {
            Compat::Same => None,
            Compat::Older => Some(format!("{} needs a newer {}", self.name, crate::NAME)),
            Compat::Newer => Some(format!(
                "{} has a newer {}. Update this one to send.",
                self.name,
                crate::NAME
            )),
        }
    }
}

#[derive(Clone)]
pub enum Activity {
    Transfer(Arc<Transfer>),
    Message(Arc<Message>),
}

impl Activity {
    pub fn created(&self) -> DateTime<Local> {
        match self {
            Activity::Transfer(t) => t.created,
            Activity::Message(m) => m.created,
        }
    }
}

/// The most recent activity first, then the other devices, online first. An
/// offline device is listed only when there is a conversation with it, or
/// while its chat is the `open` one: it doesn't vanish under someone typing.
pub fn contacts(shared: &Shared, open: Option<&str>) -> Vec<Contact> {
    let timeout = shared.offline_after();
    let peers = lock(&shared.peers);
    let mut map: HashMap<String, Contact> = peers
        .values()
        .map(|p| {
            (
                p.uuid.clone(),
                Contact {
                    uuid: p.uuid.clone(),
                    name: p.name.clone(),
                    online: p.is_online(timeout),
                    compat: p.compat(),
                    trust: shared.trust.state(&p.uuid),
                    in_contacts: false,
                    request: None,
                    os: p.os.clone(),
                    addrs: p.addrs.clone(),
                    last: None,
                    unread: 0,
                },
            )
        })
        .collect();
    drop(peers);
    let requests = lock(&shared.contact_requests).clone();
    for c in map.values_mut() {
        c.in_contacts = shared.trust.in_contacts(&c.uuid);
        c.request = requests.get(&c.uuid).cloned();
    }
    let mut note = |uuid: &str, activity: Activity, unread: bool| {
        if let Some(c) = map.get_mut(uuid) {
            if c.last
                .as_ref()
                .is_none_or(|l| l.created() <= activity.created())
            {
                c.last = Some(activity);
            }
            c.unread += unread as usize;
        }
    };
    for t in lock(&shared.transfers).iter() {
        note(&t.peer_uuid, Activity::Transfer(t.clone()), !t.is_seen());
    }
    for m in lock(&shared.messages).iter() {
        note(&m.peer_uuid, Activity::Message(m.clone()), !m.is_seen());
    }
    // Unread items still only in the history database.
    for (uuid, n) in lock(&shared.unread_stored).iter() {
        if let Some(c) = map.get_mut(uuid) {
            c.unread += n;
        }
    }
    let mut list: Vec<Contact> = map
        .into_values()
        .filter(|c| c.online || c.last.is_some() || open == Some(c.uuid.as_str()))
        .collect();
    list.sort_by(|a, b| {
        let ta = a.last.as_ref().map(|t| t.created());
        let tb = b.last.as_ref().map(|t| t.created());
        tb.cmp(&ta)
            .then_with(|| b.online.cmp(&a.online))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::time::{Duration, Instant};

    use crate::config::Config;
    use crate::model::{Direction, Message, Peer, Shared, lock};

    use super::*;

    fn shared() -> Arc<Shared> {
        let shared = Shared::new(Config::default());
        let addr = vec![SocketAddr::from(([192, 168, 1, 2], 41818))];
        for (uuid, name) in [
            ("a", "Alpha"),
            ("b", "Bravo"),
            ("c", "charlie"),
            ("gone", "Gone"),
        ] {
            shared.upsert_peer(uuid, name, "windows", addr.clone());
        }
        let long_ago = Instant::now() - Duration::from_secs(3600);
        lock(&shared.peers).get_mut("gone").unwrap().last_seen = Some(long_ago);
        shared
    }

    fn say(shared: &Shared, peer: &str, dir: Direction) {
        let id = format!("{peer}-{}", lock(&shared.messages).len());
        shared.add_message(Message::new(id, peer.into(), dir, "hi".into()));
    }

    fn names(list: &[Contact]) -> Vec<&str> {
        list.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn latest_activity_first_then_online_devices_by_name() {
        let shared = shared();
        say(&shared, "b", Direction::Outgoing);
        std::thread::sleep(Duration::from_millis(5));
        say(&shared, "c", Direction::Outgoing);
        assert_eq!(
            names(&contacts(&shared, None)),
            ["charlie", "Bravo", "Alpha"]
        );
    }

    #[test]
    fn an_offline_device_without_a_conversation_is_listed_only_while_open() {
        let shared = shared();
        // "gone" announced itself earlier in this run, then went quiet.
        assert!(!names(&contacts(&shared, None)).contains(&"Gone"));
        assert!(!names(&contacts(&shared, Some("a"))).contains(&"Gone"));
        let list = contacts(&shared, Some("gone"));
        // Offline devices come after the online ones.
        let gone = list.last().unwrap();
        assert_eq!((gone.name.as_str(), gone.online), ("Gone", false));

        // Back online, it is listed again.
        shared.upsert_peer("gone", "Gone", "windows", Vec::new());
        assert!(names(&contacts(&shared, None)).contains(&"Gone"));
    }

    #[test]
    fn an_offline_device_stays_listed_until_its_conversation_is_cleared() {
        let shared = shared();
        say(&shared, "gone", Direction::Incoming);
        assert!(names(&contacts(&shared, None)).contains(&"Gone"));
        lock(&shared.messages).clear();
        assert!(!names(&contacts(&shared, None)).contains(&"Gone"));
    }

    #[test]
    fn remembered_devices_are_listed_only_with_a_conversation() {
        let shared = shared();
        // A device known only from history (not seen in this run).
        lock(&shared.peers).insert(
            "old".into(),
            Peer {
                uuid: "old".into(),
                name: "Old PC".into(),
                os: "windows".into(),
                addrs: Vec::new(),
                last_seen: None,
                protocol: None,
                version: None,
            },
        );
        assert!(!names(&contacts(&shared, None)).contains(&"Old PC"));
        say(&shared, "old", Direction::Incoming);
        assert!(names(&contacts(&shared, None)).contains(&"Old PC"));
    }

    #[test]
    fn phones_are_told_apart_by_their_announcement() {
        let shared = shared();
        let addr: SocketAddr = "192.168.1.9:41818".parse().unwrap();
        shared.upsert_peer("pc", "Ana's PC", "windows", vec![addr]);
        shared.upsert_peer("phone", "Ana's phone", "android", vec![addr]);
        let list = contacts(&shared, None);
        let phone = |uuid: &str| list.iter().find(|c| c.uuid == uuid).unwrap().is_phone();
        assert!(!phone("pc"));
        assert!(phone("phone"));
    }

    #[test]
    fn unread_counts_include_items_still_in_the_database() {
        let shared = shared();
        say(&shared, "a", Direction::Incoming);
        say(&shared, "a", Direction::Incoming);
        say(&shared, "a", Direction::Outgoing);
        lock(&shared.unread_stored).insert("a".into(), 3);
        let list = contacts(&shared, None);
        assert_eq!(list.iter().find(|c| c.uuid == "a").unwrap().unread, 5);
        shared.mark_conversation_seen("a");
        let list = contacts(&shared, None);
        assert_eq!(list.iter().find(|c| c.uuid == "a").unwrap().unread, 0);
    }
}
