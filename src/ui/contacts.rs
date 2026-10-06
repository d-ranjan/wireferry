//! The device list as data: who is there, their latest activity and unread count.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use chrono::{DateTime, Local};
use lanshare::model::{Message, Shared, Transfer, lock};
use lanshare::send::Target;

/// A row in the device list: a discovered peer and its latest activity.
#[derive(Clone)]
pub struct Contact {
    pub uuid: String,
    pub name: String,
    pub online: bool,
    addrs: Vec<SocketAddr>,
    pub last: Option<Activity>,
    pub unread: usize,
}

impl Contact {
    pub fn target(&self) -> Target {
        Target {
            uuid: self.uuid.clone(),
            name: self.name.clone(),
            addrs: self.addrs.clone(),
        }
    }
}

/// One entry of a conversation: a transfer or a text message.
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

/// Everyone to list, like a chat app: the most recent activity first, then
/// the other devices that are online. Offline devices are listed only when
/// there is history with them.
pub fn contacts(shared: &Shared) -> Vec<Contact> {
    let timeout = shared.offline_after();
    let mut map: HashMap<String, Contact> = lock(&shared.peers)
        .values()
        .map(|p| {
            (
                p.uuid.clone(),
                Contact {
                    uuid: p.uuid.clone(),
                    name: p.name.clone(),
                    online: p.is_online(timeout),
                    addrs: p.addrs.clone(),
                    last: None,
                    unread: 0,
                },
            )
        })
        .collect();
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
        .filter(|c| c.online || c.last.is_some())
        .collect();
    list.sort_by(|a, b| {
        let ta = a.last.as_ref().map(|t| t.created());
        let tb = b.last.as_ref().map(|t| t.created());
        tb.cmp(&ta)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::time::{Duration, Instant};

    use lanshare::config::Config;
    use lanshare::model::{Direction, Message, Shared, lock};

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
        assert_eq!(names(&contacts(&shared)), ["charlie", "Bravo", "Alpha"]);
    }

    #[test]
    fn offline_devices_are_listed_only_with_history() {
        let shared = shared();
        assert!(!names(&contacts(&shared)).contains(&"Gone"));
        say(&shared, "gone", Direction::Outgoing);
        let list = contacts(&shared);
        let gone = list.iter().find(|c| c.uuid == "gone").unwrap();
        assert!(!gone.online);
    }

    #[test]
    fn unread_counts_include_items_still_in_the_database() {
        let shared = shared();
        say(&shared, "a", Direction::Incoming);
        say(&shared, "a", Direction::Incoming);
        say(&shared, "a", Direction::Outgoing);
        lock(&shared.unread_stored).insert("a".into(), 3);
        let list = contacts(&shared);
        assert_eq!(list.iter().find(|c| c.uuid == "a").unwrap().unread, 5);
        shared.mark_conversation_seen("a");
        let list = contacts(&shared);
        assert_eq!(list.iter().find(|c| c.uuid == "a").unwrap().unread, 0);
    }
}
