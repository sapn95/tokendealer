//! Reading and writing one state file: bounded reads, atomic writes and the
//! permissions of what is created.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, Result};

/// The most that is read of a file that holds a decision of the user: the
/// pins, a session record. Such a file is a few kilobytes; a larger one was
/// not written by this program and is treated like one that does not parse.
pub(super) const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// The most that is read of a file that can be rebuilt: a reading, a scan
/// cache. A scan cache grows with the usage it has seen: 50,000 usage entries
/// of a Kiro pot are four megabytes as written here, and a file above the
/// bound reads as missing, which for a cache means scanning every log from
/// its start on every call. So this bound leaves a heavy user room several
/// times over, and still keeps a file this program did not write from filling
/// the memory of a hook.
pub(super) const MAX_REBUILT_BYTES: u64 = 32 * 1024 * 1024;

/// The extension of a file that is being written and not yet renamed.
pub(super) const TEMP_EXTENSION: &str = "tmp";

/// Permissions of a directory the store creates: its owner and nobody else.
#[cfg(unix)]
pub(super) const DIR_MODE: u32 = 0o700;

/// Permissions of a file the store creates: its owner and nobody else.
#[cfg(unix)]
pub(super) const FILE_MODE: u32 = 0o600;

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
pub(super) fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match read_bounded(path, MAX_REBUILT_BYTES)? {
        Found::Bytes(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
        Found::Missing | Found::TooLarge => Ok(None),
    }
}

/// Read a JSON file that holds a decision of the user. Only a missing file is
/// `None`; one larger than [`MAX_FILE_BYTES`] and one that does not parse are
/// errors, see [`invalid`].
pub(super) fn load_strict<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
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
pub(super) fn invalid(path: &Path, fault: String) -> Error {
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
pub(super) fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    store_bytes(path, &encode(path, value)?)
}

/// Write `value` like [`save`], but refuse one that [`load_strict`] would not
/// read back: more than [`MAX_FILE_BYTES`] as written. The file at `path` is
/// then left as it is, so that the decisions in it are not traded for a file
/// that every later strict read reports as damaged.
pub(super) fn save_strict<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = encode(path, value)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        let text = format!("would be larger than {MAX_FILE_BYTES} bytes, so it is not written");
        return Err(Error::io(
            path,
            io::Error::new(io::ErrorKind::InvalidData, text),
        ));
    }
    store_bytes(path, &bytes)
}

/// `value` as the text of a state file: pretty JSON and a line end.
fn encode<T: Serialize>(path: &Path, value: &T) -> Result<Vec<u8>> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|source| Error::io(path, source.into()))?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Put `bytes` at `path`, creating the directories above it.
fn store_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        create_dirs(dir)?;
    }
    replace(path, bytes)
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

/// The size above which a log that [`append_line`] writes to is moved aside
/// to `<name>.1`, which replaces an older one there. A log of a few hundred
/// bytes a day never gets there; the bound keeps one that is written in a
/// loop from filling the disk.
pub(super) const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Add `line` and a newline to the end of the log at `path`, creating it and
/// the directories above it. The line goes out in one write to a file opened
/// for appending. A log above [`MAX_LOG_BYTES`] is moved to `<name>.1`
/// first. The caller holds the lock of the store, so that two hooks cannot
/// both find the log too large and the second move the first one's new log
/// over the old one.
pub(super) fn append_line(path: &Path, line: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        create_dirs(dir)?;
    }
    if fs::metadata(path).is_ok_and(|meta| meta.len() > MAX_LOG_BYTES) {
        // A rename that fails leaves the log growing, which is no reason to
        // lose the line.
        let _ = fs::rename(path, with_suffix(path, "1"));
    }
    let mut bytes = Vec::with_capacity(line.len() + 1);
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    private(OpenOptions::new().append(true).create(true))
        .open(path)
        .and_then(|mut file| file.write_all(&bytes))
        .map_err(|source| Error::io(path, source))
}

/// A name for a temporary file next to `target` that no other writer uses.
/// The process id tells processes apart and the counter the threads of one
/// process. The time tells a process from an earlier one that had the same
/// id and left a file behind.
pub(super) fn temp_path(target: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let pid = std::process::id();
    with_suffix(target, &format!("{pid}.{count}.{nanos}.{TEMP_EXTENSION}"))
}

/// `path` with `.suffix` added to its file name.
pub(super) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

/// Create `dir` and the directories above it that are missing. On Unix the
/// new ones are for their owner only; directories that exist are left alone.
pub(super) fn create_dirs(dir: &Path) -> Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, DIR_MODE);
    builder.create(dir).map_err(|source| Error::io(dir, source))
}

/// Make a file that `options` creates readable by its owner only. This is a
/// Unix rule; elsewhere the file inherits the access rules of its directory.
pub(super) fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, FILE_MODE);
    options
}

/// Whether the file name of `path` ends in `.extension`.
pub(super) fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|found| found == extension)
}
