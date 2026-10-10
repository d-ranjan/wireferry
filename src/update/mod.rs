//! Updates without internet (see `docs/updates.md`). One PC, the update
//! master, holds the secret half of an Ed25519 key and signs each installer
//! it publishes; the public half is built into LANShare, so every copy can
//! tell a genuine update from anything else.

mod fetch;
mod master;
mod store;
mod updater;
mod version_info;

use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

pub use fetch::{fetch, serve};
pub use master::{Master, published};
pub use store::Package;
pub use updater::{Install, Updater, after_publishing, init, install, noticed};

/// The public half of the update key, made by `cargo run --bin update-key`.
/// Blank lines and lines starting with `#` are ignored; no key at all means
/// this build can't be updated this way.
const MASTER_PUB: &str = include_str!("master.pub");

/// The update key built into this LANShare, if one has been made.
pub fn master_key() -> Option<VerifyingKey> {
    parse_public(MASTER_PUB)
}

fn parse_public(text: &str) -> Option<VerifyingKey> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))?;
    VerifyingKey::from_bytes(&from_hex(line)?).ok()
}

/// A secret update key as `update-key` writes it: 64 hex digits.
pub fn parse_secret(text: &str) -> Option<SigningKey> {
    Some(SigningKey::from_bytes(&from_hex(text.trim())?))
}

/// A new, random update key.
pub fn generate_key() -> SigningKey {
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).expect("Windows always provides random numbers");
    SigningKey::from_bytes(&secret)
}

/// Where the master keeps the update it hands out:
/// `%APPDATA%\lanshare\update`, or `update-<profile>` for a profile.
pub fn dir() -> Option<PathBuf> {
    app_dir("update")
}

/// Where every other PC keeps the update it fetched:
/// `%APPDATA%\lanshare\update-download`, or `update-download-<profile>`.
pub fn download_dir() -> Option<PathBuf> {
    app_dir("update-download")
}

fn app_dir(stem: &str) -> Option<PathBuf> {
    let name = match crate::config::profile() {
        Some(p) => format!("{stem}-{p}"),
        None => stem.to_string(),
    };
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("lanshare")
            .join(name),
    )
}

/// A LANShare version: up to four numbers, compared one by one, so 0.1.10
/// is newer than 0.1.9.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version([u32; 4]);

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let mut numbers = [0u32; 4];
        let mut parts = s.split('.');
        for (number, part) in numbers.iter_mut().zip(parts.by_ref()) {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *number = part.parse().ok()?;
        }
        // More than four numbers.
        if parts.next().is_some() {
            return None;
        }
        Some(Self(numbers))
    }

    /// The version of this LANShare.
    pub fn current() -> Self {
        Self::parse(crate::VERSION).expect("the Cargo.toml version is numbers and dots")
    }
}

/// Three numbers, or four when the last isn't 0 (installers carry four).
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d] = self.0;
        write!(f, "{a}.{b}.{c}")?;
        if d != 0 {
            write!(f, ".{d}")?;
        }
        Ok(())
    }
}

/// A published update: which installer it is, and the master's signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    /// Size of the installer in bytes.
    pub size: u64,
    /// BLAKE3 hash of the installer, hex.
    pub hash: String,
    /// Ed25519 signature of [`signed_text`], hex.
    pub signature: String,
}

impl Release {
    /// Sign the installer at `installer` as `version`.
    pub fn sign(key: &SigningKey, version: Version, installer: &Path) -> io::Result<Self> {
        let (size, hash) = hash_file(installer)?;
        let version = version.to_string();
        let signature = key.sign(signed_text(&version, size, &hash).as_bytes());
        Ok(Self {
            version,
            size,
            hash,
            signature: to_hex(&signature.to_bytes()),
        })
    }

    /// The version, if it is one.
    pub fn version(&self) -> Option<Version> {
        Version::parse(&self.version)
    }

    /// Whether the holder of `key`'s secret signed this description.
    pub fn is_signed_by(&self, key: &VerifyingKey) -> bool {
        // Only well-formed fields, so that the signed text can't be read two ways.
        let well_formed = self.version().is_some()
            && self.hash.len() == 64
            && self.hash.bytes().all(|b| b.is_ascii_hexdigit());
        let Some(signature) = from_hex::<64>(&self.signature) else {
            return false;
        };
        well_formed
            && key
                .verify_strict(
                    signed_text(&self.version, self.size, &self.hash).as_bytes(),
                    &Signature::from_bytes(&signature),
                )
                .is_ok()
    }

    /// Whether the file at `installer` is the one described.
    pub fn describes(&self, installer: &Path) -> bool {
        hash_file(installer).is_ok_and(|(size, hash)| size == self.size && hash == self.hash)
    }
}

/// What the master signs: four lines, without a line feed after the last.
fn signed_text(version: &str, size: u64, hash: &str) -> String {
    format!("LANShare update\n{version}\n{size}\n{hash}")
}

fn hash_file(path: &Path) -> io::Result<(u64, String)> {
    let mut hasher = blake3::Hasher::new();
    let size = io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok((size, hasher.finalize().to_hex().to_string()))
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installer(dir: &Path, contents: &[u8]) -> PathBuf {
        let path = dir.join("LANShare-Setup.exe");
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn versions_compare_number_by_number() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("0.1.10") > v("0.1.9"));
        assert!(v("1.0") > v("0.9.9"));
        assert_eq!(v("0.1.5"), v("0.1.5.0"));
        assert_eq!(v("0.1.5.0").to_string(), "0.1.5");
        assert_eq!(v("0.1.5.2").to_string(), "0.1.5.2");
        for bad in ["", "1..2", "1.2.3.4.5", "1.2-beta", " 1.2", "1.2\n3"] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
        assert_eq!(Version::current().to_string(), crate::VERSION);
    }

    #[test]
    fn a_signed_release_checks_out_and_nothing_else_does() {
        let dir = tempfile::tempdir().unwrap();
        let path = installer(dir.path(), b"setup program");
        let key = generate_key();
        let release = Release::sign(&key, Version::parse("0.1.5").unwrap(), &path).unwrap();
        assert_eq!(release.size, 13);
        assert!(release.is_signed_by(&key.verifying_key()));
        assert!(release.describes(&path));

        // Another key.
        assert!(!release.is_signed_by(&generate_key().verifying_key()));
        // Any field changed.
        let changes: [fn(&mut Release); 5] = [
            |r| r.version = "0.1.6".into(),
            |r| r.size += 1,
            |r| {
                let first = if r.hash.starts_with('0') { "1" } else { "0" };
                r.hash.replace_range(..1, first);
            },
            |r| r.signature = "00".repeat(64),
            |r| r.signature.clear(),
        ];
        for change in changes {
            let mut changed = release.clone();
            change(&mut changed);
            assert!(!changed.is_signed_by(&key.verifying_key()), "{changed:?}");
        }
        // Another file.
        let other = installer(dir.path(), b"setup progran");
        assert!(!release.describes(&other));
    }

    #[test]
    fn keys_are_read_from_their_text() {
        let key = generate_key();
        let public = to_hex(key.verifying_key().as_bytes());
        let file = format!("# Made by update-key\n\n{public}\n");
        assert_eq!(parse_public(&file), Some(key.verifying_key()));
        assert_eq!(parse_public("# none yet\n"), None);
        assert_eq!(parse_public(""), None);
        let secret = format!("{}\r\n", to_hex(&key.to_bytes()));
        assert_eq!(
            parse_secret(&secret).map(|k| k.to_bytes()),
            Some(key.to_bytes())
        );
        assert!(parse_secret("not a key").is_none());
    }
}
