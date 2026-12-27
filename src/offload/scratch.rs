//! The directory an offloaded task runs in.
//!
//! Every run gets a directory of its own with a random name, made by this
//! process and empty, below a root that belongs to the user and that nobody
//! else can enter. The task's client gets its `work` directory and nothing
//! else; the settings file the client reads lies next to it, outside.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::error::{Error, Result};
use crate::paths;

/// The name of the root below the temporary directory, followed by the
/// user's id.
const ROOT_NAME: &str = "tokendealer-offload";

/// The lock file of the root: one run at a time.
const LOCK: &str = ".lock";

/// The file whose presence keeps a run's directory for [`KEEP_LONG`].
const KEEP_MARK: &str = "keep";

/// How long a run asked to be kept is kept.
pub(crate) const KEEP_LONG: Duration = Duration::from_secs(7 * 24 * 3600);

/// The directory a run's client works in.
pub(crate) const WORK: &str = "work";

/// The length of a run's id: 128 random bits in hex.
const ID_LEN: usize = 32;

/// A run's directory, with the lock of the root held for as long as it
/// lives.
#[derive(Debug)]
pub(crate) struct Scratch {
    /// The run's id, the name of its directory.
    pub(crate) id: String,
    /// The directory the client works in.
    pub(crate) work: PathBuf,
    /// The settings file the client reads.
    pub(crate) settings: PathBuf,
    /// The lock of the root; released when this is dropped.
    _lock: File,
}

/// The root the runs' directories are made in: `configured`, with `~/`
/// expanded, or the user's own directory below the system's temporary one.
pub(crate) fn root(configured: &str, home: &Path, env: paths::Env) -> PathBuf {
    if !configured.is_empty() {
        return paths::expand_tilde(configured, home);
    }
    let temp = env("TMPDIR")
        .filter(|dir| dir.starts_with('/'))
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    temp.join(format!("{ROOT_NAME}-{}", user_id(home).unwrap_or_default()))
}

/// Make or check the root, take its lock and make a run's directory in it.
/// `owner` is the user id the root must belong to. Refused when the root is
/// a link, not a directory, someone else's or open to others, and when
/// another run holds the lock.
pub(crate) fn prepare(root: &Path, owner: u32, keep: bool) -> Result<Scratch> {
    make_private_dir(root).or_else(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => Ok(()),
        _ => Err(Error::io(root, error)),
    })?;
    check_root(root, owner)?;
    let lock = take_lock(root)?;
    let id = random_id().map_err(|error| Error::io(Path::new("/dev/urandom"), error))?;
    let dir = root.join(&id);
    // `create_dir` fails when anything is there already: the directory is
    // ours and new, never one that was waiting for us.
    make_private_dir(&dir).map_err(|error| Error::io(&dir, error))?;
    let work = dir.join(WORK);
    make_private_dir(&work).map_err(|error| Error::io(&work, error))?;
    let empty = fs::read_dir(&work)
        .map_err(|error| Error::io(&work, error))?
        .next()
        .is_none();
    if !empty {
        return refuse("the run's directory is not empty");
    }
    if keep {
        write_private(&dir.join(KEEP_MARK), b"")?;
    }
    Ok(Scratch {
        settings: dir.join("settings.json"),
        id,
        work,
        _lock: lock,
    })
}

/// A refusal of the scratch directory.
fn refuse<T>(why: &str) -> Result<T> {
    Err(Error::Policy(format!("offload: {why}")))
}

/// Check that the root is a real directory of `owner` that nobody else may
/// enter. The final component is looked at without following a link.
fn check_root(root: &Path, owner: u32) -> Result<()> {
    let meta = fs::symlink_metadata(root).map_err(|error| Error::io(root, error))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return refuse("the root of the run directories is not a plain directory");
    }
    let (uid, mode) = owner_and_mode(&meta);
    if uid != owner {
        return refuse("the root of the run directories belongs to someone else");
    }
    if mode & 0o077 != 0 {
        return refuse("the root of the run directories is open to others; make it mode 700");
    }
    Ok(())
}

/// What is wrong with the root, for `doctor`: `None` when it is sound or
/// not there yet, which the first run mends.
pub(crate) fn root_fault(root: &Path, owner: u32) -> Option<String> {
    if fs::symlink_metadata(root).is_err() {
        return None;
    }
    check_root(root, owner).err().map(|error| error.to_string())
}

/// Take the lock of the root without waiting.
fn take_lock(root: &Path) -> Result<File> {
    let path = root.join(LOCK);
    let file = private_options(OpenOptions::new().write(true).create(true).truncate(false))
        .open(&path)
        .map_err(|error| Error::io(&path, error))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => refuse("another offload run is active"),
        Err(fs::TryLockError::Error(error)) => Err(Error::io(&path, error)),
    }
}

/// Write `content` to a new file that only its owner can read.
pub(crate) fn write_private(path: &Path, content: &[u8]) -> Result<()> {
    private_options(OpenOptions::new().write(true).create_new(true))
        .open(path)
        .and_then(|mut file| file.write_all(content))
        .map_err(|error| Error::io(path, error))
}

/// A new run id: [`ID_LEN`] hex digits from the system's random source.
fn random_id() -> io::Result<String> {
    let mut bytes = [0u8; ID_LEN / 2];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(hex(&bytes))
}

/// Bytes as lower-case hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Random bytes as hex, for the boundary of the output's frame.
pub(crate) fn random_hex(len: usize) -> Result<String> {
    let mut bytes = vec![0u8; len];
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|error| Error::io(Path::new("/dev/urandom"), error))?;
    Ok(hex(&bytes))
}

/// Whether `name` can be a run's directory: [`ID_LEN`] lower-case hex
/// digits.
pub(crate) fn is_run_name(name: &str) -> bool {
    name.len() == ID_LEN && name.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// Remove the runs' directories below `root` that are older than `keep`, or
/// all of them with `all`; a directory with a keep mark is kept
/// [`KEEP_LONG`]. Only direct children with a run's name that are real
/// directories of `owner` are looked at, and nothing is followed through a
/// link. The caller holds the lock of the root, so no run is using one.
/// Returns how many were removed.
pub(crate) fn sweep(root: &Path, owner: u32, keep: Duration, all: bool) -> Result<usize> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(Error::io(root, error)),
    };
    let now = SystemTime::now();
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| is_run_name(name)) else {
            continue;
        };
        let path = root.join(name);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() || owner_and_mode(&meta).0 != owner {
            continue;
        }
        let kept = if path.join(KEEP_MARK).is_file() {
            KEEP_LONG
        } else {
            keep
        };
        let age = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .unwrap_or_default();
        if all || age > kept {
            // `remove_dir_all` does not follow links inside the tree.
            fs::remove_dir_all(&path).map_err(|error| Error::io(&path, error))?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Take the lock of `root` for a sweep that is not part of a run.
pub(crate) fn lock_for_clean(root: &Path, owner: u32) -> Result<Option<File>> {
    if !root.exists() {
        return Ok(None);
    }
    check_root(root, owner)?;
    take_lock(root).map(Some)
}

/// The user id of the owner of `home`, which is who this program runs for.
#[cfg(unix)]
pub(crate) fn user_id(home: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(home).ok().map(|meta| meta.uid())
}

/// No user ids off Unix; offloading is refused there before this is asked.
#[cfg(not(unix))]
pub(crate) fn user_id(_home: &Path) -> Option<u32> {
    None
}

/// The owner and the permission bits of what `meta` describes.
#[cfg(unix)]
fn owner_and_mode(meta: &fs::Metadata) -> (u32, u32) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    (meta.uid(), meta.permissions().mode())
}

/// Off Unix nothing can be told; the check then refuses.
#[cfg(not(unix))]
fn owner_and_mode(_meta: &fs::Metadata) -> (u32, u32) {
    (u32::MAX, 0o777)
}

/// Make a directory that only its owner can enter; fails when anything is
/// there already.
#[cfg(unix)]
fn make_private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(dir)
}

/// Off Unix the directory is made as the system makes it.
#[cfg(not(unix))]
fn make_private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new().create(dir)
}

/// Options for a file only its owner can read.
#[cfg(unix)]
fn private_options(options: &mut OpenOptions) -> &mut OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600)
}

/// Off Unix the file is made as the system makes it.
#[cfg(not(unix))]
fn private_options(options: &mut OpenOptions) -> &mut OpenOptions {
    options
}
