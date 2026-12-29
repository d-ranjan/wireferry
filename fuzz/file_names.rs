//! The path of a received file: whatever it is, it must stay inside the
//! download folder and be a name every system takes.
#![no_main]

use std::path::{Component, Path};

use libfuzzer_sys::fuzz_target;
use wireferry::proto;

fuzz_target!(|path: &str| {
    let Ok(parts) = proto::safe_components(path) else {
        return;
    };
    assert!(!parts.is_empty());
    for part in &parts {
        let mut components = Path::new(part).components();
        assert!(matches!(components.next(), Some(Component::Normal(_))));
        assert!(components.next().is_none());
        assert!(!part.contains(['/', '\\', ':']) && !part.contains(char::is_control));
        assert!(!part.ends_with(['.', ' ']));
        assert!(!proto::is_reserved(part));
    }
    // A name that was made safe stays as it is. (A reserved name gets a `_` in
    // front, which can take one at the length limit over it.)
    if path.len() < 2048 && parts.iter().all(|part| part.len() < 255) {
        assert_eq!(proto::safe_components(&parts.join("/")).as_ref(), Ok(&parts));
    }
});
