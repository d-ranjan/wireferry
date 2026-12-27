//! Android's list of the files in shared storage. Creating a file by its path
//! adds it to that list, which takes longer than writing a small one; adding
//! many at once is much faster (`docs/android.md#receiving`).

use std::io::{self, Write};
use std::path::PathBuf;

/// Implemented by the app: only an app's `ContentResolver` can do this.
pub trait MediaList: Send + Sync {
    /// Adds files that don't exist yet, and gives the URI of each, in the
    /// same order. `None`: that one can only be created by its path.
    fn register(&self, paths: &[PathBuf]) -> Vec<Option<String>>;
    /// Creates a registered file. It is complete when this is dropped.
    fn create(&self, uri: &str) -> io::Result<Box<dyn Write + Send>>;
    /// Takes files out of the list again that were never created.
    fn forget(&self, paths: &[PathBuf]);
}
