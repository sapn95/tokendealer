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

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::clients::ClientKind;
use crate::error::{Error, Result};
use crate::quota::Reading;
use crate::time::{self, Unix};

/// The file that holds the directory pins.
pub const PINS: &str = "pins.json";

/// Days after which a session record nobody touched is removed: by the next
/// session start of its client, see [`crate::dealer::handle`]. A record is
/// touched by every prompt of its session. With the record goes what it
/// holds, the session's pin included.
pub const SESSION_TTL_DAYS: i64 = 7;

/// The most that is read of a file that holds a decision of the user: the
/// pins, a session record. Such a file is a few kilobytes; a larger one was
/// not written by this program and is treated like one that does not parse.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// The most that is read of a file that can be rebuilt: a reading, a scan
/// cache. A scan cache grows with the usage it has seen: 50,000 usage entries
/// of a Kiro pot are four megabytes as written here, and a file above the
/// bound reads as missing, which for a cache means scanning every log from
/// its start on every call. So this bound leaves a heavy user room several
/// times over, and still keeps a file this program did not write from filling
/// the memory of a hook.
const MAX_REBUILT_BYTES: u64 = 32 * 1024 * 1024;

/// The longest name [`safe_name`] returns.
const MAX_NAME_CHARS: usize = 80;

/// The file in the root whose lock guards every read-modify-write.
const LOCK_FILE: &str = ".lock";

/// How long an update waits for the lock before it gives up, in a hook or
/// the status line. A hook must answer within milliseconds, so one stuck
/// process may cost every other hook this much and no more.
const LOCK_WAIT: Duration = Duration::from_millis(250);

/// How long an update waits for the lock in a command a person started:
/// `profile set`, `run` and the others. Nobody is held up by a few seconds
/// there, and a pin that fails because a hook was writing in that moment
/// would have to be typed again.
pub const PATIENT_LOCK_WAIT: Duration = Duration::from_secs(5);

/// How long an update sleeps between two attempts to take the lock.
const LOCK_RETRY: Duration = Duration::from_millis(5);

/// The extension of a file that is being written and not yet renamed.
const TEMP_EXTENSION: &str = "tmp";

/// The age in seconds from which [`Store::sweep`] removes a temporary file.
/// A write takes milliseconds, so a temporary file this old has no writer.
const TEMP_MAX_AGE_SECS: i64 = 3_600;

/// The Windows device names that have no number: a file of such a name,
/// whatever its extension, opens the device instead.
const DEVICE_NAMES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

/// The Windows device names that end in one digit from 1 to 9.
const NUMBERED_DEVICES: [&str; 2] = ["COM", "LPT"];

/// Permissions of a directory the store creates: its owner and nobody else.
#[cfg(unix)]
const DIR_MODE: u32 = 0o700;

/// Permissions of a file the store creates: its owner and nobody else.
#[cfg(unix)]
const FILE_MODE: u32 = 0o600;

/// Profiles pinned to directories by the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pins {
    /// Normalized directory (see [`crate::paths::normalize`]) to profile name.
    #[serde(default)]
    pub dirs: BTreeMap<String, String>,
}

/// What is remembered about one client session. Nothing about its prompts is
/// kept, not even how many there were.
///
/// A field in a record that this build does not know is skipped on reading
/// and gone after the next update.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// The profile the user pinned to this session, if any.
    #[serde(default)]
    pub pinned_profile: Option<String>,
    /// The pot the session was last seen drawing from.
    #[serde(default)]
    pub pot: Option<String>,
    /// The directory it was last seen in.
    #[serde(default)]
    pub cwd: Option<String>,
    /// When it was last seen.
    #[serde(default)]
    pub last_seen: Unix,
    /// Notices already given, so that each is given once.
    #[serde(default)]
    pub notified: Vec<String>,
}

/// A handle on the state directory.
#[derive(Debug, Clone)]
pub struct Store {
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
    /// is empty or made only of dots, or names the lock file.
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
    /// is, for the user to repair or remove.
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
        save(&path, &value)?;
        Ok(result)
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

    /// The last reading stored for a pot. One that cannot be read counts as
    /// none: the next look at the client's files brings it back.
    pub fn reading(&self, pot_id: &str) -> Result<Option<Reading>> {
        self.read(&reading_key(pot_id))
    }

    /// Store a reading for its pot.
    pub fn put_reading(&self, reading: &Reading) -> Result<()> {
        self.write(&reading_key(&reading.pot), reading)
    }

    /// Store the reading `merge` makes of the one stored for `pot_id`, which
    /// is `None` where there is none or it cannot be read, and return it.
    /// The read and the write happen under the lock, so that two processes
    /// that merge at the same moment cannot lose each other's reading. The
    /// lock is waited for as in [`Store::update_strict`].
    pub fn merge_reading(
        &self,
        pot_id: &str,
        merge: impl FnOnce(Option<Reading>) -> Reading,
    ) -> Result<Reading> {
        let path = self.path(&reading_key(pot_id))?;
        let _lock = self.lock()?;
        let merged = merge(load(&path).ok().flatten());
        save(&path, &merged)?;
        Ok(merged)
    }

    /// The directory pins; none when there is no pins file. A pins file that
    /// is there but cannot be read is an error and never "no pins".
    pub fn pins(&self) -> Result<Pins> {
        Ok(self.read_strict(PINS)?.unwrap_or_default())
    }

    /// Change the directory pins under the lock; see [`Store::update_strict`].
    pub fn update_pins<R>(&self, change: impl FnOnce(&mut Pins) -> R) -> Result<R> {
        self.update_strict(PINS, change)
    }

    /// The record of one session of `client`, or `None` when it has none. A
    /// record that is there but cannot be read is an error: it may hold the
    /// profile the user pinned to the session.
    pub fn session(&self, client: ClientKind, session_id: &str) -> Result<Option<Session>> {
        self.read_strict(&session_key(client, session_id))
    }

    /// Change the record of one session of `client` under the lock, starting
    /// from an empty record when it has none; see [`Store::update_strict`].
    pub fn update_session<R>(
        &self,
        client: ClientKind,
        session_id: &str,
        change: impl FnOnce(&mut Session) -> R,
    ) -> Result<R> {
        self.update_strict(&session_key(client, session_id), change)
    }

    /// Take the lock of the store: one for all files, so that there is no
    /// lock file next to a record that a sweep could take away. It is released
    /// when the returned handle is dropped.
    fn lock(&self) -> Result<File> {
        acquire(&self.root.join(LOCK_FILE), self.lock_wait)
    }

    /// [`Store::sweep`] with the current time handed in, so that the age of a
    /// temporary file can be tested without waiting for it.
    ///
    /// A prompt renews its session record under the lock, so what looks
    /// expired is removed under the lock as well, and only once its age has
    /// been looked at again there: a record renewed between the two looks
    /// stays. A directory with nothing expired in it takes no lock. When the
    /// lock cannot be had, nothing is removed and the error is that of
    /// [`Store::update_strict`].
    fn sweep_at(&self, dir_key: &str, older_than: Unix, now: Unix) -> Result<usize> {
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

/// Turn text from outside into one safe file-name component: every character
/// other than `A-Z a-z 0-9 . _ -` becomes `_`, the result is cut to 80
/// characters, and an empty result or one made only of dots becomes `_`.
///
/// A result whose part before the first dot is a Windows device name (`CON`,
/// `PRN`, `AUX`, `NUL`, `COM1` to `COM9`, `LPT1` to `LPT9`, in any case) gets
/// `_` in front and is cut to 80 characters again. That holds on every
/// system, so that a state directory can be moved from one to another.
///
/// Two different inputs may map to the same name; that is accepted for ids
/// that are random to begin with.
pub fn safe_name(text: &str) -> String {
    let name: String = text
        .chars()
        .take(MAX_NAME_CHARS)
        .map(|c| if is_name_char(c) { c } else { '_' })
        .collect();
    // `.` and `..` mean a directory, and a name of dots alone is trimmed to
    // nothing on Windows.
    if name.chars().all(|c| c == '.') {
        return "_".to_string();
    }
    if is_device_name(&name) {
        return format!("_{name}").chars().take(MAX_NAME_CHARS).collect();
    }
    name
}

/// Whether [`safe_name`] keeps a character as it is.
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// Whether Windows would open a device for a file of this name. Windows looks
/// at the part before the first dot only and does not tell upper case from
/// lower case, so `nul.json` is the device `NUL`.
fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    DEVICE_NAMES.contains(&stem.as_str())
        || NUMBERED_DEVICES
            .iter()
            .any(|device| stem.strip_prefix(device).is_some_and(is_device_number))
}

/// Whether `text` is the number of a `COM` or `LPT` device: one digit from 1
/// to 9.
fn is_device_number(text: &str) -> bool {
    matches!(text.as_bytes(), [b'1'..=b'9'])
}

/// The key of a pot's reading.
pub fn reading_key(pot_id: &str) -> String {
    format!("pots/{}.json", safe_name(pot_id))
}

/// The key of the directory that holds a client's session records.
pub fn sessions_dir(client: ClientKind) -> String {
    format!("sessions/{}", client.as_str())
}

/// The key of one session's record.
pub fn session_key(client: ClientKind, session_id: &str) -> String {
    format!("{}/{}.json", sessions_dir(client), safe_name(session_id))
}

/// What is wrong with a key, or `None` for a key that may become a path. The
/// rules are the same on every system, so that a key which works on one
/// machine works on all of them.
fn key_fault(key: &str) -> Option<&'static str> {
    if key.is_empty() {
        return Some("is empty");
    }
    if key.starts_with('/') {
        return Some("is absolute");
    }
    if key.contains('\\') {
        return Some("contains a backslash");
    }
    // On Windows a colon starts a drive (`C:x` leaves the root) or names a
    // stream inside a file.
    if key.contains(':') {
        return Some("contains a colon");
    }
    if key.contains('\0') {
        return Some("contains a NUL");
    }
    if key.split('/').any(str::is_empty) {
        return Some("has an empty component");
    }
    // `.` and `..` walk the tree, and Windows trims longer runs of dots away.
    if key.split('/').any(|part| part.chars().all(|c| c == '.')) {
        return Some("has a component made only of dots");
    }
    // A write to this key would rename a new file over the lock while another
    // process holds it.
    if key == LOCK_FILE {
        return Some("names the lock file");
    }
    None
}

/// What is found where a state file should be.
enum Found {
    /// No file.
    Missing,
    /// A file of more than the bound asked for; it was not read to its end.
    TooLarge,
    /// The whole content of the file.
    Bytes(Vec<u8>),
}

/// Read a JSON file that can be rebuilt. A missing file, one larger than
/// [`MAX_REBUILT_BYTES`] and one that does not parse are all `None`: a broken
/// file is treated as an absent one.
fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match read_bounded(path, MAX_REBUILT_BYTES)? {
        Found::Bytes(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
        Found::Missing | Found::TooLarge => Ok(None),
    }
}

/// Read a JSON file that holds a decision of the user. Only a missing file is
/// `None`; one larger than [`MAX_FILE_BYTES`] and one that does not parse are
/// errors, see [`invalid`].
fn load_strict<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match read_bounded(path, MAX_FILE_BYTES)? {
        Found::Missing => Ok(None),
        Found::TooLarge => Err(invalid(
            path,
            format!("is larger than {MAX_FILE_BYTES} bytes"),
        )),
        Found::Bytes(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|fault| invalid(path, parse_fault(&fault))),
    }
}

/// Read a file up to `max_bytes`, so that a file this program did not write
/// cannot fill the memory of a hook. The bound is the caller's, because it
/// depends on what kind of state the file holds.
fn read_bounded(path: &Path, max_bytes: u64) -> Result<Found> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Found::Missing),
        Err(source) => return Err(Error::io(path, source)),
    };
    let mut bytes = Vec::new();
    // One byte more than allowed is enough to tell that the file is too large.
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| Error::io(path, source))?;
    if bytes.len() as u64 > max_bytes {
        return Ok(Found::TooLarge);
    }
    Ok(Found::Bytes(bytes))
}

/// The error for a file that holds a decision of the user and cannot be read:
/// [`Error::Io`] of the kind `InvalidData`, which says `fault` after the path.
fn invalid(path: &Path, fault: String) -> Error {
    let text = format!("{fault}, so it is left as it is: repair it or move it away");
    Error::io(path, io::Error::new(io::ErrorKind::InvalidData, text))
}

/// Where a file stopped being valid, without what stands there. The message
/// of the parser can quote the file, and a state file names directories.
fn parse_fault(fault: &serde_json::Error) -> String {
    format!(
        "cannot be read as state at line {} column {}",
        fault.line(),
        fault.column()
    )
}

/// Write `value` as JSON to `path`, creating the directories above it.
fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|source| Error::io(path, source.into()))?;
    bytes.push(b'\n');
    if let Some(dir) = path.parent() {
        create_dirs(dir)?;
    }
    replace(path, &bytes)
}

/// Put `bytes` at `path` in one step: write a temporary file next to it and
/// rename that over the target. A reader sees the old file or the new one,
/// never a part of either.
///
/// The file is not synced to the disk first. After a power cut it may be
/// empty; that is the price of a hook that returns in milliseconds. An empty
/// file reads as missing where state can be rebuilt, and is reported like any
/// other damaged file where it holds a decision of the user.
fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = temp_path(path);
    let written = write_new(&temp, bytes).and_then(|()| fs::rename(&temp, path));
    if written.is_err() {
        // Nothing useful can be done if this fails too; the first error is
        // the one worth reporting.
        let _ = fs::remove_file(&temp);
    }
    written.map_err(|source| Error::io(path, source))
}

/// Create the file `path`, which must not exist yet, and fill it.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    private(OpenOptions::new().write(true).create_new(true))
        .open(path)?
        .write_all(bytes)
}

/// A name for a temporary file next to `target` that no other writer uses.
/// The process id tells processes apart and the counter the threads of one
/// process. The time tells a process from an earlier one that had the same
/// id and left a file behind.
fn temp_path(target: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let pid = std::process::id();
    with_suffix(target, &format!("{pid}.{count}.{nanos}.{TEMP_EXTENSION}"))
}

/// Take the exclusive lock on the file `path`, creating the file if it is not
/// there, and return the handle that holds it. The operating system releases
/// the lock when the handle is closed, also when the process dies, so a
/// crashed holder never has to be cleaned up after.
///
/// The lock is tried, not waited for: while another holder has it, the
/// attempt is repeated after a short sleep until `wait` has passed, and then
/// fails with [`Error::Io`] of the kind `TimedOut`. A blocking wait would
/// hang every hook behind one stuck process.
fn acquire(path: &Path, wait: Duration) -> Result<File> {
    if let Some(dir) = path.parent() {
        create_dirs(dir)?;
    }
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
fn pause(waited: Duration, wait: Duration) -> Option<Duration> {
    let rest = wait.checked_sub(waited).filter(|rest| !rest.is_zero())?;
    Some(rest.min(LOCK_RETRY))
}

/// The error of an update that gave up waiting for the lock after `wait`.
fn still_locked(wait: Duration) -> io::Error {
    let text = format!("still locked after {} ms", wait.as_millis());
    io::Error::new(io::ErrorKind::TimedOut, text)
}

/// `path` with `.suffix` added to its file name.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

/// Whether the file name of `path` ends in `.extension`.
fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|found| found == extension)
}

/// Create `dir` and the directories above it that are missing. On Unix the
/// new ones are for their owner only; directories that exist are left alone.
fn create_dirs(dir: &Path) -> Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, DIR_MODE);
    builder.create(dir).map_err(|source| Error::io(dir, source))
}

/// Make a file that `options` creates readable by its owner only. This is a
/// Unix rule; elsewhere the file inherits the access rules of its directory.
fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, FILE_MODE);
    options
}

/// The names inside `dir`, or `None` if there is no such directory. Sorted,
/// so that what a sweep does first does not depend on the file system.
fn sorted_names(dir: &Path) -> Result<Option<Vec<OsString>>> {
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
fn expired(path: &Path, older_than: Unix) -> Result<bool> {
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
fn remove(path: &Path) -> Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(Error::io(path, source)),
    }
}

/// A file system time as whole seconds since the epoch; negative before it.
fn unix_seconds(time: SystemTime) -> Unix {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_secs()).map_or(i64::MIN, |secs| -secs),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;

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

    #[test]
    fn opening_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("a").join("b");
        let store = Store::open(&root).unwrap();
        assert_eq!(store.root(), root);
        assert_eq!(names(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn opening_a_path_that_is_a_file_does_not_fail() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("occupied");
        fs::write(&file, "x").unwrap();
        assert!(Store::open(&file).is_ok());
    }

    #[test]
    fn the_first_write_creates_the_directory_and_those_above_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("a").join("b");
        let store = Store::open(&root).unwrap();
        store.write("count.json", &1_u64).unwrap();
        assert_eq!(names(&root), ["count.json"]);
    }

    #[test]
    fn the_first_update_creates_the_directory_as_well() {
        let (_dir, store) = unmade_store();
        store
            .update_strict("count.json", |n: &mut u64| *n += 1)
            .unwrap();
        assert_eq!(names(store.root()), [LOCK_FILE, "count.json"]);
    }

    #[test]
    fn a_store_whose_directory_is_not_there_reads_as_empty() {
        let (_dir, store) = unmade_store();
        assert_eq!(store.read::<u64>("count.json").unwrap(), None);
        assert_eq!(store.pins().unwrap(), Pins::default());
        assert_eq!(store.session(ClientKind::Kiro, SESSION_ID).unwrap(), None);
    }

    #[test]
    fn sweeping_a_store_whose_directory_is_not_there_deletes_nothing() {
        let (_dir, store) = unmade_store();
        assert_eq!(store.sweep("sessions/kiro", THEN).unwrap(), 0);
        assert!(!store.root().exists());
    }

    /// A store whose directory is a regular file.
    fn store_at_a_file() -> (tempfile::TempDir, Store) {
        let (dir, store) = unmade_store();
        fs::write(store.root(), "not a directory").unwrap();
        (dir, store)
    }

    #[test]
    fn pins_cannot_be_told_where_a_file_stands_in_place_of_the_directory() {
        let (_dir, store) = store_at_a_file();
        assert!(store.pins().is_err());
    }

    #[test]
    fn a_session_cannot_be_told_where_a_file_stands_in_place_of_the_directory() {
        let (_dir, store) = store_at_a_file();
        assert!(store.session(ClientKind::Kiro, SESSION_ID).is_err());
    }

    #[test]
    fn a_reading_is_none_where_a_file_stands_in_place_of_the_directory() {
        let (_dir, store) = store_at_a_file();
        assert_eq!(store.reading("kiro-work").ok().flatten(), None);
    }

    #[test]
    fn nothing_is_written_where_a_file_stands_in_place_of_the_directory() {
        let (_dir, store) = store_at_a_file();
        assert!(store.write("count.json", &1_u64).is_err());
        assert!(store.update_pins(|_| ()).is_err());
        assert_eq!(fs::read_to_string(store.root()).unwrap(), "not a directory");
    }

    #[cfg(unix)]
    #[test]
    fn pins_cannot_be_told_where_the_directory_is_a_link_that_leads_nowhere() {
        let (dir, store) = unmade_store();
        std::os::unix::fs::symlink(dir.path().join("unmounted"), store.root()).unwrap();
        let (kind, path) = io_fault(store.pins());
        assert_eq!(
            (kind, path.as_path()),
            (io::ErrorKind::InvalidData, store.root())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_directory_is_a_state_directory_like_any_other() {
        let (dir, store) = unmade_store();
        let real = dir.path().join("volume");
        fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, store.root()).unwrap();
        assert_eq!(store.pins().unwrap(), Pins::default());
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_directory_below_a_parent_that_takes_no_write_reads_as_empty() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("read-only");
        fs::create_dir(&parent).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
        let store = Store::open(&parent.join("state")).unwrap();
        assert_eq!(store.pins().unwrap(), Pins::default());
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_that_the_first_write_creates_is_for_its_owner_only() {
        let (_dir, store) = unmade_store();
        store.write("count.json", &1_u64).unwrap();
        assert_eq!(mode(store.root()), DIR_MODE);
    }

    #[cfg(unix)]
    #[test]
    fn a_write_leaves_the_mode_of_an_existing_directory_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.write("count.json", &1_u64).unwrap();
        assert_eq!(mode(dir.path()), 0o755);
    }

    #[test]
    fn a_missing_file_reads_as_none() {
        let (_dir, store) = store();
        assert_eq!(store.read::<u64>("count.json").unwrap(), None);
    }

    #[test]
    fn a_file_that_does_not_parse_reads_as_none() {
        let (_dir, store) = store();
        fs::write(store.root().join("count.json"), "4{").unwrap();
        assert_eq!(store.read::<u64>("count.json").unwrap(), None);
    }

    #[test]
    fn a_file_of_the_wrong_shape_reads_as_none() {
        let (_dir, store) = store();
        fs::write(store.root().join("count.json"), "[1, 2, 3]").unwrap();
        assert_eq!(store.read::<u64>("count.json").unwrap(), None);
    }

    #[test]
    fn a_file_larger_than_the_bound_reads_as_none() {
        let (_dir, store) = store();
        // A number followed by blank lines up to one byte past the bound.
        // Every prefix of it is valid JSON, so only its size can be the
        // reason it is not read.
        let padding = "\n".repeat(usize::try_from(MAX_REBUILT_BYTES).unwrap());
        fs::write(store.root().join("count.json"), format!("7{padding}")).unwrap();
        assert_eq!(store.read::<u64>("count.json").unwrap(), None);
    }

    #[test]
    fn a_file_just_within_the_bound_is_read() {
        let (_dir, store) = store();
        // The two quotes count towards the size.
        let content = "a".repeat(usize::try_from(MAX_REBUILT_BYTES).unwrap() - 2);
        fs::write(store.root().join("big.json"), format!("\"{content}\"")).unwrap();
        assert_eq!(store.read::<String>("big.json").unwrap(), Some(content));
    }

    #[test]
    fn a_file_that_can_be_rebuilt_may_be_larger_than_one_that_holds_a_decision() {
        let (_dir, store) = store();
        // One byte past the bound of a strict read, and valid JSON.
        let padding = "\n".repeat(usize::try_from(MAX_FILE_BYTES).unwrap());
        fs::write(store.root().join("count.json"), format!("7{padding}")).unwrap();
        assert_eq!(store.read::<u64>("count.json").unwrap(), Some(7));
        let (kind, _) = io_fault(store.read_strict::<u64>("count.json"));
        assert_eq!(kind, io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_directory_where_a_file_should_be_is_an_io_error() {
        let (_dir, store) = store();
        fs::create_dir(store.root().join(PINS)).unwrap();
        assert!(matches!(store.read::<Pins>(PINS), Err(Error::Io { .. })));
    }

    #[test]
    fn a_missing_file_reads_strictly_as_none() {
        let (_dir, store) = store();
        assert_eq!(store.read_strict::<Pins>(PINS).unwrap(), None);
    }

    #[test]
    fn a_strict_read_returns_what_was_written() {
        let (_dir, store) = store();
        let pins = Pins {
            dirs: BTreeMap::from([("/home/example-user/work".to_string(), "work".to_string())]),
        };
        store.write(PINS, &pins).unwrap();
        assert_eq!(store.read_strict::<Pins>(PINS).unwrap(), Some(pins));
    }

    #[test]
    fn a_strict_read_of_a_file_that_does_not_parse_is_invalid_data_naming_it() {
        let (_dir, store) = store();
        let path = plant_pins(&store, TORN_PINS);
        assert_eq!(
            io_fault(store.read_strict::<Pins>(PINS)),
            (io::ErrorKind::InvalidData, path)
        );
    }

    #[test]
    fn a_strict_read_of_a_file_of_the_wrong_shape_is_invalid_data() {
        let (_dir, store) = store();
        plant_pins(&store, "{\"dirs\": [1, 2, 3]}");
        let (kind, _) = io_fault(store.read_strict::<Pins>(PINS));
        assert_eq!(kind, io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_strict_read_of_an_empty_file_is_invalid_data() {
        let (_dir, store) = store();
        // What a power cut can leave of a file that was not synced.
        plant_pins(&store, "");
        let (kind, _) = io_fault(store.read_strict::<Pins>(PINS));
        assert_eq!(kind, io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_strict_read_of_a_file_larger_than_the_bound_is_invalid_data() {
        let (_dir, store) = store();
        // Valid JSON at every length, so only its size can be the fault.
        let padding = "\n".repeat(usize::try_from(MAX_FILE_BYTES).unwrap());
        fs::write(store.root().join("count.json"), format!("7{padding}")).unwrap();
        let (kind, _) = io_fault(store.read_strict::<u64>("count.json"));
        assert_eq!(kind, io::ErrorKind::InvalidData);
    }

    #[test]
    fn the_error_of_a_strict_read_does_not_quote_the_file() {
        let (_dir, store) = store();
        // The parser's own message would repeat the misplaced string.
        plant_pins(&store, "{\"dirs\": \"/home/example-user/work\"}");
        let error = store.read_strict::<Pins>(PINS).unwrap_err().to_string();
        assert!(!error.contains("example-user"), "{error}");
    }

    #[test]
    fn what_is_written_is_read_back() {
        let (_dir, store) = store();
        let session = Session {
            pinned_profile: Some("work".to_string()),
            pot: Some("kiro-work".to_string()),
            cwd: Some("/home/example-user/work/example".to_string()),
            last_seen: THEN + 60,
            notified: vec!["brief".to_string()],
        };
        let key = session_key(ClientKind::Kiro, SESSION_ID);
        store.write(&key, &session).unwrap();
        assert_eq!(store.read::<Session>(&key).unwrap(), Some(session));
    }

    #[test]
    fn a_key_is_a_path_below_the_root() {
        let (_dir, store) = store();
        store.write("pots/kiro-work.json", &1_u64).unwrap();
        assert!(store.root().join("pots").join("kiro-work.json").is_file());
    }

    #[test]
    fn writing_replaces_the_whole_file() {
        let (_dir, store) = store();
        let long: Vec<u64> = (0..100).collect();
        store.write("list.json", &long).unwrap();
        store.write("list.json", &vec![7_u64]).unwrap();
        assert_eq!(store.read::<Vec<u64>>("list.json").unwrap(), Some(vec![7]));
    }

    #[test]
    fn writing_leaves_no_temporary_file_behind() {
        let (_dir, store) = store();
        store.write(PINS, &Pins::default()).unwrap();
        store.write(PINS, &Pins::default()).unwrap();
        assert_eq!(names(store.root()), [PINS]);
    }

    #[test]
    fn a_failed_write_leaves_no_temporary_file_behind() {
        let (_dir, store) = store();
        // A directory in the way makes the rename fail after the temporary
        // file has been written.
        fs::create_dir(store.root().join(PINS)).unwrap();
        assert!(matches!(
            store.write(PINS, &Pins::default()),
            Err(Error::Io { .. })
        ));
        assert_eq!(names(store.root()), [PINS]);
    }

    #[cfg(unix)]
    #[test]
    fn a_written_file_is_for_its_owner_only() {
        let (_dir, store) = store();
        store.write(PINS, &Pins::default()).unwrap();
        assert_eq!(mode(&store.root().join(PINS)), FILE_MODE);
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_that_writing_creates_is_for_its_owner_only() {
        let (_dir, store) = store();
        store.write("pots/kiro-work.json", &1_u64).unwrap();
        assert_eq!(mode(&store.root().join("pots")), DIR_MODE);
    }

    #[cfg(unix)]
    #[test]
    fn the_lock_file_is_for_its_owner_only() {
        let (_dir, store) = store();
        store
            .update_strict("count.json", |n: &mut u64| *n += 1)
            .unwrap();
        assert_eq!(mode(&store.root().join(LOCK_FILE)), FILE_MODE);
    }

    #[test]
    fn an_empty_key_is_refused() {
        assert_eq!(key_fault(""), Some("is empty"));
    }

    #[test]
    fn an_absolute_key_is_refused() {
        assert_eq!(key_fault("/etc/example.json"), Some("is absolute"));
    }

    #[test]
    fn a_key_with_a_backslash_is_refused() {
        assert_eq!(
            key_fault("pots\\kiro-work.json"),
            Some("contains a backslash")
        );
    }

    #[test]
    fn a_key_with_a_colon_is_refused() {
        assert_eq!(key_fault("C:example.json"), Some("contains a colon"));
    }

    #[test]
    fn a_key_with_a_nul_is_refused() {
        assert_eq!(key_fault("pots/kiro\0work.json"), Some("contains a NUL"));
    }

    #[test]
    fn a_key_with_an_empty_component_is_refused() {
        for key in ["pots//kiro-work.json", "pots/"] {
            assert_eq!(key_fault(key), Some("has an empty component"), "{key}");
        }
    }

    #[test]
    fn a_key_with_a_component_of_dots_is_refused() {
        for key in ["./pins.json", "pots/../pins.json", "..", "pots/.../x.json"] {
            let fault = Some("has a component made only of dots");
            assert_eq!(key_fault(key), fault, "{key}");
        }
    }

    #[test]
    fn the_key_of_the_lock_file_is_refused() {
        assert_eq!(key_fault(LOCK_FILE), Some("names the lock file"));
    }

    #[test]
    fn the_keys_this_crate_builds_are_accepted() {
        let keys = [
            PINS.to_string(),
            reading_key("kiro-work"),
            sessions_dir(ClientKind::ClaudeCode),
            session_key(ClientKind::Copilot, SESSION_ID),
            "kiro/kiro-work.calibration.json".to_string(),
        ];
        for key in keys {
            assert_eq!(key_fault(&key), None, "{key}");
        }
    }

    #[test]
    fn every_operation_refuses_a_malformed_key_as_a_usage_error() {
        let (_dir, store) = store();
        let key = "../escape.json";
        let fault = format!("state key {key:?} has a component made only of dots");
        assert_eq!(usage(store.read::<u64>(key).map(|_| ())), fault);
        assert_eq!(usage(store.read_strict::<u64>(key).map(|_| ())), fault);
        assert_eq!(usage(store.write(key, &1_u64)), fault);
        assert_eq!(
            usage(store.update_strict(key, |n: &mut u64| *n += 1)),
            fault
        );
        assert_eq!(usage(store.sweep(key, THEN).map(|_| ())), fault);
    }

    #[test]
    fn a_refused_key_touches_nothing_on_disk() {
        let (dir, store) = store();
        // Without the refusal each of these would create `new` or the lock
        // file before climbing out of the root.
        let key = "new/../../escape.json";
        assert!(store.write(key, &1_u64).is_err());
        assert!(store.update_strict(key, |n: &mut u64| *n += 1).is_err());
        assert_eq!(names(store.root()), Vec::<String>::new());
        assert_eq!(names(dir.path()), ["state"]);
    }

    #[test]
    fn an_update_creates_the_directories_above_its_file() {
        let (_dir, store) = store();
        store
            .update_strict("kiro/kiro-work.scan.json", |n: &mut u64| *n += 1)
            .unwrap();
        assert_eq!(names(&store.root().join("kiro")), ["kiro-work.scan.json"]);
    }

    #[test]
    fn a_strict_update_of_a_missing_file_starts_from_the_default() {
        let (_dir, store) = store();
        let before = store
            .update_strict(PINS, |pins: &mut Pins| pins.clone())
            .unwrap();
        assert_eq!(before, Pins::default());
    }

    #[test]
    fn a_strict_update_sees_what_was_stored_and_stores_what_it_changed() {
        let (_dir, store) = store();
        store.write("count.json", &41_u64).unwrap();
        store
            .update_strict("count.json", |n: &mut u64| *n += 1)
            .unwrap();
        assert_eq!(store.read::<u64>("count.json").unwrap(), Some(41 + 1));
    }

    #[test]
    fn a_strict_update_returns_what_the_change_returned() {
        let (_dir, store) = store();
        store.write("count.json", &41_u64).unwrap();
        let returned = store
            .update_strict("count.json", |n: &mut u64| *n * 2)
            .unwrap();
        assert_eq!(returned, 41 * 2);
    }

    #[test]
    fn a_strict_update_of_a_file_that_does_not_parse_is_invalid_data_naming_it() {
        let (_dir, store) = store();
        let path = plant_pins(&store, TORN_PINS);
        let result = store.update_strict(PINS, |pins: &mut Pins| pins.dirs.clear());
        assert_eq!(io_fault(result), (io::ErrorKind::InvalidData, path));
    }

    #[test]
    fn a_strict_update_never_writes_over_a_file_that_does_not_parse() {
        let (_dir, store) = store();
        let path = plant_pins(&store, TORN_PINS);
        let _ = store.update_strict(PINS, |pins: &mut Pins| pins.dirs.clear());
        assert_eq!(fs::read_to_string(path).unwrap(), TORN_PINS);
    }

    #[test]
    fn a_strict_update_does_not_run_its_change_on_a_file_that_does_not_parse() {
        let (_dir, store) = store();
        plant_pins(&store, TORN_PINS);
        let mut ran = false;
        let _ = store.update_strict(PINS, |_: &mut Pins| ran = true);
        assert!(!ran);
    }

    #[test]
    fn a_strict_update_never_writes_over_a_file_larger_than_the_bound() {
        let (_dir, store) = store();
        let padding = "\n".repeat(usize::try_from(MAX_FILE_BYTES).unwrap());
        let path = store.root().join("count.json");
        fs::write(&path, format!("7{padding}")).unwrap();
        let result = store.update_strict("count.json", |n: &mut u64| *n += 1);
        let (kind, _) = io_fault(result);
        assert_eq!(kind, io::ErrorKind::InvalidData);
        assert_eq!(fs::metadata(path).unwrap().len(), MAX_FILE_BYTES + 1);
    }

    #[test]
    fn updates_anywhere_in_the_store_share_one_lock_file_in_the_root() {
        let (_dir, store) = store();
        store
            .update_strict("count.json", |n: &mut u64| *n += 1)
            .unwrap();
        store.update_pins(|pins| pins.dirs.clear()).unwrap();
        store
            .update_session(ClientKind::Kiro, SESSION_ID, |session| {
                session.last_seen = THEN;
            })
            .unwrap();
        assert_eq!(
            names(store.root()),
            [LOCK_FILE, "count.json", PINS, "sessions"]
        );
        assert_eq!(
            names(&store.root().join("sessions").join("kiro")),
            [format!("{SESSION_ID}.json")]
        );
    }

    #[test]
    fn a_lock_file_that_nobody_holds_does_not_block_an_update() {
        let (_dir, store) = store();
        // What a process leaves that died in the middle of an update.
        fs::write(store.root().join(LOCK_FILE), "").unwrap();
        store
            .update_strict("count.json", |n: &mut u64| *n += 1)
            .unwrap();
        assert_eq!(store.read::<u64>("count.json").unwrap(), Some(1));
    }

    #[test]
    fn a_strict_update_fails_as_timed_out_while_somebody_else_holds_the_lock() {
        let (_dir, store) = store();
        let (result, _) = while_held(&store, || {
            store.update_strict(PINS, |pins: &mut Pins| pins.dirs.clear())
        });
        assert_eq!(
            io_fault(result),
            (io::ErrorKind::TimedOut, store.root().join(LOCK_FILE))
        );
    }

    #[test]
    fn an_update_waits_250_milliseconds_for_the_lock_before_it_gives_up() {
        let (_dir, store) = store();
        let (result, took) = while_held(&store, || {
            store.update_strict("count.json", |n: &mut u64| *n += 1)
        });
        assert!(result.is_err());
        assert!(took >= Duration::from_millis(250), "gave up after {took:?}");
    }

    #[test]
    fn an_update_that_did_not_get_the_lock_changes_nothing() {
        let (_dir, store) = store();
        store.write("count.json", &41_u64).unwrap();
        let mut ran = false;
        let _ = while_held(&store, || {
            store.update_strict("count.json", |n: &mut u64| {
                ran = true;
                *n += 1;
            })
        });
        assert!(!ran);
        assert_eq!(store.read::<u64>("count.json").unwrap(), Some(41));
    }

    #[test]
    fn reads_and_plain_writes_do_not_wait_for_the_lock() {
        let (_dir, store) = store();
        let _held = hold(&store);
        store.write("count.json", &7_u64).unwrap();
        assert_eq!(store.read::<u64>("count.json").unwrap(), Some(7));
        assert_eq!(store.read_strict::<u64>("count.json").unwrap(), Some(7));
    }

    #[test]
    fn a_lock_that_is_released_within_the_wait_is_taken() {
        let (_dir, store) = store();
        let path = store.root().join(LOCK_FILE);
        let held = hold(&store);
        let (send, receive) = mpsc::channel();
        let taken = thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                send.send(()).unwrap();
                acquire(&path, STUCK).map(|_| ())
            });
            receive.recv().unwrap();
            // Long enough for the waiter to find the lock held at least once.
            thread::sleep(4 * LOCK_RETRY);
            drop(held);
            waiter.join().unwrap()
        });
        assert!(taken.is_ok(), "{taken:?}");
    }

    #[test]
    fn the_pause_between_two_attempts_on_the_lock_is_the_retry_interval() {
        assert_eq!(pause(Duration::ZERO, LOCK_WAIT), Some(LOCK_RETRY));
    }

    #[test]
    fn the_last_pause_ends_with_the_wait() {
        let rest = LOCK_RETRY / 2;
        assert_eq!(pause(LOCK_WAIT - rest, LOCK_WAIT), Some(rest));
    }

    #[test]
    fn there_is_no_pause_once_the_wait_is_used_up() {
        for waited in [LOCK_WAIT, LOCK_WAIT + LOCK_RETRY] {
            assert_eq!(pause(waited, LOCK_WAIT), None, "{waited:?}");
        }
    }

    #[test]
    fn concurrent_updates_of_one_counter_lose_no_increment() {
        const THREADS: u64 = 8;
        const ROUNDS: u64 = 50;
        let (_dir, store) = store();
        thread::scope(|scope| {
            for _ in 0..THREADS {
                scope.spawn(|| {
                    for _ in 0..ROUNDS {
                        increment(&store);
                    }
                });
            }
        });
        assert_eq!(
            store.read::<u64>("count.json").unwrap(),
            Some(THREADS * ROUNDS)
        );
    }

    #[test]
    fn concurrent_updates_leave_the_lock_file_and_no_temporary_file() {
        let (_dir, store) = store();
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..20 {
                        increment(&store);
                    }
                });
            }
        });
        assert_eq!(names(store.root()), [LOCK_FILE, "count.json"]);
    }

    #[test]
    fn a_reader_never_sees_a_half_written_file() {
        const WRITES: u64 = 300;
        const LENGTH: u64 = 20_000;
        let (_dir, store) = store();
        let path = store.root().join("list.json");
        // Large enough that writing it in place would take several steps.
        let list = |first: u64| -> Vec<u64> { (first..first + LENGTH).collect() };
        store.write("list.json", &list(0)).unwrap();
        let done = AtomicBool::new(false);
        let complete_reads = thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut complete = 0_u64;
                while !done.load(Ordering::Relaxed) {
                    match fs::read(&path) {
                        Ok(bytes) => {
                            let seen: Vec<u64> = serde_json::from_slice(&bytes)
                                .expect("a reader saw a file that is not whole JSON");
                            assert_eq!(seen.len() as u64, LENGTH);
                            complete += 1;
                        }
                        // On Unix the file is always there. Only Windows may
                        // refuse a read while the file is being replaced.
                        Err(error) if cfg!(unix) => panic!("{error}"),
                        Err(_) => {}
                    }
                }
                complete
            });
            for round in 1..=WRITES {
                store.write("list.json", &list(round)).unwrap();
            }
            done.store(true, Ordering::Relaxed);
            reader.join().unwrap()
        });
        assert!(complete_reads > 0);
    }

    #[test]
    fn two_temporary_names_for_one_file_differ() {
        let target = Path::new("state").join(PINS);
        assert_ne!(temp_path(&target), temp_path(&target));
    }

    #[test]
    fn a_temporary_file_lies_next_to_its_target() {
        let target = Path::new("state").join("pots").join("kiro-work.json");
        let temp = temp_path(&target);
        assert_eq!(temp.parent(), target.parent());
        assert!(has_extension(&temp, TEMP_EXTENSION));
    }

    #[test]
    fn a_temporary_file_left_by_a_crashed_writer_does_not_break_reads() {
        let (_dir, store) = store();
        store.write("count.json", &7_u64).unwrap();
        // What a writer leaves that is killed between writing and renaming.
        fs::write(temp_path(&store.root().join("count.json")), "{\"half").unwrap();
        assert_eq!(store.read::<u64>("count.json").unwrap(), Some(7));
        store
            .update_strict("count.json", |n: &mut u64| *n += 1)
            .unwrap();
        assert_eq!(store.read::<u64>("count.json").unwrap(), Some(7 + 1));
    }

    #[test]
    fn sweeping_deletes_records_older_than_the_bound_and_keeps_newer_ones() {
        let (_dir, store) = store();
        let dir = sessions_dir(ClientKind::Kiro);
        for name in ["old-a", "old-b", "new"] {
            store
                .write(&format!("{dir}/{name}.json"), &Session::default())
                .unwrap();
        }
        let folder = store.root().join("sessions").join("kiro");
        date(&folder.join("old-a.json"), THEN - 10);
        date(&folder.join("old-b.json"), THEN - 1);
        date(&folder.join("new.json"), THEN + 10);
        assert_eq!(store.sweep(&dir, THEN).unwrap(), 2);
        assert_eq!(names(&folder), ["new.json"]);
    }

    #[test]
    fn sweeping_waits_for_the_lock_and_keeps_a_record_renewed_meanwhile() {
        let (_dir, store) = store();
        let store = store.patient();
        let key = session_key(ClientKind::Kiro, SESSION_ID);
        store.write(&key, &Session::default()).unwrap();
        let record = store
            .root()
            .join("sessions")
            .join("kiro")
            .join(format!("{SESSION_ID}.json"));
        date(&record, THEN - 10);
        let held = hold(&store);
        let (send, receive) = mpsc::channel();
        let deleted = thread::scope(|scope| {
            let sweeper = scope.spawn(|| {
                send.send(()).unwrap();
                store.sweep_at(&sessions_dir(ClientKind::Kiro), THEN, THEN)
            });
            receive.recv().unwrap();
            // A prompt renews the record while it holds the lock.
            thread::sleep(Duration::from_millis(100));
            date(&record, THEN + 10);
            drop(held);
            sweeper.join().unwrap()
        });
        assert_eq!(deleted.unwrap(), 0);
        assert!(record.is_file());
    }

    #[test]
    fn sweeping_removes_nothing_while_it_cannot_get_the_lock() {
        let (_dir, store) = store();
        store
            .write("sessions/kiro/old.json", &Session::default())
            .unwrap();
        let record = store.root().join("sessions").join("kiro").join("old.json");
        date(&record, THEN - 10);
        let (result, _) = while_held(&store, || store.sweep_at("sessions/kiro", THEN, THEN));
        assert_eq!(io_fault(result).0, io::ErrorKind::TimedOut);
        assert!(record.is_file());
    }

    #[test]
    fn a_patient_store_waits_seconds_for_the_lock() {
        let (_dir, store) = store();
        assert_eq!(store.lock_wait(), Duration::from_millis(250));
        let store = store.patient();
        assert_eq!(store.lock_wait(), PATIENT_LOCK_WAIT);
        assert!(PATIENT_LOCK_WAIT >= Duration::from_secs(2));
        let (result, took) = while_held_for(&store, Duration::from_millis(600), || {
            store.update_strict("count.json", |n: &mut u64| *n += 1)
        });
        assert!(result.is_ok(), "{result:?}");
        assert!(took >= Duration::from_millis(600), "{took:?}");
    }

    #[test]
    fn a_record_modified_exactly_at_the_bound_is_kept() {
        let (_dir, store) = store();
        store
            .write("sessions/kiro/edge.json", &Session::default())
            .unwrap();
        let folder = store.root().join("sessions").join("kiro");
        date(&folder.join("edge.json"), THEN);
        assert_eq!(store.sweep("sessions/kiro", THEN).unwrap(), 0);
        assert_eq!(names(&folder), ["edge.json"]);
        assert_eq!(store.sweep("sessions/kiro", THEN + 1).unwrap(), 1);
    }

    #[test]
    fn sweeping_leaves_subdirectories_and_what_is_in_them() {
        let (_dir, store) = store();
        store
            .write("sessions/top.json", &Session::default())
            .unwrap();
        store
            .write("sessions/kiro/nested.json", &Session::default())
            .unwrap();
        // A bound in the future makes everything old, the directory included,
        // so only the plain-file rule can spare it.
        let later = time::now() + 3_600;
        assert_eq!(store.sweep("sessions", later).unwrap(), 1);
        assert_eq!(names(&store.root().join("sessions")), ["kiro"]);
        assert_eq!(
            names(&store.root().join("sessions").join("kiro")),
            ["nested.json"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn sweeping_leaves_links_alone() {
        let (dir, store) = store();
        let outside = dir.path().join("outside.json");
        fs::write(&outside, "{}").unwrap();
        fs::create_dir(store.root().join("sessions")).unwrap();
        std::os::unix::fs::symlink(&outside, store.root().join("sessions").join("link.json"))
            .unwrap();
        let later = time::now() + 3_600;
        assert_eq!(store.sweep("sessions", later).unwrap(), 0);
        assert_eq!(names(&store.root().join("sessions")), ["link.json"]);
        assert!(outside.is_file());
    }

    #[test]
    fn sweeping_a_missing_directory_deletes_nothing() {
        let (_dir, store) = store();
        assert_eq!(store.sweep("sessions/kiro", THEN).unwrap(), 0);
    }

    #[test]
    fn sweeping_the_last_record_of_a_session_leaves_the_lock_of_the_store() {
        let (_dir, store) = store();
        store
            .update_session(ClientKind::Kiro, SESSION_ID, |session| {
                session.last_seen = THEN;
            })
            .unwrap();
        let later = time::now() + 3_600;
        let dir = sessions_dir(ClientKind::Kiro);
        assert_eq!(store.sweep(&dir, later).unwrap(), 1);
        assert_eq!(
            names(&store.root().join("sessions").join("kiro")),
            Vec::<String>::new()
        );
        assert_eq!(names(store.root()), [LOCK_FILE, "sessions"]);
    }

    #[test]
    fn sweeping_removes_a_temporary_file_older_than_one_hour_without_counting_it() {
        let (_dir, store) = store();
        let folder = folder_with_leftover(&store, THEN - TEMP_MAX_AGE_SECS - 1);
        // The bound lies a day before both files, so that the record stays
        // and only the age of the temporary file can be what removes it.
        let swept = store.sweep_at("sessions/kiro", THEN - 86_400, THEN);
        assert_eq!(swept.unwrap(), 0);
        assert_eq!(names(&folder), ["kept.json"]);
    }

    #[test]
    fn a_temporary_file_exactly_one_hour_old_is_kept() {
        let (_dir, store) = store();
        let folder = folder_with_leftover(&store, THEN - TEMP_MAX_AGE_SECS);
        store
            .sweep_at("sessions/kiro", THEN - 86_400, THEN)
            .unwrap();
        assert_eq!(names(&folder).len(), 2);
    }

    #[test]
    fn the_bound_for_records_does_not_remove_a_temporary_file_younger_than_one_hour() {
        let (_dir, store) = store();
        let folder = folder_with_leftover(&store, THEN - 60);
        // A bound after both files: the record goes, and a writer that is a
        // minute into its work keeps its file.
        let swept = store.sweep_at("sessions/kiro", THEN + 60, THEN);
        assert_eq!(swept.unwrap(), 1);
        assert_eq!(names(&folder), ["kept.json.4711.0.1700000000000000000.tmp"]);
    }

    #[test]
    fn the_age_of_a_temporary_file_is_measured_against_the_clock() {
        let (_dir, store) = store();
        let folder = folder_with_leftover(&store, time::now() - 2 * TEMP_MAX_AGE_SECS);
        // `THEN` lies years before both files, so no record is old enough.
        assert_eq!(store.sweep("sessions/kiro", THEN).unwrap(), 0);
        assert_eq!(names(&folder), ["kept.json"]);
    }

    #[test]
    fn a_reading_is_stored_under_the_key_of_its_pot() {
        let (_dir, store) = store();
        let reading = Reading {
            pot: "kiro-work".to_string(),
            observed_at: THEN,
            source: "kiro-usage".to_string(),
            estimate: false,
            windows: Vec::new(),
            note: Some("199.4 credits used this month, limit unknown".to_string()),
        };
        store.put_reading(&reading).unwrap();
        assert!(store.root().join("pots").join("kiro-work.json").is_file());
        assert_eq!(store.reading("kiro-work").unwrap(), Some(reading));
    }

    #[test]
    fn a_reading_that_does_not_parse_counts_as_none() {
        let (_dir, store) = store();
        fs::create_dir(store.root().join("pots")).unwrap();
        let torn = "{\"pot\": \"kiro-work\", \"observed_at\": 17";
        fs::write(store.root().join("pots").join("kiro-work.json"), torn).unwrap();
        assert_eq!(store.reading("kiro-work").unwrap(), None);
    }

    #[test]
    fn a_pot_id_that_tries_to_climb_stays_below_the_root() {
        let (dir, store) = store();
        let reading = Reading {
            pot: "../../escape".to_string(),
            observed_at: THEN,
            source: "example-source".to_string(),
            estimate: true,
            windows: Vec::new(),
            note: None,
        };
        store.put_reading(&reading).unwrap();
        assert_eq!(names(&store.root().join("pots")), [".._.._escape.json"]);
        assert_eq!(names(dir.path()), ["state"]);
    }

    #[test]
    fn missing_pins_are_no_pins() {
        let (_dir, store) = store();
        assert_eq!(store.pins().unwrap(), Pins::default());
    }

    #[test]
    fn pins_that_do_not_parse_are_an_error_and_not_no_pins() {
        let (_dir, store) = store();
        let path = plant_pins(&store, TORN_PINS);
        assert_eq!(io_fault(store.pins()), (io::ErrorKind::InvalidData, path));
    }

    #[test]
    fn updating_the_pins_adds_to_the_pins_that_are_there() {
        let (_dir, store) = store();
        let pin = |dir: &str, profile: &str| (dir.to_string(), profile.to_string());
        let (work, private) = (
            pin("/home/example-user/work", "work"),
            pin("/home/example-user/own", "private"),
        );
        for (dir, profile) in [work.clone(), private.clone()] {
            store
                .update_pins(|pins| pins.dirs.insert(dir, profile))
                .unwrap();
        }
        assert_eq!(store.pins().unwrap().dirs, BTreeMap::from([work, private]));
    }

    #[test]
    fn updating_the_pins_returns_what_the_change_returned() {
        let (_dir, store) = store();
        let dir = "/home/example-user/work".to_string();
        let returned = store
            .update_pins(|pins| pins.dirs.insert(dir, "work".to_string()))
            .unwrap();
        // `insert` returns the previous value, and there was none.
        assert_eq!(returned, None);
    }

    #[test]
    fn updating_pins_that_do_not_parse_fails_and_leaves_the_file_as_it_is() {
        let (_dir, store) = store();
        let path = plant_pins(&store, TORN_PINS);
        let (kind, _) = io_fault(store.update_pins(|pins| pins.dirs.clear()));
        assert_eq!(kind, io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(path).unwrap(), TORN_PINS);
    }

    #[test]
    fn a_session_without_a_record_is_none() {
        let (_dir, store) = store();
        assert_eq!(store.session(ClientKind::Kiro, SESSION_ID).unwrap(), None);
    }

    #[test]
    fn updating_a_session_without_a_record_starts_from_an_empty_one() {
        let (_dir, store) = store();
        let before = store
            .update_session(ClientKind::Kiro, SESSION_ID, |session| session.clone())
            .unwrap();
        assert_eq!(before, Session::default());
    }

    #[test]
    fn a_session_reads_back_what_its_update_stored() {
        let (_dir, store) = store();
        store
            .update_session(ClientKind::Kiro, SESSION_ID, |session| {
                session.pinned_profile = Some("work".to_string());
                session.last_seen = THEN;
            })
            .unwrap();
        let expected = Session {
            pinned_profile: Some("work".to_string()),
            last_seen: THEN,
            ..Session::default()
        };
        assert_eq!(
            store.session(ClientKind::Kiro, SESSION_ID).unwrap(),
            Some(expected)
        );
    }

    #[test]
    fn the_record_of_a_session_belongs_to_one_client() {
        let (_dir, store) = store();
        store
            .update_session(ClientKind::Kiro, SESSION_ID, |session| {
                session.last_seen = THEN;
            })
            .unwrap();
        assert_eq!(
            store.session(ClientKind::Copilot, SESSION_ID).unwrap(),
            None
        );
    }

    #[test]
    fn a_session_record_that_does_not_parse_is_an_error_and_not_no_record() {
        let (_dir, store) = store();
        let path = plant_session(&store, "{\"pinned_profile\": \"wo");
        assert_eq!(
            io_fault(store.session(ClientKind::Kiro, SESSION_ID)),
            (io::ErrorKind::InvalidData, path)
        );
    }

    #[test]
    fn updating_a_session_record_that_does_not_parse_fails_and_leaves_it_as_it_is() {
        let (_dir, store) = store();
        let torn = "{\"pinned_profile\": \"wo";
        let path = plant_session(&store, torn);
        let result = store.update_session(ClientKind::Kiro, SESSION_ID, |session| {
            session.last_seen = THEN;
        });
        let (kind, _) = io_fault(result);
        assert_eq!(kind, io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(path).unwrap(), torn);
    }

    #[test]
    fn a_session_record_with_fields_this_build_does_not_know_still_reads() {
        let (_dir, store) = store();
        // Two fields no version of this program writes.
        let old = serde_json::json!({
            "pinned_profile": "work",
            "pot": "kiro-work",
            "cwd": "/home/example-user/work/example",
            "first_seen": THEN,
            "last_seen": THEN + 60,
            "prompts": 3,
            "notified": ["brief"],
        });
        plant_session(&store, &serde_json::to_string_pretty(&old).unwrap());
        let expected = Session {
            pinned_profile: Some("work".to_string()),
            pot: Some("kiro-work".to_string()),
            cwd: Some("/home/example-user/work/example".to_string()),
            last_seen: THEN + 60,
            notified: vec!["brief".to_string()],
        };
        assert_eq!(
            store.session(ClientKind::Kiro, SESSION_ID).unwrap(),
            Some(expected)
        );
    }

    #[test]
    fn a_session_record_holds_five_fields_and_nothing_about_prompts() {
        let written = serde_json::to_value(Session::default()).unwrap();
        let fields: Vec<&str> = written
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            fields,
            ["pinned_profile", "pot", "cwd", "last_seen", "notified"]
        );
    }

    #[test]
    fn a_session_key_names_the_client_and_the_tamed_id() {
        assert_eq!(
            session_key(ClientKind::ClaudeCode, "a/b"),
            "sessions/claude-code/a_b.json"
        );
    }

    #[test]
    fn letters_digits_dot_underscore_and_hyphen_are_kept() {
        let kept = "ABCXYZ-abcxyz_0189.json";
        assert_eq!(safe_name(kept), kept);
    }

    #[test]
    fn a_real_session_id_stays_unchanged() {
        assert_eq!(safe_name(SESSION_ID), SESSION_ID);
    }

    #[test]
    fn separators_spaces_and_punctuation_become_underscores() {
        assert_eq!(
            safe_name("a/b\\c:d e*f?g\"h<i>j|k"),
            "a_b_c_d_e_f_g_h_i_j_k"
        );
    }

    #[test]
    fn control_characters_become_underscores() {
        assert_eq!(safe_name("a\0b\nc\td\u{7f}e"), "a_b_c_d_e");
    }

    #[test]
    fn each_character_outside_ascii_becomes_one_underscore() {
        // Two letters with an accent, one emoji-free wide character, one
        // letter that only looks like a Latin `a`.
        assert_eq!(safe_name("é-ü-語-а"), "_-_-_-_");
    }

    #[test]
    fn a_long_name_is_cut_to_eighty_characters() {
        let long = "a".repeat(MAX_NAME_CHARS + 20);
        assert_eq!(safe_name(&long), "a".repeat(MAX_NAME_CHARS));
    }

    #[test]
    fn a_name_of_exactly_eighty_characters_is_kept_whole() {
        let exact = "b".repeat(MAX_NAME_CHARS);
        assert_eq!(safe_name(&exact), exact);
    }

    #[test]
    fn the_cut_counts_characters_and_never_splits_one() {
        // Seventy-nine one-byte characters, then two-byte ones: a cut at
        // eighty bytes would fall inside the first `é`.
        let text = format!("{}{}", "a".repeat(MAX_NAME_CHARS - 1), "é".repeat(5));
        let expected = format!("{}_", "a".repeat(MAX_NAME_CHARS - 1));
        assert_eq!(safe_name(&text), expected);
    }

    #[test]
    fn empty_text_becomes_an_underscore() {
        assert_eq!(safe_name(""), "_");
    }

    #[test]
    fn a_name_made_only_of_dots_becomes_an_underscore() {
        for dots in [".", "..", "...", &".".repeat(MAX_NAME_CHARS + 20)] {
            assert_eq!(safe_name(dots), "_", "{dots}");
        }
    }

    #[test]
    fn dots_next_to_other_characters_are_kept() {
        assert_eq!(safe_name("..a"), "..a");
        assert_eq!(safe_name(".hidden"), ".hidden");
    }

    #[test]
    fn a_path_traversal_attempt_becomes_one_harmless_component() {
        let name = safe_name("../../etc/passwd");
        assert_eq!(name, ".._.._etc_passwd");
        assert_eq!(key_fault(&format!("pots/{name}.json")), None);
    }

    #[test]
    fn a_windows_drive_path_loses_its_colon_and_backslashes() {
        assert_eq!(
            safe_name("C:\\Users\\example-user"),
            "C__Users_example-user"
        );
    }

    #[test]
    fn every_windows_device_name_gets_an_underscore_in_front() {
        let names = device_names();
        assert_eq!(names.len(), 4 + 2 * 9);
        for name in names {
            assert_eq!(safe_name(&name), format!("_{name}"));
        }
    }

    #[test]
    fn a_device_name_is_recognised_in_any_case() {
        for name in device_names() {
            let lower = name.to_ascii_lowercase();
            assert_eq!(safe_name(&lower), format!("_{lower}"));
        }
        assert_eq!(safe_name("cOm7"), "_cOm7");
    }

    #[test]
    fn only_the_part_before_the_first_dot_makes_a_device_name() {
        assert_eq!(safe_name("NUL.json"), "_NUL.json");
        assert_eq!(safe_name("aux.tar.gz"), "_aux.tar.gz");
        assert_eq!(safe_name("LPT1."), "_LPT1.");
        assert_eq!(safe_name("example.CON"), "example.CON");
        assert_eq!(safe_name("example.nul.json"), "example.nul.json");
    }

    #[test]
    fn a_name_that_only_resembles_a_device_name_is_kept() {
        let kept = [
            "CONSOLE", "NULL", "AUX1", "COM", "LPT", "COM0", "LPT0", "COM10", "LPT1a", "_CON",
            "CON_", "CON-1",
        ];
        for name in kept {
            assert_eq!(safe_name(name), name);
        }
    }

    #[test]
    fn a_device_name_followed_by_a_colon_is_no_device_name_any_more() {
        // The colon has become an underscore before the name is looked at.
        assert_eq!(safe_name("COM1:"), "COM1_");
    }

    #[test]
    fn a_device_name_with_its_underscore_still_fits_in_eighty_characters() {
        let extension = "a".repeat(MAX_NAME_CHARS - "CON.".len());
        let name = safe_name(&format!("CON.{extension}"));
        // The underscore is paid for with the last character.
        let expected = format!("_CON.{}", "a".repeat(extension.len() - 1));
        assert_eq!(name, expected);
        assert_eq!(name.chars().count(), MAX_NAME_CHARS);
    }

    #[test]
    fn a_pot_named_like_a_device_gets_a_file_that_is_no_device() {
        // Without the underscore the file would be `nul.json`, which Windows
        // takes for the device.
        assert_eq!(reading_key("nul"), "pots/_nul.json");
    }
}
