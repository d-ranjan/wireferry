//! What was picked for sending, read through Kotlin: only an app's
//! `ContentResolver` can open a `content://` URI (`docs/android.md`).

use std::fmt;
use std::fs::File;
use std::io;
use std::sync::Arc;

use wireferry::picked::{PickedFiles, PickedItem};

#[derive(uniffi::Record)]
pub struct Picked {
    pub uri: String,
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub modified_ms: Option<i64>,
}

#[derive(Debug, uniffi::Error)]
pub enum PickedError {
    /// Android no longer lets the app read it, or it is gone.
    Gone,
    Failed {
        reason: String,
    },
}

impl fmt::Display for PickedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PickedError::Gone => f.write_str("it can't be read any more"),
            PickedError::Failed { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for PickedError {}

/// An exception Kotlin didn't expect.
impl From<uniffi::UnexpectedUniFFICallbackError> for PickedError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        PickedError::Failed { reason: e.reason }
    }
}

/// Implemented in Kotlin. Called from the engine's sending threads, which
/// may wait for it.
#[uniffi::export(with_foreign)]
pub trait PickedReader: Send + Sync {
    fn describe(&self, uri: String) -> Result<Picked, PickedError>;
    /// What is directly in a folder.
    fn list(&self, uri: String) -> Result<Vec<Picked>, PickedError>;
    /// An open file descriptor, which is the engine's to close.
    fn open(&self, uri: String) -> Result<i32, PickedError>;
}

pub struct Reader(pub Arc<dyn PickedReader>);

impl PickedFiles for Reader {
    fn describe(&self, uri: &str) -> io::Result<PickedItem> {
        self.0.describe(uri.into()).map(item).map_err(error)
    }

    fn list(&self, uri: &str) -> io::Result<Vec<PickedItem>> {
        let list = self.0.list(uri.into()).map_err(error)?;
        Ok(list.into_iter().map(item).collect())
    }

    fn open(&self, uri: &str) -> io::Result<File> {
        let fd = self.0.open(uri.into()).map_err(error)?;
        file(fd)
    }
}

fn item(p: Picked) -> PickedItem {
    PickedItem {
        uri: p.uri,
        name: p.name,
        dir: p.dir,
        size: p.size,
        modified: p.modified_ms,
    }
}

pub(crate) fn error(e: PickedError) -> io::Error {
    let kind = match e {
        PickedError::Gone => io::ErrorKind::PermissionDenied,
        PickedError::Failed { .. } => io::ErrorKind::Other,
    };
    io::Error::new(kind, e)
}

#[cfg(unix)]
pub(crate) fn file(fd: i32) -> io::Result<File> {
    use std::os::fd::FromRawFd;
    if fd < 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // SAFETY: Kotlin detached it, so nothing else uses or closes it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// The bridge's tests run on Windows too.
#[cfg(not(unix))]
pub(crate) fn file(_: i32) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}
