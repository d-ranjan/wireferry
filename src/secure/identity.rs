//! This device's key pair. Windows stores it encrypted with DPAPI (current
//! user); Android encrypted with a key that never leaves the Android Keystore,
//! in the app's private storage; Linux and macOS as plain bytes in a file only
//! this user can read.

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

/// Starts a key file the [`KeySealer`] encrypted. One without it is from before
/// 0.2.5: the 64 plain bytes.
#[cfg(any(target_os = "android", test))]
const SEALED: &[u8] = b"WFSEALED";

/// The Android Keystore, reached through Kotlin.
#[cfg(any(target_os = "android", test))]
pub trait KeySealer: Send + Sync {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>>;
    fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, Unsealed>;
}

/// Why a sealed key can't be opened.
#[cfg(any(target_os = "android", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsealed {
    /// For good: the Keystore's key is gone or doesn't fit.
    Lost,
    /// It may work next time.
    Unavailable,
}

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
    #[cfg(target_os = "android")]
    pub fn load_or_create() -> Self {
        match (
            crate::config::data_file("key", "dat"),
            crate::platform::key_sealer(),
        ) {
            (Some(path), Some(sealer)) => Self::load_sealed(&path, sealer),
            _ => {
                log::warn!("nowhere to save this device's key; it is not saved");
                Self::generate()
            }
        }
    }

    #[cfg(any(target_os = "android", test))]
    fn load_sealed(path: &Path, sealer: &dyn KeySealer) -> Self {
        if let Ok(file) = std::fs::read(path) {
            let Some(sealed) = file.strip_prefix(SEALED) else {
                if let Some(identity) = Self::from_bytes(&file) {
                    identity.save_sealed(path, sealer);
                    return identity;
                }
                log::warn!("couldn't read this device's key; creating a new one");
                return Self::create_sealed(path, sealer);
            };
            match sealer.unseal(sealed) {
                Ok(plain) => {
                    if let Some(identity) = Self::from_bytes(&plain) {
                        return identity;
                    }
                }
                Err(Unsealed::Lost) => {}
                // The saved key stays as it is, for the next start.
                Err(Unsealed::Unavailable) => {
                    log::warn!("couldn't open this device's key now; using another until restart");
                    return Self::generate();
                }
            }
            log::warn!("couldn't open this device's key; creating a new one");
        }
        Self::create_sealed(path, sealer)
    }

    #[cfg(any(target_os = "android", test))]
    fn create_sealed(path: &Path, sealer: &dyn KeySealer) -> Self {
        let identity = Self::generate();
        identity.save_sealed(path, sealer);
        identity
    }

    /// Plain when the Keystore doesn't work on this phone: a device that gets a
    /// new key at every start would have to be confirmed every time.
    #[cfg(any(target_os = "android", test))]
    fn save_sealed(&self, path: &Path, sealer: &dyn KeySealer) {
        let plain = self.to_bytes();
        // Opened once before it replaces the plain one.
        let sealed = sealer
            .seal(&plain)
            .filter(|sealed| sealer.unseal(sealed).is_ok_and(|back| back == plain));
        let file = match sealed {
            Some(sealed) => [SEALED, &sealed].concat(),
            None => {
                log::warn!("the Android Keystore can't protect this device's key");
                plain.to_vec()
            }
        };
        // Renamed into place, so a crash never leaves half a key.
        let part = path.with_extension("part");
        if let Err(e) = write_private(&part, &file).and_then(|()| std::fs::rename(&part, path)) {
            log::warn!("couldn't save this device's key to {}: {e}", path.display());
        }
    }

    /// From `key[-profile].dat` next to the config. If it can't be read (it
    /// belongs to another Windows user), a new key replaces it, which the
    /// other PCs have to confirm.
    #[cfg(not(target_os = "android"))]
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

    fn to_bytes(&self) -> [u8; 2 * KEY_LEN] {
        let mut plain = [0u8; 2 * KEY_LEN];
        plain[..KEY_LEN].copy_from_slice(&self.private);
        plain[KEY_LEN..].copy_from_slice(&self.public.0);
        plain
    }

    #[cfg(not(target_os = "android"))]
    fn save(&self, path: &Path) {
        let saved = seal(&self.to_bytes()).and_then(|blob| write_private(path, &blob).ok());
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
#[cfg(all(unix, not(target_os = "android")))]
fn seal(plain: &[u8]) -> Option<Vec<u8>> {
    Some(plain.to_vec())
}

#[cfg(all(unix, not(target_os = "android")))]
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
        let back = Identity::from_bytes(&id.to_bytes()).unwrap();
        assert_eq!((back.private, back.public), (id.private, id.public));
    }

    /// Stands in for the Android Keystore: turns every bit around.
    struct Flip {
        works: bool,
        opens: Result<(), Unsealed>,
    }

    const WORKING: Flip = Flip {
        works: true,
        opens: Ok(()),
    };

    impl KeySealer for Flip {
        fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
            self.works.then(|| plain.iter().map(|byte| !byte).collect())
        }

        fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, Unsealed> {
            self.opens?;
            Ok(sealed.iter().map(|byte| !byte).collect())
        }
    }

    #[test]
    fn a_plain_key_from_before_is_sealed_and_stays_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.dat");
        let old = Identity::generate();
        std::fs::write(&path, old.to_bytes()).unwrap();

        assert_eq!(Identity::load_sealed(&path, &WORKING).public, old.public);
        let file = std::fs::read(&path).unwrap();
        assert!(file.starts_with(SEALED));
        assert!(!file.windows(KEY_LEN).any(|part| part == old.private));
        assert_eq!(Identity::load_sealed(&path, &WORKING).public, old.public);
    }

    #[test]
    fn a_new_key_is_sealed_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.dat");
        let first = Identity::load_sealed(&path, &WORKING);
        assert!(std::fs::read(&path).unwrap().starts_with(SEALED));
        assert_eq!(Identity::load_sealed(&path, &WORKING).public, first.public);
    }

    #[test]
    fn a_key_that_cannot_be_opened_now_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.dat");
        let first = Identity::load_sealed(&path, &WORKING);
        let busy = Flip {
            works: true,
            opens: Err(Unsealed::Unavailable),
        };
        assert_ne!(Identity::load_sealed(&path, &busy).public, first.public);
        assert_eq!(Identity::load_sealed(&path, &WORKING).public, first.public);
    }

    #[test]
    fn a_lost_key_is_replaced_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.dat");
        let first = Identity::load_sealed(&path, &WORKING);
        let lost = Flip {
            works: true,
            opens: Err(Unsealed::Lost),
        };
        let second = Identity::load_sealed(&path, &lost);
        assert_ne!(second.public, first.public);
        assert_eq!(Identity::load_sealed(&path, &WORKING).public, second.public);
    }

    #[test]
    fn without_a_working_keystore_the_key_is_kept_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.dat");
        let broken = Flip {
            works: false,
            opens: Err(Unsealed::Unavailable),
        };
        let first = Identity::load_sealed(&path, &broken);
        assert_eq!(Identity::load_sealed(&path, &broken).public, first.public);
        // Sealed as soon as it works.
        assert_eq!(Identity::load_sealed(&path, &WORKING).public, first.public);
        assert!(std::fs::read(&path).unwrap().starts_with(SEALED));
    }
}
