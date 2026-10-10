//! The encrypted connection.
//!
//! ```text
//! initiator -> "LANS" | u32 protocol | handshake 1
//! responder <- reply (0 = go on; 1 | u16 len | reason, e.g. a version mismatch)
//!              | handshake 2 (responder's key, and its hello)
//! initiator -> handshake 3 (initiator's key, and its hello)
//! then both ways: record* where record = u16 len | ciphertext (at most 65,535 bytes)
//! ```
//!
//! The marker, protocol number and reply stay readable, so LANShares of
//! different protocols can still tell each other so. Both are also bound into
//! the handshake. A hello says which LANShare (`uuid`) is talking; the
//! handshake proves it comes from the holder of the key.

use std::io::{self, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use snow::{HandshakeState, TransportState};

use super::{Identity, Key, builder};
use crate::proto::{self, MAGIC, PROTOCOL};
use crate::util;

/// Largest Noise message, and the authentication tag each one carries.
const MAX_RECORD: usize = 65535;
const TAG: usize = 16;
const MAX_PLAIN: usize = MAX_RECORD - TAG;
/// Records encrypted per write call (about 1 MB), so big writes need few syscalls.
const BATCH: usize = 16;

/// Who is at the other end, as proven by the handshake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    /// Its LANShare id.
    pub uuid: String,
    pub key: Key,
}

#[derive(Serialize, Deserialize)]
struct Hello {
    uuid: String,
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn crypto(e: snow::Error) -> io::Error {
    invalid(format!("encryption: {e}"))
}

fn prologue() -> Vec<u8> {
    let mut p = MAGIC.to_vec();
    p.extend_from_slice(&PROTOCOL.to_be_bytes());
    p
}

fn handshake(identity: &Identity, initiator: bool) -> io::Result<HandshakeState> {
    let prologue = prologue();
    let b = builder()
        .local_private_key(&identity.private)
        .and_then(|b| b.prologue(&prologue))
        .map_err(crypto)?;
    if initiator {
        b.build_initiator()
    } else {
        b.build_responder()
    }
    .map_err(crypto)
}

fn record(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + data.len());
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    out
}

fn read_record(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 2];
    r.read_exact(&mut len)?;
    let mut data = vec![0u8; u16::from_be_bytes(len) as usize];
    r.read_exact(&mut data)?;
    Ok(data)
}

fn write_hs(hs: &mut HandshakeState, payload: &[u8]) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; MAX_RECORD];
    let n = hs.write_message(payload, &mut buf).map_err(crypto)?;
    buf.truncate(n);
    Ok(record(&buf))
}

fn read_hs(hs: &mut HandshakeState, r: &mut impl Read) -> io::Result<Vec<u8>> {
    let msg = read_record(r)?;
    let mut payload = vec![0u8; MAX_RECORD];
    let n = hs.read_message(&msg, &mut payload).map_err(crypto)?;
    payload.truncate(n);
    Ok(payload)
}

fn hello(uuid: &str) -> Vec<u8> {
    serde_json::to_vec(&Hello { uuid: uuid.into() }).unwrap_or_default()
}

fn remote(hs: &HandshakeState, payload: &[u8]) -> io::Result<Remote> {
    let hello: Hello =
        serde_json::from_slice(payload).map_err(|_| invalid("bad hello from the other side"))?;
    let key = hs
        .get_remote_static()
        .and_then(Key::from_slice)
        .ok_or_else(|| invalid("no key from the other side"))?;
    if hello.uuid.is_empty() {
        return Err(invalid("bad hello from the other side"));
    }
    Ok(Remote {
        uuid: hello.uuid,
        key,
    })
}

/// Open an encrypted connection over `tcp`, as `uuid` with `identity`.
/// `Ok(Err(reason))` when the other side refused, e.g. because it speaks
/// another protocol.
pub fn connect(
    tcp: TcpStream,
    identity: &Identity,
    uuid: &str,
) -> io::Result<Result<SecureStream, String>> {
    let mut hs = handshake(identity, true)?;
    let mut first = prologue();
    first.extend_from_slice(&write_hs(&mut hs, &[])?);
    let mut writer = tcp.try_clone()?;
    writer.write_all(&first)?;
    let mut reader = BufReader::with_capacity(4 * MAX_RECORD, tcp);
    if let Err(reason) = proto::read_reply(&mut reader)? {
        return Ok(Err(reason));
    }
    let payload = read_hs(&mut hs, &mut reader)?;
    let remote = remote(&hs, &payload)?;
    writer.write_all(&write_hs(&mut hs, &hello(uuid))?)?;
    let state = hs.into_transport_mode().map_err(crypto)?;
    Ok(Ok(SecureStream::new(writer, reader, state, remote)))
}

/// Connect to the first of `addrs` (best first) where the LANShare `uuid`
/// answers; addresses where another device answers are skipped. Returns the
/// stream and the address that worked.
pub fn connect_any(
    addrs: &[SocketAddr],
    identity: &Identity,
    my_uuid: &str,
    their_uuid: &str,
) -> io::Result<Result<(SecureStream, SocketAddr), String>> {
    let mut last = io::Error::new(io::ErrorKind::AddrNotAvailable, "no address");
    for &addr in addrs {
        let tcp = match util::connect(addr) {
            Ok(tcp) => tcp,
            Err(e) => {
                last = e;
                continue;
            }
        };
        // Until the caller sets its own: a handshake never hangs.
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(15)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(15)));
        match connect(tcp, identity, my_uuid) {
            Ok(Ok(s)) if s.remote().uuid == their_uuid => return Ok(Ok((s, addr))),
            Ok(Ok(s)) => {
                log::info!(
                    "{addr} is another device ({}), not {their_uuid}",
                    s.remote().uuid
                );
                last = io::Error::new(io::ErrorKind::NotFound, "another device answered");
            }
            Ok(Err(reason)) => return Ok(Err(reason)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// What a connection to the listener turned out to be.
pub enum Accepted {
    /// An encrypted connection of this protocol.
    Secure(SecureStream),
    /// Another protocol; it has been told so.
    OtherProtocol,
    /// A request for the update this PC hands out, which isn't encrypted
    /// (see `update::serve`). Nothing after its start has been read.
    Update(TcpStream),
}

/// Accept an encrypted connection on `tcp`. `Ok(None)` when the other side
/// speaks another protocol (it has been told so) or asks for an update.
pub fn accept(tcp: TcpStream, identity: &Identity, uuid: &str) -> io::Result<Option<SecureStream>> {
    Ok(match accept_any(tcp, identity, uuid)? {
        Accepted::Secure(s) => Some(s),
        Accepted::OtherProtocol | Accepted::Update(_) => None,
    })
}

/// Accept whatever arrives on `tcp`: an encrypted connection, another
/// protocol, or a request for an update.
pub fn accept_any(tcp: TcpStream, identity: &Identity, uuid: &str) -> io::Result<Accepted> {
    let mut writer = tcp.try_clone()?;
    let mut reader = BufReader::with_capacity(4 * MAX_RECORD, tcp);
    let prefix = proto::read_prefix(&mut reader)?;
    if prefix == Some(proto::UPDATE_REQUEST) {
        // The asker waits for the answer, so nothing more is buffered.
        return Ok(Accepted::Update(writer));
    }
    if let Some(other) = prefix {
        log::warn!(
            "{} speaks protocol {other} (this LANShare: {PROTOCOL})",
            writer.peer_addr().map_or("?".into(), |a| a.to_string())
        );
        proto::write_reply(&mut writer, Err(&proto::version_mismatch()))?;
        return Ok(Accepted::OtherProtocol);
    }
    let mut hs = handshake(identity, false)?;
    read_hs(&mut hs, &mut reader)?;
    let mut answer = vec![0];
    answer.extend_from_slice(&write_hs(&mut hs, &hello(uuid))?);
    writer.write_all(&answer)?;
    let payload = read_hs(&mut hs, &mut reader)?;
    let remote = remote(&hs, &payload)?;
    let state = hs.into_transport_mode().map_err(crypto)?;
    Ok(Accepted::Secure(SecureStream::new(
        writer, reader, state, remote,
    )))
}

type Crypto = Arc<Mutex<TransportState>>;

/// An encrypted connection: everything written is encrypted and
/// authenticated, everything read was checked.
pub struct SecureStream {
    reader: SecureReader,
    writer: SecureWriter,
    remote: Remote,
}

/// The reading half of a [`SecureStream`].
pub struct SecureReader {
    reader: BufReader<TcpStream>,
    state: Crypto,
    /// Decrypted bytes not read yet: `plain[pos..]`.
    plain: Vec<u8>,
    pos: usize,
    /// Scratch space for records.
    cipher: Vec<u8>,
}

/// The writing half of a [`SecureStream`].
pub struct SecureWriter {
    writer: TcpStream,
    state: Crypto,
    /// Scratch space for records.
    out: Vec<u8>,
}

impl SecureStream {
    fn new(
        writer: TcpStream,
        reader: BufReader<TcpStream>,
        state: TransportState,
        remote: Remote,
    ) -> Self {
        let state = Arc::new(Mutex::new(state));
        Self {
            reader: SecureReader {
                reader,
                state: state.clone(),
                plain: Vec::new(),
                pos: 0,
                cipher: Vec::new(),
            },
            writer: SecureWriter {
                writer,
                state,
                out: Vec::new(),
            },
            remote,
        }
    }

    /// The other side, as proven by the handshake.
    pub fn remote(&self) -> &Remote {
        &self.remote
    }

    /// The underlying socket, for timeouts, addresses and shutting it down.
    pub fn tcp(&self) -> &TcpStream {
        &self.writer.writer
    }

    /// Set the read and write timeouts on both directions' sockets (a
    /// timeout set on a copy of the socket handle doesn't reach the other).
    pub fn set_timeouts(&self, read: Option<Duration>, write: Option<Duration>) {
        let _ = self.reader.reader.get_ref().set_read_timeout(read);
        let _ = self.reader.reader.get_ref().set_write_timeout(write);
        let _ = self.writer.writer.set_read_timeout(read);
        let _ = self.writer.writer.set_write_timeout(write);
    }

    /// Separate the two directions, so one thread can read while another
    /// writes. Each direction keeps its own nonce, so they don't interfere.
    pub fn split(self) -> (SecureReader, SecureWriter) {
        (self.reader, self.writer)
    }
}

fn crypto_lock(state: &Crypto) -> std::sync::MutexGuard<'_, TransportState> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

impl SecureReader {
    /// Read the next record into `plain`. `false` at a clean end of stream.
    fn next_record(&mut self) -> io::Result<bool> {
        let mut len = [0u8; 2];
        match self.reader.read(&mut len[..1])? {
            0 => return Ok(false),
            _ => self.reader.read_exact(&mut len[1..])?,
        }
        let len = u16::from_be_bytes(len) as usize;
        if len < TAG {
            return Err(invalid("bad record"));
        }
        self.cipher.resize(len, 0);
        self.reader.read_exact(&mut self.cipher)?;
        self.plain.resize(len, 0);
        let n = crypto_lock(&self.state)
            .read_message(&self.cipher, &mut self.plain)
            .map_err(crypto)?;
        self.plain.truncate(n);
        self.pos = 0;
        Ok(true)
    }
}

impl Read for SecureReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.pos == self.plain.len() {
            if !self.next_record()? {
                return Ok(0);
            }
        }
        let n = buf.len().min(self.plain.len() - self.pos);
        buf[..n].copy_from_slice(&self.plain[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

impl Write for SecureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let take = buf.len().min(BATCH * MAX_PLAIN);
        if take == 0 {
            return Ok(0);
        }
        self.out.clear();
        for piece in buf[..take].chunks(MAX_PLAIN) {
            let start = self.out.len();
            self.out.resize(start + 2 + piece.len() + TAG, 0);
            let n = crypto_lock(&self.state)
                .write_message(piece, &mut self.out[start + 2..])
                .map_err(crypto)?;
            self.out[start..start + 2].copy_from_slice(&(n as u16).to_be_bytes());
            self.out.truncate(start + 2 + n);
        }
        self.writer.write_all(&self.out)?;
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

impl Read for SecureStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf)
    }
}

impl Write for SecureStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.writer.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn pair() -> (SecureStream, SecureStream, Identity, Identity) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (a, b) = (Identity::generate(), Identity::generate());
        let b2 = b.clone();
        let server = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            accept(tcp, &b2, "bob").unwrap().unwrap()
        });
        let client = connect(TcpStream::connect(addr).unwrap(), &a, "alice")
            .unwrap()
            .unwrap();
        (client, server.join().unwrap(), a, b)
    }

    #[test]
    fn both_sides_learn_who_is_talking_and_data_survives() {
        let (mut client, mut server, a, b) = pair();
        assert_eq!(client.remote().uuid, "bob");
        assert_eq!(client.remote().key, b.public);
        assert_eq!(server.remote().uuid, "alice");
        assert_eq!(server.remote().key, a.public);

        // More than one batch, with an odd length.
        let big: Vec<u8> = (0..(BATCH * MAX_PLAIN * 2 + 12345))
            .map(|i| (i * 7) as u8)
            .collect();
        let expected = big.clone();
        let writer = thread::spawn(move || {
            client.write_all(&big).unwrap();
            client.write_all(b"end").unwrap();
            client
        });
        let mut got = vec![0u8; expected.len() + 3];
        server.read_exact(&mut got).unwrap();
        assert_eq!(&got[..expected.len()], &expected[..]);
        assert_eq!(&got[expected.len()..], b"end");
        drop(writer.join().unwrap());
        // The other side closed: a clean end of stream.
        assert_eq!(server.read(&mut [0u8; 4]).unwrap(), 0);
    }

    #[test]
    fn tampering_is_detected() {
        let (client, mut server, _, _) = pair();
        // Write a record with a flipped byte straight onto the socket.
        let mut raw = client.tcp().try_clone().unwrap();
        let mut state = crypto_lock(&client.writer.state);
        let mut out = vec![0u8; 64];
        let n = state.write_message(b"hello", &mut out).unwrap();
        out[4] ^= 1;
        raw.write_all(&record(&out[..n])).unwrap();
        let err = server.read(&mut [0u8; 16]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
