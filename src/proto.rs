//! Wire protocol.
//!
//! Every connection opens with a request:
//!
//! ```text
//! "LANS" | u32 protocol | u8 kind | u32 JSON length | JSON
//! ```
//!
//! `kind` is 1 for a transfer ([`Header`]) and 2 for a text message
//! ([`TextMessage`]). The receiver answers with a reply: `0` for ok, or
//! `1 | u16 length | UTF-8 reason`. The marker, the protocol number and the
//! reply format never change, so LANShare versions that speak different
//! protocols can still tell each other so ([`VERSION_MISMATCH`]) instead of
//! failing obscurely. Everything after the protocol number may change with it.
//!
//! A transfer uses `streams` parallel TCP connections. After its request
//! has been accepted, each connection carries:
//!
//! ```text
//! sender -> frame*  where frame = u32 item | u64 offset | u32 len | len bytes
//! sender -> u32::MAX item (end marker, offset/len zero)
//! sender <- reply                                          (stream stored)
//! ```
//!
//! All integers are big-endian (network byte order). Files are cut into
//! chunks that the streams pull from a shared queue, so a slow connection
//! never holds the others back and even a single huge file is spread across
//! every stream. The receiver writes each chunk at its offset.

use std::collections::HashSet;
use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

/// Opens every request; never changes.
pub const MAGIC: [u8; 4] = *b"LANS";
/// The protocol this LANShare speaks. Devices only exchange anything when
/// theirs is the same; raise it with every incompatible change.
pub const PROTOCOL: u32 = 1;
/// Request kinds.
const KIND_TRANSFER: u8 = 1;
const KIND_MESSAGE: u8 = 2;
/// Start of the reply to a request from another protocol version.
pub const VERSION_MISMATCH: &str = "LANShare version mismatch";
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
    /// The sender's LANShare version, e.g. "0.1.0".
    #[serde(default)]
    pub app_version: String,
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

/// Prefix of every request: marker, protocol, kind, JSON length.
const PREFIX_LEN: usize = 4 + 4 + 1 + 4;

fn write_request(w: &mut impl Write, kind: u8, json: &[u8]) -> io::Result<()> {
    let mut buf = Vec::with_capacity(PREFIX_LEN + json.len());
    buf.extend_from_slice(&MAGIC);
    buf.extend_from_slice(&PROTOCOL.to_be_bytes());
    buf.push(kind);
    buf.extend_from_slice(&(json.len() as u32).to_be_bytes());
    buf.extend_from_slice(json);
    w.write_all(&buf)
}

pub fn write_header(w: &mut impl Write, header: &Header) -> io::Result<()> {
    write_request(w, KIND_TRANSFER, &serde_json::to_vec(header)?)
}

pub fn read_header(r: &mut impl Read) -> io::Result<Header> {
    match read_request(r)? {
        Request::Transfer(h) => Ok(h),
        Request::Message(_) => Err(invalid("expected a transfer")),
        Request::OtherProtocol(_) => Err(invalid(version_mismatch())),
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
    /// The sender's LANShare version, e.g. "0.1.0".
    #[serde(default)]
    pub app_version: String,
}

/// What a connection opens with.
pub enum Request {
    Transfer(Header),
    Message(TextMessage),
    /// A LANShare speaking another protocol (its number). Answer with
    /// [`version_mismatch`] and close.
    OtherProtocol(u32),
}

/// The reply to a request from another protocol version.
pub fn version_mismatch() -> String {
    format!(
        "{VERSION_MISMATCH}: this PC has LANShare {} (protocol {PROTOCOL})",
        crate::VERSION
    )
}

pub fn read_request(r: &mut impl Read) -> io::Result<Request> {
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    if magic != MAGIC {
        return Err(invalid("not a LANShare peer"));
    }
    let mut protocol = [0u8; 4];
    r.read_exact(&mut protocol)?;
    let protocol = u32::from_be_bytes(protocol);
    if protocol != PROTOCOL {
        // The rest may be laid out differently; don't read it.
        return Ok(Request::OtherProtocol(protocol));
    }
    let mut rest = [0u8; PREFIX_LEN - 8];
    r.read_exact(&mut rest)?;
    let kind = rest[0];
    let len = u32::from_be_bytes(rest[1..5].try_into().unwrap()) as usize;
    let limit = match kind {
        KIND_TRANSFER => MAX_HEADER,
        // JSON escaping can make the text up to six times longer.
        KIND_MESSAGE => MAX_TEXT * 6 + 4096,
        _ => return Err(invalid("unknown request")),
    };
    if len > limit {
        return Err(invalid("request too large"));
    }
    let mut json = vec![0u8; len];
    r.read_exact(&mut json)?;
    let bad = |e: serde_json::Error| invalid(format!("bad request: {e}"));
    if kind == KIND_TRANSFER {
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
    write_request(w, KIND_MESSAGE, &serde_json::to_vec(message)?)
}

/// Reply: `0` = ok, `1 | u16 len | utf8 message` = error.
pub fn write_reply(w: &mut impl Write, result: Result<(), &str>) -> io::Result<()> {
    match result {
        Ok(()) => w.write_all(&[0]),
        Err(msg) => {
            let msg = &msg.as_bytes()[..msg.len().min(u16::MAX as usize)];
            let mut buf = Vec::with_capacity(3 + msg.len());
            buf.push(1);
            buf.extend_from_slice(&(msg.len() as u16).to_be_bytes());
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
            let mut msg = vec![0u8; u16::from_be_bytes(len) as usize];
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
        out[0..4].copy_from_slice(&self.item.to_be_bytes());
        out[4..12].copy_from_slice(&self.offset.to_be_bytes());
        out[12..16].copy_from_slice(&self.len.to_be_bytes());
    }

    pub fn decode(b: &[u8; FRAME_LEN]) -> Self {
        Frame {
            item: u32::from_be_bytes(b[0..4].try_into().unwrap()),
            offset: u64::from_be_bytes(b[4..12].try_into().unwrap()),
            len: u32::from_be_bytes(b[12..16].try_into().unwrap()),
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
    fn requests_start_with_marker_protocol_and_big_endian_length() {
        let message = TextMessage {
            id: "1".into(),
            sender_uuid: "u".into(),
            sender_name: "n".into(),
            sender_os: String::new(),
            sender_port: 7,
            text: "hi".into(),
            app_version: "0.1.0".into(),
        };
        let mut buf = Vec::new();
        write_message(&mut buf, &message).unwrap();
        let json_len = buf.len() - PREFIX_LEN;
        assert_eq!(&buf[..4], b"LANS");
        assert_eq!(&buf[4..8], &PROTOCOL.to_be_bytes());
        assert_eq!(buf[8], KIND_MESSAGE);
        assert_eq!(&buf[9..13], &(json_len as u32).to_be_bytes());
        match read_request(&mut &buf[..]).unwrap() {
            Request::Message(m) => {
                assert_eq!((m.text, m.app_version), ("hi".into(), "0.1.0".into()))
            }
            _ => panic!("expected a message"),
        }
    }

    #[test]
    fn other_protocols_are_recognised_without_reading_further() {
        let mut buf = b"LANS".to_vec();
        buf.extend_from_slice(&99u32.to_be_bytes());
        buf.extend_from_slice(b"anything at all");
        assert!(matches!(
            read_request(&mut &buf[..]),
            Ok(Request::OtherProtocol(99))
        ));
        assert!(read_request(&mut &b"LSH1\x00\x00\x00\x00"[..]).is_err());
    }

    #[test]
    fn frames_and_replies_are_big_endian() {
        let mut out = [0u8; FRAME_LEN];
        Frame {
            item: 1,
            offset: 2,
            len: 3,
        }
        .encode(&mut out);
        assert_eq!(out, [0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 3]);
        let mut reply = Vec::new();
        write_reply(&mut reply, Err("no")).unwrap();
        assert_eq!(reply, [1, 0, 2, b'n', b'o']);
    }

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
            app_version: String::new(),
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
