//! The Android Keystore, which encrypts this phone's key file: only Kotlin can
//! reach it. See `src/secure/identity.rs`.

use std::fmt;

#[derive(Debug, uniffi::Error)]
pub enum KeySealerError {
    /// For good: the Keystore's key is gone or doesn't fit.
    Lost,
    /// It may work next time.
    Unavailable,
}

impl fmt::Display for KeySealerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            KeySealerError::Lost => "the key is gone",
            KeySealerError::Unavailable => "the Keystore doesn't answer",
        })
    }
}

impl std::error::Error for KeySealerError {}

/// An exception Kotlin didn't expect.
impl From<uniffi::UnexpectedUniFFICallbackError> for KeySealerError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        KeySealerError::Unavailable
    }
}

/// Implemented in Kotlin. Called while the engine starts.
#[uniffi::export(with_foreign)]
pub trait KeySealer: Send + Sync {
    fn seal(&self, plain: Vec<u8>) -> Result<Vec<u8>, KeySealerError>;
    fn unseal(&self, sealed: Vec<u8>) -> Result<Vec<u8>, KeySealerError>;
}

#[cfg(target_os = "android")]
pub struct Sealer(pub std::sync::Arc<dyn KeySealer>);

#[cfg(target_os = "android")]
impl wireferry::secure::KeySealer for Sealer {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        self.0.seal(plain.to_vec()).ok()
    }

    fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, wireferry::secure::Unsealed> {
        use wireferry::secure::Unsealed;
        self.0.unseal(sealed.to_vec()).map_err(|error| match error {
            KeySealerError::Lost => Unsealed::Lost,
            KeySealerError::Unavailable => Unsealed::Unavailable,
        })
    }
}
