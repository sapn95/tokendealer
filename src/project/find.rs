//! Finding the project file of a directory, and deciding whether to trust it.

use std::fmt;
use std::fs;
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
        })
    }
}

/// The nearest project file at or above `dir`, which is a directory in the
/// spelling [`crate::paths::resolve_dir`] gives. The search stops before the
/// home directory and before the root of the file system, so neither is ever
/// looked in, and after [`MAX_LEVELS`] directories. A directory of the
/// file's name is no file and does not end the search.
pub(super) fn nearest(dir: &Path, home: &Path) -> Option<PathBuf> {
    let home = paths::normalize(home);
    dir.ancestors()
        .take(MAX_LEVELS)
        .take_while(|above| above.parent().is_some())
        .take_while(|above| !paths::same_dir(&paths::normalize(above), &home, cfg!(windows)))
        .map(|above| above.join(FILE_NAME))
        .find(|candidate| fs::metadata(candidate).is_ok_and(|meta| meta.is_file()))
}

/// Whether the project file `file` may be read. On Unix it has to belong to
/// the owner of the home directory, which is how the repositories of
/// [`crate::git`] are judged as well, and neither group nor others may write
/// to it: the owner and the mode of the file it leads to count when it is a
/// symbolic link. Elsewhere every file passes, as in [`crate::git`].
pub(super) fn trust(file: &Path, home: &Path) -> Result<(), Untrusted> {
    if !git::owned_like_home(file, home) {
        return Err(Untrusted::Owner);
    }
    if writable_by_others(file) {
        return Err(Untrusted::Writable);
    }
    Ok(())
}

/// Whether group or others may write to `file`. A file that cannot be looked
/// at counts as writable.
#[cfg(unix)]
fn writable_by_others(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    const GROUP_AND_OTHERS_WRITE: u32 = 0o022;
    fs::metadata(file).map_or(true, |meta| {
        meta.permissions().mode() & GROUP_AND_OTHERS_WRITE != 0
    })
}

/// Off Unix the mode of a file says nothing about who may write to it.
#[cfg(not(unix))]
fn writable_by_others(_file: &Path) -> bool {
    false
}
