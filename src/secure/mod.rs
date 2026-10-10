//! Encrypted, authenticated connections between LANShares.
//!
//! Every PC has a long-term key pair ([`Identity`]). Connections use the
//! Noise protocol (`Noise_XX_25519_ChaChaPoly_BLAKE2s`): the handshake
//! encrypts everything that follows and tells each side the other's public
//! key and LANShare id. [`Trust`] remembers each device's key the first time
//! it is seen and refuses a different one later, and which devices are
//! contacts. A changed key is confirmed with a number ([`pairing`]): one
//! person reads it out, the other types it.

mod channel;
mod identity;
pub mod pairing;
mod trust;

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use channel::{
    Accepted, Remote, SecureReader, SecureStream, SecureWriter, accept, accept_any, connect,
    connect_any,
};
pub use identity::Identity;
pub(crate) use identity::{protect, unprotect};
pub use pairing::{Pairing, PairingState};
pub use trust::{DeviceTrust, Trust};

/// The reply to a device whose key doesn't match the one remembered for it.
pub const UNCONFIRMED: &str = "LANShare couldn't confirm this PC";

/// Noise handshake pattern and algorithms.
const PATTERN: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
pub const KEY_LEN: usize = 32;

/// A Noise builder for LANShare's pattern.
fn builder() -> snow::Builder<'static> {
    snow::Builder::new(PATTERN.parse().expect("valid Noise pattern"))
}

/// A device's public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key(pub [u8; KEY_LEN]);

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({self})")
    }
}

impl Key {
    pub fn from_hex(s: &str) -> Option<Self> {
        if s.len() != 2 * KEY_LEN || !s.is_ascii() {
            return None;
        }
        let mut out = [0u8; KEY_LEN];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(Self(out))
    }

    fn from_slice(b: &[u8]) -> Option<Self> {
        b.try_into().ok().map(Self)
    }
}

impl Serialize for Key {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Key::from_hex(&s).ok_or_else(|| serde::de::Error::custom("invalid key"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_as_hex() {
        let key = Identity::generate().public;
        assert_eq!(Key::from_hex(&key.to_string()), Some(key));
        assert_eq!(Key::from_hex("zz"), None);
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(serde_json::from_str::<Key>(&json).unwrap(), key);
    }
}
