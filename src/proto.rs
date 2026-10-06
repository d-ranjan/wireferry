//! Wire protocol.
//!
//! A transfer uses `streams` parallel TCP connections. Each connection:
//!
//! ```text
//! sender -> "LSH1" | u32 header length | JSON Header      (full manifest)
//! sender <- reply                                          (accept / reject)
//! sender -> frame*  where frame = u32 item | u64 offset | u32 len | len bytes
//! sender -> u32::MAX item (end marker, offset/len zero)
//! sender <- reply                                          (stream stored)
//! ```
//!
//! All integers are little endian. Files are cut into chunks that the streams
//! pull from a shared queue, so a slow connection never holds the others back
//! and even a single huge file is spread across every stream. The receiver
//! writes each chunk at its offset.

use std::collections::HashSet;
use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

pub const MAGIC: [u8; 4] = *b"LSH1";
/// A text message instead of a transfer (same port, same reply format).
pub const MSG_MAGIC: [u8; 4] = *b"LSM1";
/// Longest text message, in bytes of UTF-8.
pub const MAX_TEXT: usize = 64 * 1024;
/// Upper bound for the JSON header (protects against memory exhaustion).
pub const MAX_HEADER: usize = 64 << 20;
pub const MAX_ITEMS: usize = 2_000_000;
pub const MAX_STREAMS: u32 = 16;
/// Chunk size the sender uses.
pub const CHUNK: u64 = 4 << 20;
/// Largest chunk a receiver accepts.
pub const MAX_CHUNK: u32 = 16 << 20;
/// Below this total size a single stream is used.
pub const MULTI_STREAM_THRESHOLD: u64 = 16 << 20;
pub const FRAME_LEN: usize = 16;
pub const END_ITEM: u32 = u32::MAX;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Relative path using `/` separators, e.g. `photos/2024/a.jpg`.
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub dir: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Header {
    pub transfer_id: String,
    pub sender_uuid: String,
    pub sender_name: String,
    #[serde(default)]
    pub sender_os: String,
    /// Port the sender listens on, so the receiver can reply-send later.
    pub sender_port: u16,
    pub stream: u32,
    pub streams: u32,
    pub items: Vec<Item>,
}

impl Header {
    pub fn total(&self) -> u64 {
        self.items
            .iter()
            .filter(|i| !i.dir)
            .map(|i| i.size)
            .fold(0, u64::saturating_add)
    }
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

pub fn write_header(w: &mut impl Write, header: &Header) -> io::Result<()> {
    let json = serde_json::to_vec(header)?;
    let mut buf = Vec::with_capacity(8 + json.len());
    buf.extend_from_slice(&MAGIC);
    buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
    buf.extend_from_slice(&json);
    w.write_all(&buf)
}

pub fn read_header(r: &mut impl Read) -> io::Result<Header> {
    match read_request(r)? {
        Request::Transfer(h) => Ok(h),
        Request::Message(_) => Err(invalid("expected a transfer")),
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TextMessage {
    /// Stable across retries, so a resent message isn't shown twice.
    pub id: String,
    pub sender_uuid: String,
    pub sender_name: String,
    #[serde(default)]
    pub sender_os: String,
    pub sender_port: u16,
    pub text: String,
}

/// What a connection opens with.
pub enum Request {
    Transfer(Header),
    Message(TextMessage),
}

pub fn read_request(r: &mut impl Read) -> io::Result<Request> {
    let mut pre = [0u8; 8];
    r.read_exact(&mut pre)?;
    let magic: [u8; 4] = pre[..4].try_into().unwrap();
    let len = u32::from_le_bytes(pre[4..8].try_into().unwrap()) as usize;
    let limit = match magic {
        MAGIC => MAX_HEADER,
        // JSON escaping can make the text up to six times longer.
        MSG_MAGIC => MAX_TEXT * 6 + 4096,
        _ => return Err(invalid("not a LANShare peer")),
    };
    if len > limit {
        return Err(invalid("request too large"));
    }
    let mut json = vec![0u8; len];
    r.read_exact(&mut json)?;
    let bad = |e: serde_json::Error| invalid(format!("bad request: {e}"));
    if magic == MAGIC {
        serde_json::from_slice(&json)
            .map(Request::Transfer)
            .map_err(bad)
    } else {
        serde_json::from_slice(&json)
            .map(Request::Message)
            .map_err(bad)
    }
}

pub fn write_message(w: &mut impl Write, message: &TextMessage) -> io::Result<()> {
    let json = serde_json::to_vec(message)?;
    let mut buf = Vec::with_capacity(8 + json.len());
    buf.extend_from_slice(&MSG_MAGIC);
    buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
    buf.extend_from_slice(&json);
    w.write_all(&buf)
}

/// Reply: `0` = ok, `1 | u16 len | utf8 message` = error.
pub fn write_reply(w: &mut impl Write, result: Result<(), &str>) -> io::Result<()> {
    match result {
        Ok(()) => w.write_all(&[0]),
        Err(msg) => {
            let msg = &msg.as_bytes()[..msg.len().min(u16::MAX as usize)];
            let mut buf = Vec::with_capacity(3 + msg.len());
            buf.push(1);
            buf.extend_from_slice(&(msg.len() as u16).to_le_bytes());
            buf.extend_from_slice(msg);
            w.write_all(&buf)
        }
    }
}

pub fn read_reply(r: &mut impl Read) -> io::Result<Result<(), String>> {
    let mut code = [0u8; 1];
    r.read_exact(&mut code)?;
    match code[0] {
        0 => Ok(Ok(())),
        1 => {
            let mut len = [0u8; 2];
            r.read_exact(&mut len)?;
            let mut msg = vec![0u8; u16::from_le_bytes(len) as usize];
            r.read_exact(&mut msg)?;
            Ok(Err(String::from_utf8_lossy(&msg).into_owned()))
        }
        _ => Err(invalid("bad reply")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub item: u32,
    pub offset: u64,
    pub len: u32,
}

impl Frame {
    pub fn encode(&self, out: &mut [u8]) {
        out[0..4].copy_from_slice(&self.item.to_le_bytes());
        out[4..12].copy_from_slice(&self.offset.to_le_bytes());
        out[12..16].copy_from_slice(&self.len.to_le_bytes());
    }

    pub fn decode(b: &[u8; FRAME_LEN]) -> Self {
        Frame {
            item: u32::from_le_bytes(b[0..4].try_into().unwrap()),
            offset: u64::from_le_bytes(b[4..12].try_into().unwrap()),
            len: u32::from_le_bytes(b[12..16].try_into().unwrap()),
        }
    }

    pub const END: Frame = Frame {
        item: END_ITEM,
        offset: 0,
        len: 0,
    };
}

/// Hands out chunks of the manifest's files in order. Shared by all streams.
pub struct ChunkCursor<'a> {
    items: &'a [Item],
    index: usize,
    offset: u64,
    chunk: u64,
}

impl<'a> ChunkCursor<'a> {
    pub fn new(items: &'a [Item], chunk: u64) -> Self {
        Self {
            items,
            index: 0,
            offset: 0,
            chunk,
        }
    }
}

impl Iterator for ChunkCursor<'_> {
    type Item = Frame;

    fn next(&mut self) -> Option<Frame> {
        while let Some(item) = self.items.get(self.index) {
            if item.dir || self.offset >= item.size {
                self.index += 1;
                self.offset = 0;
                continue;
            }
            let len = (item.size - self.offset).min(self.chunk);
            let frame = Frame {
                item: self.index as u32,
                offset: self.offset,
                len: len as u32,
            };
            self.offset += len;
            return Some(frame);
        }
        None
    }
}

/// How many parallel streams to open for a transfer of `total` bytes.
pub fn stream_count(total: u64, configured: u32) -> u32 {
    if total < MULTI_STREAM_THRESHOLD {
        return 1;
    }
    let chunks = total.div_ceil(CHUNK);
    (configured.clamp(1, MAX_STREAMS) as u64).min(chunks) as u32
}

/// Validate a header received from the network and turn every item path into
/// safe path components. Rejects anything that could escape the target dir.
pub fn validate(h: &Header) -> Result<Vec<Vec<String>>, String> {
    if h.streams == 0 || h.streams > MAX_STREAMS || h.stream >= h.streams {
        return Err("invalid stream count".into());
    }
    if h.items.is_empty() || h.items.len() > MAX_ITEMS {
        return Err("invalid item count".into());
    }
    let mut total: u64 = 0;
    let mut seen = HashSet::with_capacity(h.items.len());
    let mut out = Vec::with_capacity(h.items.len());
    for item in &h.items {
        if item.dir && item.size != 0 {
            return Err("directory with a size".into());
        }
        total = total.checked_add(item.size).ok_or("size overflow")?;
        let comps = safe_components(&item.path)?;
        // Case-insensitive so two items can never map onto one file on Windows/macOS.
        if !seen.insert(comps.join("/").to_lowercase()) {
            return Err(format!("duplicate item {}", item.path));
        }
        out.push(comps);
    }
    Ok(out)
}

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Split a relative `/` path into components that are safe on every OS.
///
/// Traversal (`..`, `.`, empty components, absolute paths) is rejected;
/// characters that are merely invalid on some OS are replaced with `_`.
pub fn safe_components(path: &str) -> Result<Vec<String>, String> {
    if path.is_empty() || path.len() > 4096 {
        return Err("invalid path".into());
    }
    path.split('/')
        .map(|c| sanitize_component(c).ok_or_else(|| format!("unsafe path {path:?}")))
        .collect()
}

fn sanitize_component(c: &str) -> Option<String> {
    if c.is_empty() || c == "." || c == ".." || c.len() > 255 {
        return None;
    }
    let mut s: String = c
        .chars()
        .map(|ch| {
            if ch.is_control() || "<>:\"\\|?*".contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect();
    // Windows silently strips trailing dots and spaces.
    let trimmed_len = s.trim_end_matches(['.', ' ']).len();
    if trimmed_len != s.len() {
        s.truncate(trimmed_len);
        s.push('_');
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a//b",
            "./a",
            "a/.",
            "a/",
        ] {
            assert!(safe_components(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn neutralises_platform_specials() {
        assert_eq!(safe_components("C:/x").unwrap(), ["C_", "x"]);
        assert_eq!(safe_components("a\\..\\b").unwrap(), ["a_.._b"]);
        assert_eq!(safe_components("file::$DATA").unwrap(), ["file__$DATA"]);
        assert_eq!(safe_components("con.txt").unwrap(), ["_con.txt"]);
        assert_eq!(safe_components("name. ").unwrap(), ["name_"]);
        assert_eq!(safe_components("...").unwrap(), ["_"]);
        assert_eq!(safe_components("ok/fine.txt").unwrap(), ["ok", "fine.txt"]);
    }

    #[test]
    fn cursor_chunks_files_in_order() {
        let items = vec![
            Item {
                path: "d".into(),
                size: 0,
                dir: true,
            },
            Item {
                path: "d/a".into(),
                size: 10,
                dir: false,
            },
            Item {
                path: "d/empty".into(),
                size: 0,
                dir: false,
            },
            Item {
                path: "d/b".into(),
                size: 3,
                dir: false,
            },
        ];
        let frames: Vec<_> = ChunkCursor::new(&items, 4).collect();
        let expect = [(1, 0, 4), (1, 4, 4), (1, 8, 2), (3, 0, 3)];
        assert_eq!(frames.len(), expect.len());
        for (f, (i, o, l)) in frames.iter().zip(expect) {
            assert_eq!((f.item, f.offset, f.len), (i, o, l));
        }
    }

    #[test]
    fn validate_catches_case_duplicates_and_bad_streams() {
        let mut h = Header {
            transfer_id: "t".into(),
            sender_uuid: "u".into(),
            sender_name: "n".into(),
            sender_os: String::new(),
            sender_port: 1,
            stream: 0,
            streams: 1,
            items: vec![
                Item {
                    path: "A.txt".into(),
                    size: 1,
                    dir: false,
                },
                Item {
                    path: "a.TXT".into(),
                    size: 1,
                    dir: false,
                },
            ],
        };
        assert!(validate(&h).is_err());
        h.items.pop();
        assert!(validate(&h).is_ok());
        h.stream = 1;
        assert!(validate(&h).is_err());
    }

    #[test]
    fn stream_count_scales_with_size() {
        assert_eq!(stream_count(1 << 20, 4), 1);
        assert_eq!(stream_count(1 << 30, 4), 4);
        assert_eq!(stream_count(1 << 30, 99), MAX_STREAMS);
        assert_eq!(stream_count(MULTI_STREAM_THRESHOLD, 8), 4);
    }
}
