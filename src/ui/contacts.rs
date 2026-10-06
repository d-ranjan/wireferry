//! The device list as data: who is there, their latest activity and unread count.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use chrono::{DateTime, Local};
use lanshare::model::{Message, Transfer, lock};
use lanshare::send::Target;

use super::App;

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

impl App {
    pub(super) fn contacts(&self) -> Vec<Contact> {
        let timeout = self.shared.offline_after();
        let mut map: HashMap<String, Contact> = lock(&self.shared.peers)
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
        for t in lock(&self.shared.transfers).iter() {
            note(&t.peer_uuid, Activity::Transfer(t.clone()), !t.is_seen());
        }
        for m in lock(&self.shared.messages).iter() {
            note(&m.peer_uuid, Activity::Message(m.clone()), !m.is_seen());
        }
        // Unread items still only in the history database.
        for (uuid, n) in lock(&self.shared.unread_stored).iter() {
            if let Some(c) = map.get_mut(uuid) {
                c.unread += n;
            }
        }
        // Like a chat app: most recent activity first, then everyone else online.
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
}
