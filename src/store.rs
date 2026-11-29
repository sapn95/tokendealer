//! The state directory: small JSON files, written whole.
//!
//! Hooks of several sessions run at the same time, so every write goes to a
//! temporary file in the same directory and is renamed into place, and every
//! read-modify-write holds the one lock of the store. There is no daemon and
//! no database.
//!
//! Two kinds of state live here. Readings and scan caches can be deleted and
//! come back; pins cannot. So there are two ways to read:
//!
//! - **Lenient**, for what comes back: [`Store::read`] takes a file that
//!   does not parse for a missing one, and [`Store::write`] writes over it.
//! - **Strict**, for what the user decided, the pins and the session records:
//!   [`Store::read_strict`] and [`Store::update_strict`] report a file that is
//!   there but cannot be read, and never write over it. Otherwise one damaged
//!   file would silently turn "pinned to work" into "not pinned". The same
//!   holds for the directory itself: where a file or a link that leads
//!   nowhere stands in its place, the pins cannot be told, and a strict read
//!   says so instead of answering "nothing is pinned".
//!
//! Opening the store touches nothing. A hook decides on what it can read,
//! and must be able to do so in a home directory that takes no write; the
//! directory is created by the first write.
//!
//! Two kinds of helper files can appear. `.lock` in the root is empty and
//! only ever locked: it is created by the first update, never deleted and
//! never swept, because a lock that is deleted under a running process lets
//! two writers lock two different files. `x.json.<pid>.<n>.<time>.tmp` exists
//! next to `x.json` for the moment between writing and renaming. A writer
//! that is killed in that moment leaves its `.tmp` file behind; nothing reads
//! it, and [`Store::sweep`] removes it from the directory it sweeps once it
//! is an hour old. The directories of session records are swept, one per
//! session start; a file left next to a reading, a scan cache or the pins
//! stays until somebody removes it.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, Result};
use crate::time::{self, Unix};

mod files;
mod keys;
mod lock;
mod records;
mod sweep;

pub use keys::{reading_key, safe_name, session_key, sessions_dir};
pub use lock::PATIENT_LOCK_WAIT;
pub use records::{OVERRIDES_LOG, PINS, Pins, SESSION_TTL_DAYS, Session};

use files::{append_line, invalid, load, load_strict, save, save_strict};
use keys::key_fault;
use lock::{LOCK_WAIT, acquire};

/// A handle on the state directory.
#[derive(Debug, Clone)]
pub struct Store {
    /// The state directory; every key is a path below it.
    root: PathBuf,
    /// How long an update waits for the lock.
    lock_wait: Duration,
}

impl Store {
    /// A handle on the state directory `root`. Nothing is created, read or
    /// checked: a missing directory reads as empty state, and the first
    /// write creates it, on Unix readable by its owner only. A hook must be
    /// able to decide where the directory cannot be made.
    ///
    /// This cannot fail. It still returns a `Result` because the tests of
    /// the client adapters, which are not this module's to change, unwrap
    /// what it returns; once they stop, the plain `Store` is the honest type.
    ///
    /// An update waits 250 ms for the lock, as a hook must; see
    /// [`Store::patient`] for a command a person started.
    pub fn open(root: &Path) -> Result<Store> {
        Ok(Store {
            root: root.to_path_buf(),
            lock_wait: LOCK_WAIT,
        })
    }

    /// The same store for a command a person started: an update waits
    /// [`PATIENT_LOCK_WAIT`] for the lock instead of 250 ms.
    #[must_use]
    pub fn patient(self) -> Store {
        Store {
            lock_wait: PATIENT_LOCK_WAIT,
            ..self
        }
    }

    /// How long an update waits for the lock.
    pub fn lock_wait(&self) -> Duration {
        self.lock_wait
    }

    /// The directory itself.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Read a JSON file below the root that can be rebuilt: a reading, a scan
    /// cache. `key` is a relative path with forward slashes, built from
    /// constants and [`safe_name`] results only. A missing file, a file that
    /// does not parse and one larger than 32 MiB are all `Ok(None)`. The bound
    /// is far above that of [`Store::read_strict`], because a scan cache
    /// grows with the usage it has seen.
    ///
    /// This and every other method refuses a malformed key with
    /// [`Error::Usage`] before anything touches the disk: a key that is empty,
    /// absolute, contains a backslash, a colon or a NUL, has a component that
    /// is empty or made only of dots, or names the lock file, in any letter case.
    pub fn read<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        load(&self.path(key)?)
    }

    /// Read a JSON file below the root that holds a decision of the user: the
    /// pins, a session record. A missing file is `Ok(None)`. A file that is
    /// there but does not parse, or is larger than 1 MiB, is [`Error::Io`] of
    /// the kind `InvalidData`: the caller must not go on as if nothing had
    /// been decided. So is a file that is missing because the state
    /// directory itself cannot be one: a file stands in its place, or a link
    /// that leads nowhere.
    pub fn read_strict<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let found = load_strict(&self.path(key)?)?;
        match self.root_fault().filter(|_| found.is_none()) {
            Some(fault) => Err(invalid(&self.root, fault.to_string())),
            None => Ok(found),
        }
    }

    /// What stands where the state directory should be, when that is
    /// something that can never hold state: a file, or a link that leads
    /// nowhere. `None` for a directory, and for nothing at all, which is the
    /// state of a machine nothing was ever decided on.
    ///
    /// A missing file below such a root is not "nothing was decided": the
    /// link may lead to a volume that is not mounted, with the pins on it.
    /// The systems disagree on what opening a file below a file says, so the
    /// root is looked at itself, and only when a file was not found.
    fn root_fault(&self) -> Option<&'static str> {
        let Ok(found) = fs::symlink_metadata(&self.root) else {
            return None;
        };
        if found.is_dir() {
            return None;
        }
        match fs::metadata(&self.root) {
            Ok(target) if target.is_dir() => None,
            Ok(_) => Some("is not a directory"),
            Err(_) => Some("is a link that leads nowhere"),
        }
    }

    /// Write a JSON file below the root, replacing it in one step. Parent
    /// directories are created; on Unix the file is readable by its owner only.
    pub fn write<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        save(&self.path(key)?, value)
    }

    /// Read a JSON file that holds a decision of the user, let `change` alter
    /// it, and write it back, all under the lock of the store so that two
    /// processes cannot lose each other's change. Returns what `change`
    /// returned.
    ///
    /// Only a missing file starts from `T::default()`. A file that is there
    /// but does not parse, or is larger than 1 MiB, is [`Error::Io`] of the
    /// kind `InvalidData`; `change` does not run and the file stays as it
    /// is, for the user to repair or remove. So is a result that is larger
    /// than 1 MiB as written, which a strict read would refuse: the change is
    /// then not written and the file stays as it was.
    ///
    /// The lock is waited for 250 ms at most, or [`PATIENT_LOCK_WAIT`] in a
    /// [`Store::patient`] store; after that the update fails with
    /// [`Error::Io`] of the kind `TimedOut` and `change` has not run.
    /// `change` must not update the store itself: the lock is held while it
    /// runs, and the inner update would only time out. The key is checked
    /// before the lock is taken, so a refused key leaves no lock file behind.
    pub fn update_strict<T, R>(&self, key: &str, change: impl FnOnce(&mut T) -> R) -> Result<R>
    where
        T: Default + Serialize + DeserializeOwned,
    {
        let path = self.path(key)?;
        let _lock = self.lock()?;
        let mut value = load_strict(&path)?.unwrap_or_default();
        let result = change(&mut value);
        save_strict(&path, &value)?;
        Ok(result)
    }

    /// Add one line to the log `key`, a plain text file below the root that
    /// is only ever added to. On Unix the file is readable by its owner only.
    /// A log above one MiB is moved to `<key>.1` first, replacing an older
    /// one there. The caller makes the line: it must hold no newline, and no
    /// text from a prompt or a tool input. The size check, the move and the
    /// write happen under the lock of the store, which is waited for as in
    /// [`Store::update_strict`].
    pub fn append(&self, key: &str, line: &str) -> Result<()> {
        let path = self.path(key)?;
        let _lock = self.lock()?;
        append_line(&path, line)
    }

    /// Delete the records directly inside the directory `dir_key` that were
    /// last modified before `older_than`, and the temporary files there that
    /// are older than one hour; nothing else. Returns how many records were
    /// deleted. A missing directory is zero.
    ///
    /// A record is a plain file that is not a temporary file. Directories and
    /// links stay. A temporary file goes by its own age alone, whatever
    /// `older_than` is, and is not counted.
    pub fn sweep(&self, dir_key: &str, older_than: Unix) -> Result<usize> {
        self.sweep_at(dir_key, older_than, time::now())
    }

    /// Take the lock of the store: one for all files, so that there is no
    /// lock file next to a record that a sweep could take away. It is released
    /// when the returned handle is dropped.
    fn lock(&self) -> Result<File> {
        acquire(&self.root, self.lock_wait)
    }

    /// The path a key stands for. This is the one place where text turns into
    /// a path below the root, so it is also where a malformed key is refused.
    fn path(&self, key: &str) -> Result<PathBuf> {
        if let Some(fault) = key_fault(key) {
            return Err(Error::Usage(format!("state key {key:?} {fault}")));
        }
        Ok(key
            .split('/')
            .fold(self.root.clone(), |path, part| path.join(part)))
    }
}

#[cfg(test)]
mod tests;
