//! Removing records nobody touched, and temporary files nobody owns.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::Store;
use super::files::{TEMP_EXTENSION, has_extension};
use crate::error::{Error, Result};
use crate::time::Unix;

/// The age in seconds from which [`Store::sweep`] removes a temporary file.
/// A write takes milliseconds, so a temporary file this old has no writer.
pub(super) const TEMP_MAX_AGE_SECS: i64 = 3_600;

impl Store {
    /// [`Store::sweep`] with the current time handed in, so that the age of a
    /// temporary file can be tested without waiting for it.
    ///
    /// A prompt renews its session record under the lock, so what looks
    /// expired is removed under the lock as well, and only once its age has
    /// been looked at again there: a record renewed between the two looks
    /// stays. A directory with nothing expired in it takes no lock. When the
    /// lock cannot be had, nothing is removed and the error is that of
    /// [`Store::update_strict`].
    pub(super) fn sweep_at(&self, dir_key: &str, older_than: Unix, now: Unix) -> Result<usize> {
        let dir = self.path(dir_key)?;
        let Some(names) = sorted_names(&dir)? else {
            return Ok(0);
        };
        let temp_older_than = now.saturating_sub(TEMP_MAX_AGE_SECS);
        let bound = |is_temp: bool| if is_temp { temp_older_than } else { older_than };
        let mut expiring = Vec::new();
        for name in names {
            let path = dir.join(name);
            let is_temp = has_extension(&path, TEMP_EXTENSION);
            if expired(&path, bound(is_temp))? {
                expiring.push((path, is_temp));
            }
        }
        if expiring.is_empty() {
            return Ok(0);
        }
        let _lock = self.lock()?;
        let mut deleted = 0;
        for (path, is_temp) in expiring {
            if expired(&path, bound(is_temp))? && remove(&path)? && !is_temp {
                deleted += 1;
            }
        }
        Ok(deleted)
    }
}

/// The names inside `dir`, or `None` if there is no such directory. Sorted,
/// so that what a sweep does first does not depend on the file system.
pub(super) fn sorted_names(dir: &Path) -> Result<Option<Vec<OsString>>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(Error::io(dir, source)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| Error::io(dir, source))?;
        names.push(entry.file_name());
    }
    names.sort();
    Ok(Some(names))
}

/// Whether `path` is a plain file last modified before `older_than`. A
/// directory or a link is never expired, and neither is a file that has
/// vanished since it was listed.
pub(super) fn expired(path: &Path, older_than: Unix) -> Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(source) => return Err(Error::io(path, source)),
    };
    if !meta.is_file() {
        return Ok(false);
    }
    let modified = meta.modified().map_err(|source| Error::io(path, source))?;
    Ok(unix_seconds(modified) < older_than)
}

/// Delete a file. Returns whether this call deleted it; a file that another
/// sweep removed first is not an error.
pub(super) fn remove(path: &Path) -> Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(Error::io(path, source)),
    }
}

/// A file system time as whole seconds since the epoch; negative before it.
pub(super) fn unix_seconds(time: SystemTime) -> Unix {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_secs()).map_or(i64::MIN, |secs| -secs),
    }
}
