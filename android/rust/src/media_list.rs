//! Adding received files to Android's list, through Kotlin: only an app's
//! `ContentResolver` can do that (`docs/android.md#receiving`).

use std::fs::File;
use std::io::{self, Write};
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::sync::Arc;

use wireferry::media_list::MediaList;

use crate::PickedError;
use crate::path_string;
use crate::picked;

/// Implemented in Kotlin. Called from the engine's receiving threads, which
/// may wait for it.
#[uniffi::export(with_foreign)]
pub trait FileRegister: Send + Sync {
    /// For each path its URI, or nothing if Android didn't take exactly it.
    fn register(&self, paths: Vec<String>) -> Vec<Option<String>>;
    /// Creates a registered file: an open file descriptor, which Kotlin
    /// closes in `finish`.
    fn create(&self, uri: String) -> Result<i32, PickedError>;
    fn finish(&self, fd: i32);
    fn forget(&self, paths: Vec<String>);
}

pub struct Register(pub Arc<dyn FileRegister>);

impl MediaList for Register {
    fn register(&self, paths: &[PathBuf]) -> Vec<Option<String>> {
        self.0
            .register(paths.iter().map(|p| path_string(p)).collect())
    }

    fn create(&self, uri: &str) -> io::Result<Box<dyn Write + Send>> {
        let fd = self.0.create(uri.into()).map_err(picked::error)?;
        Ok(Box::new(Created {
            file: ManuallyDrop::new(picked::file(fd)?),
            fd,
            register: self.0.clone(),
        }))
    }

    fn forget(&self, paths: &[PathBuf]) {
        self.0
            .forget(paths.iter().map(|p| path_string(p)).collect());
    }
}

/// Closed by Kotlin, so that Android looks at the file once it is written.
struct Created {
    file: ManuallyDrop<File>,
    fd: i32,
    register: Arc<dyn FileRegister>,
}

impl Write for Created {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Drop for Created {
    fn drop(&mut self) {
        self.register.finish(self.fd);
    }
}
