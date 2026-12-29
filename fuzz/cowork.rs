//! What a contact sends for a folder worked on together.
#![no_main]

use std::path::Path;

use libfuzzer_sys::fuzz_target;
use wireferry::cowork::wire::{self, In, Msg};
use wireferry::cowork::{ignore, paths};

fn check(path: &str) {
    let _ = ignore::is_ignored(path);
    if paths::check(path).is_err() {
        return;
    }
    let root = Path::new("shared");
    let native = paths::native(root, path);
    assert!(native.starts_with(root) && native != root);
    assert_eq!(paths::relative(root, &native).as_deref(), Some(path));
    // The name is one that a received file may have too, unchanged.
    if let Ok(parts) = wireferry::proto::safe_components(path) {
        assert_eq!(parts.join("/"), path);
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(path) = std::str::from_utf8(data) {
        check(path);
    }
    match wire::read(&mut &*data) {
        Ok(In::Control(Msg::State { entries, .. })) => {
            entries.iter().for_each(|entry| check(&entry.path));
        }
        Ok(In::Control(Msg::Change { path, .. } | Msg::Get { path, .. })) => check(&path),
        Ok(In::Data { bytes, .. }) => assert!(bytes.len() <= wire::DATA_CHUNK),
        _ => {}
    }
});
