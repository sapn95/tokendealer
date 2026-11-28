use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Instant, UNIX_EPOCH};

use crate::clients::ClientKind;
use crate::quota::Reading;
use std::sync::mpsc;

use super::files::*;
use super::keys::*;
use super::lock::*;
use super::sweep::*;
use super::*;

mod directory;
mod files;
mod keys;
mod records;
mod sweep;
mod updates;

/// A session id as a client really sends it.
const SESSION_ID: &str = "sess_7c7d5b8a-f68e-4dbc-9e70-121a867bc53b";

/// An instant to date files to; any value well in the past will do.
const THEN: Unix = 1_700_000_000;

/// How long a test lets an attempt on the lock run before it calls it
/// stuck. Far above the 250 ms bound, so that a slow machine cannot fail
/// a test, and still finite, so that a broken bound cannot hang one.
const STUCK: Duration = Duration::from_secs(10);

/// A truncated pins file, as a write cut short by a full disk leaves it.
const TORN_PINS: &str = "{\"dirs\": {\"/home/exa";

/// A fresh and empty state directory, made the way a first write makes
/// it, that disappears with the returned guard.
fn store() -> (tempfile::TempDir, Store) {
    let (dir, store) = unmade_store();
    create_dirs(store.root()).unwrap();
    (dir, store)
}

/// A store whose directory is not there yet, as on a machine nothing
/// was ever written on.
fn unmade_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state")).unwrap();
    (dir, store)
}

/// Set the modification time of a file, the way time passing would.
fn date(path: &Path, modified: Unix) {
    let time = UNIX_EPOCH + Duration::from_secs(modified.unsigned_abs());
    let file = OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

/// The names directly inside a directory, sorted.
fn names(dir: &Path) -> Vec<String> {
    sorted_names(dir)
        .unwrap()
        .unwrap()
        .iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

/// The permission bits of a path.
#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// The fault a store method reports for a key, taken from its error.
fn usage(result: Result<()>) -> String {
    match result {
        Err(Error::Usage(text)) => text,
        other => panic!("expected a usage error, got {other:?}"),
    }
}

/// The kind of the I/O error a store method failed with, and the path the
/// error names.
fn io_fault<T: std::fmt::Debug>(result: Result<T>) -> (io::ErrorKind, PathBuf) {
    match result {
        Err(Error::Io { path, source }) => (source.kind(), path),
        other => panic!("expected an I/O error, got {other:?}"),
    }
}

/// Put `content` where the pins file belongs, bypassing the store, the
/// way damage from outside arrives.
fn plant_pins(store: &Store, content: &str) -> PathBuf {
    let path = store.root().join(PINS);
    fs::write(&path, content).unwrap();
    path
}

/// Put `content` where the record of [`SESSION_ID`] of Kiro belongs.
fn plant_session(store: &Store, content: &str) -> PathBuf {
    let folder = store.root().join("sessions").join("kiro");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{SESSION_ID}.json"));
    fs::write(&path, content).unwrap();
    path
}

/// Hold the lock of the store the way another process would: through a
/// file handle of its own, until the handle is dropped.
fn hold(store: &Store) -> File {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(store.root().join(LOCK_FILE))
        .unwrap();
    file.lock().unwrap();
    file
}

/// Run `attempt` while somebody else holds the lock of the store for
/// `held_for` and then lets it go. Returns what it returned and how long
/// it took.
fn while_held_for<R: Send>(
    store: &Store,
    held_for: Duration,
    attempt: impl FnOnce() -> R + Send,
) -> (R, Duration) {
    let held = hold(store);
    let started = Instant::now();
    thread::scope(|scope| {
        let attempt = scope.spawn(move || (attempt(), started.elapsed()));
        thread::sleep(held_for);
        drop(held);
        attempt.join().unwrap()
    })
}

/// Run `attempt` while somebody else holds the lock of the store. Returns
/// what it returned and how long it took.
fn while_held<R: Send>(store: &Store, attempt: impl FnOnce() -> R + Send) -> (R, Duration) {
    let held = hold(store);
    let (send, receive) = mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(move || {
            let started = Instant::now();
            let outcome = attempt();
            let _ = send.send((outcome, started.elapsed()));
        });
        let outcome = receive.recv_timeout(STUCK);
        // Released before the verdict: an attempt that waits without a
        // bound can then end, and the test fails instead of hanging.
        drop(held);
        outcome.expect("the attempt was still waiting for the lock")
    })
}

/// Add one to the stored counter. An update that found the lock too busy
/// has changed nothing and is tried again, so every call counts once.
fn increment(store: &Store) {
    loop {
        match store.update_strict("count.json", |n: &mut u64| *n += 1) {
            Ok(()) => return,
            Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::TimedOut => {}
            Err(other) => panic!("{other}"),
        }
    }
}

/// A session directory with one record and one temporary file left next
/// to it, both last modified at `modified`. Returns the directory.
fn folder_with_leftover(store: &Store, modified: Unix) -> PathBuf {
    store
        .write("sessions/kiro/kept.json", &Session::default())
        .unwrap();
    let folder = store.root().join("sessions").join("kiro");
    let leftover = folder.join("kept.json.4711.0.1700000000000000000.tmp");
    fs::write(&leftover, "{\"half").unwrap();
    date(&leftover, modified);
    date(&folder.join("kept.json"), modified);
    folder
}

/// Every Windows device name the contract lists: the four without a
/// number, and `COM` and `LPT` with each digit from 1 to 9.
fn device_names() -> Vec<String> {
    let numbered = ["COM", "LPT"]
        .into_iter()
        .flat_map(|device| (1..=9).map(move |number| format!("{device}{number}")));
    ["CON", "PRN", "AUX", "NUL"]
        .into_iter()
        .map(str::to_string)
        .chain(numbered)
        .collect()
}
