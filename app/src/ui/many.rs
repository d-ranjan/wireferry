//! Send to many as data: who is ticked and what goes to them. See
//! docs/using.md#sending-to-many.

use std::collections::HashSet;
use std::path::PathBuf;

use lanshare::model::Compat;
use lanshare::secure::DeviceTrust;

use super::contacts::Contact;

/// The open dialog: who is ticked, and what goes to them.
#[derive(Default)]
pub struct SendToMany {
    /// Ticked devices (ids). A device that can't be sent to any more stays
    /// in here but isn't sent to.
    pub picked: HashSet<String>,
    pub text: String,
    /// Files and folders to send, in the order they were added.
    pub paths: Vec<PathBuf>,
    /// The search field above the list.
    pub filter: String,
    /// The devices that can't be sent to are shown, not folded away.
    pub unfolded: bool,
}

impl SendToMany {
    /// The ticked devices that can be sent to right now, in list order.
    pub fn targets<'a>(&self, contacts: &'a [Contact]) -> Vec<&'a Contact> {
        choices(contacts)
            .into_iter()
            .filter(|c| c.unavailable.is_none() && self.picked.contains(&c.contact.uuid))
            .map(|c| c.contact)
            .collect()
    }

    /// Whether Send does something: someone to send to, and something to send.
    pub fn can_send(&self, contacts: &[Contact]) -> bool {
        !self.targets(contacts).is_empty() && self.has_content()
    }

    fn has_content(&self) -> bool {
        !self.text.trim().is_empty() || !self.paths.is_empty()
    }

    /// Adds files or folders, each once.
    pub fn add_paths(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            if !self.paths.contains(&p) {
                self.paths.push(p);
            }
        }
    }
}

/// A device in the dialog's list.
pub struct Choice<'a> {
    pub contact: &'a Contact,
    /// Why it can't be ticked, if it can't.
    pub unavailable: Option<&'static str>,
}

/// The dialog's list: contacts first, then everyone else; in each group the
/// devices that can be sent to come first, otherwise in the device list's order.
pub fn choices(contacts: &[Contact]) -> Vec<Choice<'_>> {
    let mut list: Vec<Choice> = contacts
        .iter()
        .map(|c| Choice {
            contact: c,
            unavailable: unavailable(c),
        })
        .collect();
    list.sort_by_key(|c| (!c.contact.in_contacts, c.unavailable.is_some()));
    list
}

/// What the list shows: the devices whose name matches `filter`, and how
/// many that can't be sent to are folded into one row at the end. They are
/// folded unless `unfolded`, and never while searching, so a device found by
/// name always shows why it can't be ticked.
pub fn shown<'l, 'a>(
    list: &'l [Choice<'a>],
    filter: &str,
    unfolded: bool,
) -> (Vec<&'l Choice<'a>>, usize) {
    let filter = filter.trim().to_lowercase();
    let matching = list
        .iter()
        .filter(|c| filter.is_empty() || c.contact.name.to_lowercase().contains(&filter));
    if unfolded || !filter.is_empty() {
        return (matching.collect(), 0);
    }
    let (rows, folded): (Vec<&Choice>, Vec<&Choice>) =
        matching.partition(|c| c.unavailable.is_none());
    (rows, folded.len())
}

/// Short form of [`Contact::cannot_send`], for a row of the list.
fn unavailable(c: &Contact) -> Option<&'static str> {
    if !c.online {
        return Some("Offline");
    }
    match c.compat {
        Compat::Older => Some("Has an older LANShare"),
        Compat::Newer => Some("Has a newer LANShare"),
        Compat::Same if c.trust == DeviceTrust::Changed => Some("Needs confirming"),
        Compat::Same => None,
    }
}

/// What the toast says once it is sent.
pub fn sending_text(devices: usize) -> String {
    match devices {
        1 => "Sending to 1 device".into(),
        n => format!("Sending to {n} devices"),
    }
}
