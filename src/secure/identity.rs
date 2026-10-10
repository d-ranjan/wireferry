//! This PC's key pair, stored encrypted with Windows DPAPI (current user).

use std::path::Path;

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

use super::{KEY_LEN, Key, builder};

/// Mixed into DPAPI, so other programs' DPAPI blobs can't be passed off as ours.
const ENTROPY: &[u8] = b"LANShare identity key";

/// A long-term X25519 key pair. The public key is what other devices remember.
#[derive(Clone)]
pub struct Identity {
    pub(crate) private: [u8; KEY_LEN],
    pub public: Key,
}

impl Identity {
    /// A fresh key pair (kept in memory only).
    pub fn generate() -> Self {
        let pair = builder()
            .generate_keypair()
            .expect("the built-in Noise resolver always has X25519 and an RNG");
        Self {
            private: pair.private.try_into().expect("X25519 private key"),
            public: Key(pair.public.try_into().expect("X25519 public key")),
        }
    }

    /// This PC's key from `%APPDATA%\lanshare\config\key[-profile].dat`,
    /// created on first use. If the file can't be read (e.g. it belongs to
    /// another Windows user), a new key replaces it and other devices will
    /// have to trust it again.
    pub fn load_or_create() -> Self {
        let path = crate::config::data_file("key", "dat");
        if let Some(path) = &path
            && let Ok(blob) = std::fs::read(path)
        {
            match unprotect(&blob, ENTROPY).and_then(|plain| Self::from_bytes(&plain)) {
                Some(identity) => return identity,
                None => log::warn!("couldn't read this PC's key; creating a new one"),
            }
        }
        let identity = Self::generate();
        match path {
            Some(path) => identity.save(&path),
            None => log::warn!("no APPDATA folder; this PC's key is not saved"),
        }
        identity
    }

    fn save(&self, path: &Path) {
        let mut plain = [0u8; 2 * KEY_LEN];
        plain[..KEY_LEN].copy_from_slice(&self.private);
        plain[KEY_LEN..].copy_from_slice(&self.public.0);
        let saved = protect(&plain, ENTROPY).and_then(|blob| {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).ok()?;
            }
            std::fs::write(path, blob).ok()
        });
        if saved.is_none() {
            log::warn!("couldn't save this PC's key to {}", path.display());
        }
    }

    fn from_bytes(plain: &[u8]) -> Option<Self> {
        if plain.len() != 2 * KEY_LEN {
            return None;
        }
        Some(Self {
            private: plain[..KEY_LEN].try_into().ok()?,
            public: Key(plain[KEY_LEN..].try_into().ok()?),
        })
    }
}

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    }
}

/// Encrypt for the current Windows user. `entropy` says what it is for: a
/// blob only opens with the same one.
pub(crate) fn protect(plain: &[u8], entropy: &[u8]) -> Option<Vec<u8>> {
    dpapi(plain, entropy, true)
}

pub(crate) fn unprotect(sealed: &[u8], entropy: &[u8]) -> Option<Vec<u8>> {
    dpapi(sealed, entropy, false)
}

fn dpapi(input: &[u8], entropy: &[u8], seal: bool) -> Option<Vec<u8>> {
    let data = blob(input);
    let entropy = blob(entropy);
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: the input blobs point at live slices; on success Windows
    // allocates `out` with LocalAlloc, which is copied and freed here.
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &data,
                std::ptr::null(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &data,
                std::ptr::null_mut(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip() {
        let sealed = protect(b"secret", ENTROPY).unwrap();
        assert_ne!(sealed, b"secret");
        assert_eq!(unprotect(&sealed, ENTROPY).unwrap(), b"secret");
        assert!(unprotect(&sealed, b"something else").is_none());
        assert!(unprotect(b"not a blob", ENTROPY).is_none());
    }

    #[test]
    fn key_bytes_round_trip() {
        let id = Identity::generate();
        let mut plain = id.private.to_vec();
        plain.extend_from_slice(&id.public.0);
        let back = Identity::from_bytes(&plain).unwrap();
        assert_eq!((back.private, back.public), (id.private, id.public));
    }
}
