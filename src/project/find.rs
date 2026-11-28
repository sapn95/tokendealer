//! Finding the project file of a directory, and deciding whether to trust it.

use std::fmt;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use crate::git;
use crate::paths;

/// The name of the file, in the directory a tree is rooted at.
pub const FILE_NAME: &str = ".tokendealer.toml";

/// How many directories are looked at on the way up, the start included.
pub(super) const MAX_LEVELS: usize = 64;

/// Why a project file is not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untrusted {
    /// It belongs to another user than the owner of the home directory, or
    /// that owner cannot be read.
    Owner,
    /// Group or others may write to it.
    Writable,
    /// It belongs to the owner of the home directory and cannot be opened or
    /// read, as with mode 0200. It is the user's own file, so `run` does not
    /// go on without it: it may lower `max_mode`.
    Unreadable,
    /// What it leads to is not a regular file.
    NotRegular,
    /// A directory on the way to it cannot be searched, so whether a file is
    /// there is not known. It is the user's tree, and the file may lower
    /// `max_mode`, so `run` does not go on.
    Unsearchable,
    /// This system has no way to open a file here without the risk of
    /// waiting on a FIFO that was swapped in, so project files are not read
    /// at all. `run` does not go on where a file is.
    Unsupported,
}

impl Untrusted {
    /// Whether `run`, which fails closed, stops for a file that is not read
    /// for this reason: it may lower `max_mode`, and treating it as absent
    /// would widen it. A hook goes on without it.
    #[must_use]
    pub fn stops_run(self) -> bool {
        matches!(
            self,
            Self::Unreadable | Self::Unsearchable | Self::Unsupported
        )
    }
}

impl fmt::Display for Untrusted {
    /// Say why, with the way out, as `doctor` and `config check` print it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Owner => {
                "it does not belong to the owner of the home directory, so it is not read"
            }
            Self::Writable => {
                "group or others may write to it, so it is not read; run chmod go-w on it"
            }
            Self::Unreadable => {
                "it cannot be opened by its owner, so it is not read; run chmod u+r on it"
            }
            Self::NotRegular => "it is not a regular file, so it is not read",
            Self::Unsearchable => {
                "a directory on the way to it cannot be searched, so it is not known whether \
                 one is there; run chmod u+x on that directory"
            }
            Self::Unsupported => {
                "project files are not supported on this system, so it is not read"
            }
        })
    }
}

/// The nearest project file at or above `dir`, which is a directory in the
/// spelling [`crate::paths::resolve_dir`] gives. The search stops before the
/// home directory and before the root of the file system, so neither is ever
/// looked in, and after [`MAX_LEVELS`] directories. A directory of the
/// file's name is no file and does not end the search. Anything else of that
/// name does, a FIFO or a device too, so that [`open_trusted`] refuses it by
/// name and `doctor` can say so, instead of the search passing it by. So does
/// a candidate that cannot be asked about for any reason but that nothing is
/// there: [`open_trusted`] then names the reason ([`Untrusted::Unsearchable`]).
/// A symbolic link counts as what it is, an entry, even when its target is
/// missing ([`Untrusted::Unreadable`]).
pub(super) fn nearest(dir: &Path, home: &Path) -> Option<PathBuf> {
    let home = paths::normalize(home);
    dir.ancestors()
        .take(MAX_LEVELS)
        .take_while(|above| above.parent().is_some())
        .take_while(|above| !paths::same_dir(&paths::normalize(above), &home, cfg!(windows)))
        .map(|above| above.join(FILE_NAME))
        .find(|candidate| is_candidate(candidate))
}

/// Whether something stands at `candidate` that the search has to stop at.
/// The directory entry decides, not what it leads to: a symbolic link whose
/// target is missing is a candidate, and [`open_trusted`] then reports it as
/// [`Untrusted::Unreadable`], so it is not passed over as if no file were
/// there. A directory, or a link to one, is no file.
fn is_candidate(candidate: &Path) -> bool {
    match fs::symlink_metadata(candidate) {
        Ok(_) => fs::metadata(candidate).map_or(true, |meta| !meta.is_dir()),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Open the project file `file` if it may be read, and hand back the handle
/// to read it from. The file is opened once. Whether it is a regular file,
/// whose it is and who may write to it are asked of that handle, and the
/// caller reads from the same handle, so that a link swapped in after the
/// check leads nowhere that was not checked. On Unix the file has to belong
/// to the owner of the home directory, which is how the repositories of
/// [`crate::git`] are judged as well ([`crate::git::open_owned_like_home`]),
/// and neither group nor others may write to it: when the path is a symbolic
/// link, it is the owner and the mode of the file it leads to that count.
/// Elsewhere the owner and the mode of a file are not asked, as in
/// [`crate::git`].
pub(super) fn open_trusted(file: &Path, home: &Path) -> Result<File, Untrusted> {
    open_trusted_using(file, home, &open_without_blocking)
}

/// [`open_trusted`] with the way of opening the file handed in, so that a
/// test can stand in for a system that has none that is safe.
pub(super) fn open_trusted_using(
    file: &Path,
    home: &Path,
    open: &dyn Fn(&Path) -> std::io::Result<File>,
) -> Result<File, Untrusted> {
    let handle = open(file).map_err(|error| why_not_opened(file, home, &error))?;
    let meta = handle.metadata().map_err(|_| Untrusted::Unreadable)?;
    if !meta.is_file() {
        return Err(Untrusted::NotRegular);
    }
    if !git::open_owned_like_home(&handle, home) {
        return Err(Untrusted::Owner);
    }
    if writable_by_others(&meta) {
        return Err(Untrusted::Writable);
    }
    Ok(handle)
}

/// `O_NONBLOCK` for an operating system and an architecture, as the system
/// headers of the pairs that have been looked at define it, `None` for any
/// other. The standard library has no name for it, and a dependency for one
/// number is not worth it. The value is not the same on every architecture of
/// one system: Linux has `0o4000` on the architectures listed here, but `0x80`
/// on MIPS, `0x4000` on SPARC and `4` on Alpha, so an architecture that is not
/// listed is not guessed. The BSDs and Apple systems have `0x0004` throughout.
#[cfg(unix)]
pub(super) fn o_nonblock_for(os: &str, arch: &str) -> Option<i32> {
    const LINUX_ARCHITECTURES: [&str; 9] = [
        "x86",
        "x86_64",
        "arm",
        "aarch64",
        "riscv64",
        "s390x",
        "powerpc",
        "powerpc64",
        "loongarch64",
    ];
    match os {
        "linux" | "android" if LINUX_ARCHITECTURES.contains(&arch) => Some(0o4000),
        "macos" | "ios" | "freebsd" | "openbsd" | "netbsd" | "dragonfly" => Some(0x0004),
        _ => None,
    }
}

/// `O_NONBLOCK` of the target this program was built for.
#[cfg(unix)]
fn o_nonblock() -> Option<i32> {
    o_nonblock_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// Open `file` for reading without waiting. A FIFO opened for reading blocks
/// until somebody opens it for writing, and a hook that waits there would
/// hang the session for as long as a cloned repository wants. With
/// `O_NONBLOCK` the open returns at once, and the type is asked of the handle
/// afterwards. Where the flag is not known, the path is asked before it is
/// opened, and that is a race a FIFO swap can still win, so such a target
/// reads no project file at all: the open fails with
/// [`std::io::ErrorKind::Unsupported`], which [`open_trusted`] reports as
/// [`Untrusted::Unsupported`].
#[cfg(unix)]
fn open_without_blocking(file: &Path) -> std::io::Result<File> {
    open_with_flag(file, o_nonblock())
}

/// [`open_without_blocking`] with the value of `O_NONBLOCK` handed in, `None`
/// for a target that has not been looked at.
#[cfg(unix)]
pub(super) fn open_with_flag(file: &Path, nonblock: Option<i32>) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    match nonblock {
        Some(flag) => {
            options.custom_flags(flag);
        }
        None => return Err(std::io::ErrorKind::Unsupported.into()),
    }
    options.open(file)
}

/// Off Unix there is no FIFO to wait on, and a plain open does.
#[cfg(not(unix))]
fn open_without_blocking(file: &Path) -> std::io::Result<File> {
    File::open(file)
}

/// Why `file` could not be opened. A directory or another thing that is no
/// regular file is [`Untrusted::NotRegular`]. A file of another user, whose
/// mode keeps the owner of the home directory out as well, is
/// [`Untrusted::Owner`], as it would be if it could be opened: it is not the
/// user's. Anything else is the user's own file that cannot be opened.
fn why_not_opened(file: &Path, home: &Path, error: &std::io::Error) -> Untrusted {
    if error.kind() == std::io::ErrorKind::Unsupported {
        return Untrusted::Unsupported;
    }
    match fs::metadata(file) {
        Ok(meta) if !meta.is_file() => Untrusted::NotRegular,
        Ok(_) if !git::target_owned_like_home(file, home) => Untrusted::Owner,
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Untrusted::Unsearchable,
        _ => Untrusted::Unreadable,
    }
}

/// Whether group or others may write to the file that `meta` describes.
#[cfg(unix)]
fn writable_by_others(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    const GROUP_AND_OTHERS_WRITE: u32 = 0o022;
    meta.permissions().mode() & GROUP_AND_OTHERS_WRITE != 0
}

/// Off Unix the mode of a file says nothing about who may write to it.
#[cfg(not(unix))]
fn writable_by_others(_meta: &fs::Metadata) -> bool {
    false
}
