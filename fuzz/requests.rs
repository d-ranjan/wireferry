//! The start of a connection, then a request of any kind: a transfer's list of
//! files, a message, a change, a contact request...
#![no_main]

use libfuzzer_sys::fuzz_target;
use wireferry::proto::{self, ChunkCursor, Request, Resume};

fuzz_target!(|data: &[u8]| {
    let _ = proto::read_prefix(&mut &*data);
    let _ = proto::read_reply(&mut &*data);
    let _ = proto::read_position(&mut &*data);

    let Ok(Request::Transfer(header)) = proto::read_request(&mut &*data) else {
        return;
    };
    let _ = header.total();
    let _ = proto::manifest_hash(&header.items);
    let Ok(paths) = proto::validate(&header) else {
        return;
    };
    assert_eq!(paths.len(), header.items.len());
    let start = header.resume.unwrap_or(Resume { item: 0, offset: 0 });
    assert!(proto::bytes_before(&header.items, start) <= header.total());
    // Every chunk stays inside its file.
    for frame in ChunkCursor::starting_at(&header.items, proto::CHUNK, start).take(1000) {
        let item = &header.items[frame.item as usize];
        assert!(!item.dir && frame.len > 0);
        assert!(frame.offset + u64::from(frame.len) <= item.size);
    }
});
