//! This device's key pair. Windows stores it encrypted with DPAPI (current
//! user); Android as plain bytes in the app's private storage, which only
//! this app can read and the phone encrypts with its screen lock; Linux as
//! plain bytes in a file only this user can read.

use std::path::Path;

#[cfg(windows)]
use windows_sys::Win32::Foundation::LocalFree;
#[cfg(windows)]
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

use super::{KEY_LEN, Key, builder};

/// Mixed into DPAPI, so other programs' DPAPI blobs can't be passed off as ours.
#[cfg(windows)]
const ENTROPY: &[u8] = b"LANShare identity key";

/// The public key is what other devices remember.
#[derive(Clone)]
pub struct Identity {
    pub(crate) private: [u8; KEY_LEN],
    pub public: Key,
}

impl Identity {
    /// Kept in memory only.
    pub fn generate() -> Self {
        let pair = builder()
            .generate_keypair()
            .expect("the built-in Noise resolver always has X25519 and an RNG");
        Self {
            private: pair.private.try_into().expect("X25519 private key"),
            public: Key(pair.public.try_into().expect("X25519 public key")),
        }
    }

    /// From `key[-profile].dat` next to the config. If it can't be read (it
    /// belongs to another Windows user), a new key replaces it, which the
    /// other PCs have to confirm.
    pub fn load_or_create() -> Self {
        let path = crate::config::data_file("key", "dat");
        if let Some(path) = &path
            && let Ok(blob) = std::fs::read(path)
        {
            match unseal(&blob).and_then(|plain| Self::from_bytes(&plain)) {
                Some(identity) => return identity,
                None => log::warn!("couldn't read this PC's key; creating a new one"),
            }
        }
        let identity = Self::generate();
        match path {
            Some(path) => identity.save(&path),
            None => log::warn!("nowhere to save this device's key; it is not saved"),
        }
        identity
    }

    fn save(&self, path: &Path) {
        let mut plain = [0u8; 2 * KEY_LEN];
        plain[..KEY_LEN].copy_from_slice(&self.private);
        plain[KEY_LEN..].copy_from_slice(&self.public.0);
        let saved = seal(&plain).and_then(|blob| write_private(path, &blob).ok());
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

#[cfg(windows)]
fn seal(plain: &[u8]) -> Option<Vec<u8>> {
    protect(plain, ENTROPY)
}

#[cfg(windows)]
fn unseal(sealed: &[u8]) -> Option<Vec<u8>> {
    unprotect(sealed, ENTROPY)
}

/// The file itself is private: see [`write_private`].
#[cfg(unix)]
fn seal(plain: &[u8]) -> Option<Vec<u8>> {
    Some(plain.to_vec())
}

#[cfg(unix)]
fn unseal(sealed: &[u8]) -> Option<Vec<u8>> {
    Some(sealed.to_vec())
}

/// Readable by this user only (and its folder too), like `ssh` keeps its keys.
#[cfg(unix)]
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(data)
}

#[cfg(windows)]
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, data)
}

#[cfg(windows)]
fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    }
}

/// Encrypt for the current Windows user. `entropy` says what it is for: a
/// blob only opens with the same one.
#[cfg(windows)]
fn protect(plain: &[u8], entropy: &[u8]) -> Option<Vec<u8>> {
    dpapi(plain, entropy, true)
}

#[cfg(windows)]
fn unprotect(sealed: &[u8], entropy: &[u8]) -> Option<Vec<u8>> {
    dpapi(sealed, entropy, false)
}

#[cfg(windows)]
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

    #[cfg(windows)]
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
