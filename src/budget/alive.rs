//! Telling a run that is under way from one whose process is gone.
//!
//! A run holds a lock on a file of its own for as long as its process lives.
//! The system releases the lock when the process ends, however it ends, so
//! nobody has to compare process ids, which are handed out again.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// The directory of the lock files, below the state directory.
const RUNS_DIR: &str = "runs";

/// The mark of a run under way. Dropping it takes the file away.
#[derive(Debug)]
pub(super) struct Alive {
    /// The locked file.
    file: Option<File>,
    /// Where it lies.
    path: PathBuf,
}

/// The lock file of the run `id` below the state directory `root`. The id is
/// made by this program and holds hex digits and hyphens only.
fn lock_file(root: &Path, id: &str) -> PathBuf {
    root.join(RUNS_DIR)
        .join(format!("{}.lock", crate::store::safe_name(id)))
}

impl Alive {
    /// Mark the run `id` as under way.
    pub(super) fn mark(root: &Path, id: &str) -> Result<Self> {
        let path = lock_file(root, id);
        let failed = |source| Error::io(&path, source);
        fs::create_dir_all(root.join(RUNS_DIR)).map_err(failed)?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(failed)?;
        file.lock().map_err(failed)?;
        Ok(Self {
            file: Some(file),
            path,
        })
    }
}

impl Drop for Alive {
    /// Release the lock, then remove the file: Windows removes no open file.
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = fs::remove_file(&self.path);
    }
}

/// Whether the process of the run `id` is gone: its file is missing, or
/// nobody holds the lock on it. The file of a gone run is removed. Where the
/// lock cannot be asked for, the run counts as under way.
pub(super) fn is_gone(root: &Path, id: &str) -> bool {
    let path = lock_file(root, id);
    let file = match OpenOptions::new().write(true).open(&path) {
        Ok(file) => file,
        Err(error) => return error.kind() == std::io::ErrorKind::NotFound,
    };
    match file.try_lock() {
        Ok(()) => {
            drop(file);
            let _ = fs::remove_file(&path);
            true
        }
        Err(TryLockError::WouldBlock | TryLockError::Error(_)) => false,
    }
}
