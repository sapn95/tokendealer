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
mod tests;
