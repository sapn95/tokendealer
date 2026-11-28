//! The one lock of the store, taken by every read-modify-write.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use super::files::{create_dirs, private};
use crate::error::{Error, Result};

/// The file in the root whose lock guards every read-modify-write.
pub(super) const LOCK_FILE: &str = ".lock";

/// How long an update waits for the lock before it gives up, in a hook or
/// the status line. A hook must answer within milliseconds, so one stuck
/// process may cost every other hook this much and no more.
pub(super) const LOCK_WAIT: Duration = Duration::from_millis(250);

/// How long an update waits for the lock in a command a person started:
/// `profile set`, `run` and the others. Nobody is held up by a few seconds
/// there, and a pin that fails because a hook was writing in that moment
/// would have to be typed again.
pub const PATIENT_LOCK_WAIT: Duration = Duration::from_secs(5);

/// How long an update sleeps between two attempts to take the lock.
pub(super) const LOCK_RETRY: Duration = Duration::from_millis(5);

/// Take the exclusive lock on the lock file of the store directory `root`,
/// creating the directory and the file if they are not there, and return the
/// handle that holds it. The operating system releases
/// the lock when the handle is closed, also when the process dies, so a
/// crashed holder never has to be cleaned up after.
///
/// The lock is tried, not waited for: while another holder has it, the
/// attempt is repeated after a short sleep until `wait` has passed, and then
/// fails with [`Error::Io`] of the kind `TimedOut`. A blocking wait would
/// hang every hook behind one stuck process.
pub(super) fn acquire(root: &Path, wait: Duration) -> Result<File> {
    create_dirs(root)?;
    let path = &root.join(LOCK_FILE);
    let file = private(OpenOptions::new().write(true).create(true).truncate(false))
        .open(path)
        .map_err(|source| Error::io(path, source))?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(source)) => return Err(Error::io(path, source)),
            Err(TryLockError::WouldBlock) => match pause(started.elapsed(), wait) {
                Some(pause) => thread::sleep(pause),
                None => return Err(Error::io(path, still_locked(wait))),
            },
        }
    }
}

/// How long to sleep before the next attempt to take a lock that has been
/// waited for `waited` already, or `None` once `wait` is used up. The last
/// sleep is cut short, so that the whole wait ends on time.
pub(super) fn pause(waited: Duration, wait: Duration) -> Option<Duration> {
    let rest = wait.checked_sub(waited).filter(|rest| !rest.is_zero())?;
    Some(rest.min(LOCK_RETRY))
}

/// The error of an update that gave up waiting for the lock after `wait`.
fn still_locked(wait: Duration) -> io::Error {
    let text = format!("still locked after {} ms", wait.as_millis());
    io::Error::new(io::ErrorKind::TimedOut, text)
}
