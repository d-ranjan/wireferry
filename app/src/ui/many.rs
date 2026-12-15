//! See `docs/using.md#sending-to-many`.

use std::collections::HashSet;
use std::path::PathBuf;

use wireferry::model::Compat;
use wireferry::secure::DeviceTrust;
use wireferry::view::contacts::Contact;

#[derive(Default)]
pub struct SendToMany {
    /// A device that can't be sent to any more stays in here but isn't sent to.
    pub picked: HashSet<String>,
    pub text: String,
    /// In the order they were added.
    pub paths: Vec<PathBuf>,
    pub filter: String,
    /// The devices that can't be sent to are shown, not folded away.
    pub unfolded: bool,
}

impl SendToMany {
    /// Those that can be sent to right now, in list order.
    pub fn targets<'a>(&self, contacts: &'a [Contact]) -> Vec<&'a Contact> {
        choices(contacts)
            .into_iter()
            .filter(|c| c.unavailable.is_none() && self.picked.contains(&c.contact.uuid))
            .map(|c| c.contact)
            .collect()
    }

    pub fn can_send(&self, contacts: &[Contact]) -> bool {
        !self.targets(contacts).is_empty() && self.has_content()
    }

    fn has_content(&self) -> bool {
        !self.text.trim().is_empty() || !self.paths.is_empty()
    }

    /// Each once.
    pub fn add_paths(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            if !self.paths.contains(&p) {
                self.paths.push(p);
            }
        }
    }
}

pub struct Choice<'a> {
    pub contact: &'a Contact,
    pub unavailable: Option<String>,
}

/// Contacts first; in each group those that can be sent to first, otherwise
/// in the device list's order.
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

/// The devices matching `filter`, and how many that can't be sent to are
/// folded into one row at the end: unless `unfolded`, and never while
/// searching, so a device found by name always shows why it can't be ticked.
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

/// Short form of [`Contact::cannot_send`].
fn unavailable(c: &Contact) -> Option<String> {
    if !c.online {
        return Some("Offline".into());
    }
    match c.compat {
        Compat::Older => Some(format!("Has an older {}", wireferry::NAME)),
        Compat::Newer => Some(format!("Has a newer {}", wireferry::NAME)),
        Compat::Same if c.trust == DeviceTrust::Changed => Some("Needs confirming".into()),
        Compat::Same => None,
    }
}

pub fn sending_text(devices: usize) -> String {
    match devices {
        1 => "Sending to 1 device".into(),
        n => format!("Sending to {n} devices"),
    }
}
