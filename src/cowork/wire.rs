//! Messages of a co-work session and how they are framed.
//!
//! After the request reply, both sides exchange frames:
//!
//! ```text
//! u8 type | u32 length | payload
//! type 1: JSON control message ([`Msg`])
//! type 2: file data = u32 transfer id | u64 offset | bytes
//! ```
//!
//! All numbers are big-endian. Frames are limited in size, so a bad message
//! can't make this PC allocate gigabytes.

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

const CONTROL: u8 = 1;
const DATA: u8 = 2;
/// Largest control message.
pub const MAX_CONTROL: usize = 8 << 20;
/// Bytes of file data per data frame.
pub const DATA_CHUNK: usize = 64 * 1024;
const DATA_HEAD: usize = 12;
/// Files per folder-state page.
pub const STATE_PAGE: usize = 1000;

/// A file or folder as one PC has it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    /// BLAKE3 of the contents (hex); `<dir>` for a folder.
    pub id: String,
    #[serde(default)]
    pub size: u64,
    /// Modified time, milliseconds since 1970.
    #[serde(default)]
    pub mtime: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    Hello {
        name: String,
        version: String,
    },
    /// Asks to share a folder.
    ShareRequest {
        folder: String,
        name: String,
    },
    ShareAnswer {
        folder: String,
        accepted: bool,
    },
    /// Sharing ends. Answered with the same message.
    ShareStop {
        folder: String,
    },
    /// A page of the sender's files; page 0 starts a new list.
    State {
        folder: String,
        page: u32,
        last: bool,
        entries: Vec<Entry>,
    },
    /// Send me your list again (my side of the folder just started).
    Resync {
        folder: String,
    },
    /// One file changed (`entry`) or is gone (`None`).
    Change {
        folder: String,
        path: String,
        entry: Option<Entry>,
    },
    /// Send me a file, starting at `offset`.
    Get {
        folder: String,
        id: u32,
        path: String,
        hash: String,
        offset: u64,
    },
    GetFailed {
        id: u32,
        reason: String,
    },
    /// All data of a transfer has been sent.
    FileDone {
        id: u32,
    },
    /// The sender now has `path` in the version `hash` (`None`: gone).
    Applied {
        folder: String,
        path: String,
        hash: Option<String>,
    },
    /// The files the sender has open for editing.
    Editing {
        folder: String,
        files: Vec<String>,
    },
    Ping,
}

/// What is written to the other side.
pub enum Out {
    Control(Vec<u8>),
    Data {
        id: u32,
        offset: u64,
        bytes: Vec<u8>,
    },
}

/// What was read from the other side.
pub enum In {
    Control(Msg),
    Data {
        id: u32,
        offset: u64,
        bytes: Vec<u8>,
    },
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

pub fn control(msg: &Msg) -> Out {
    Out::Control(serde_json::to_vec(msg).unwrap_or_default())
}

pub fn write(w: &mut impl Write, out: &Out) -> io::Result<()> {
    let mut buf;
    match out {
        Out::Control(json) => {
            buf = Vec::with_capacity(5 + json.len());
            buf.push(CONTROL);
            buf.extend_from_slice(&(json.len() as u32).to_be_bytes());
            buf.extend_from_slice(json);
        }
        Out::Data { id, offset, bytes } => {
            buf = Vec::with_capacity(5 + DATA_HEAD + bytes.len());
            buf.push(DATA);
            buf.extend_from_slice(&((DATA_HEAD + bytes.len()) as u32).to_be_bytes());
            buf.extend_from_slice(&id.to_be_bytes());
            buf.extend_from_slice(&offset.to_be_bytes());
            buf.extend_from_slice(bytes);
        }
    }
    w.write_all(&buf)
}

pub fn read(r: &mut impl Read) -> io::Result<In> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head)?;
    let len = u32::from_be_bytes(head[1..5].try_into().unwrap()) as usize;
    match head[0] {
        CONTROL => {
            if len > MAX_CONTROL {
                return Err(invalid("message too large"));
            }
            let mut json = vec![0u8; len];
            r.read_exact(&mut json)?;
            serde_json::from_slice(&json)
                .map(In::Control)
                .map_err(|e| invalid(format!("bad message: {e}")))
        }
        DATA => {
            if !(DATA_HEAD..=DATA_HEAD + DATA_CHUNK).contains(&len) {
                return Err(invalid("bad data frame"));
            }
            let mut buf = vec![0u8; len];
            r.read_exact(&mut buf)?;
            Ok(In::Data {
                id: u32::from_be_bytes(buf[0..4].try_into().unwrap()),
                offset: u64::from_be_bytes(buf[4..12].try_into().unwrap()),
                bytes: buf[DATA_HEAD..].to_vec(),
            })
        }
        _ => Err(invalid("unknown frame")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(out: Out) -> In {
        let mut buf = Vec::new();
        write(&mut buf, &out).unwrap();
        read(&mut buf.as_slice()).unwrap()
    }

    #[test]
    fn control_and_data_frames_round_trip() {
        let msg = Msg::Change {
            folder: "f".into(),
            path: "a/b.txt".into(),
            entry: Some(Entry {
                path: "a/b.txt".into(),
                id: "abc".into(),
                size: 5,
                mtime: -7,
            }),
        };
        match round_trip(control(&msg)) {
            In::Control(back) => assert_eq!(back, msg),
            _ => panic!(),
        }
        match round_trip(Out::Data {
            id: 9,
            offset: 1 << 40,
            bytes: vec![1, 2, 3],
        }) {
            In::Data { id, offset, bytes } => {
                assert_eq!((id, offset, bytes), (9, 1 << 40, vec![1, 2, 3]))
            }
            _ => panic!(),
        }
    }

    #[test]
    fn oversized_and_unknown_frames_are_refused() {
        let mut big = vec![CONTROL];
        big.extend_from_slice(&((MAX_CONTROL + 1) as u32).to_be_bytes());
        assert!(read(&mut big.as_slice()).is_err());

        let mut data = vec![DATA];
        data.extend_from_slice(&((DATA_HEAD + DATA_CHUNK + 1) as u32).to_be_bytes());
        data.extend_from_slice(&vec![0; DATA_HEAD + DATA_CHUNK + 1]);
        assert!(read(&mut data.as_slice()).is_err());

        let short = [DATA, 0, 0, 0, 3, 1, 2, 3];
        assert!(read(&mut short.as_slice()).is_err());
        assert!(read(&mut [9u8, 0, 0, 0, 0].as_slice()).is_err());

        let mut garbage = vec![CONTROL, 0, 0, 0, 3];
        garbage.extend_from_slice(b"{{{");
        assert!(read(&mut garbage.as_slice()).is_err());
    }
}
