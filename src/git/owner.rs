//! Whose files a repository may be made of.

#[cfg(unix)]
use std::fs;
use std::path::Path;

/// The user a repository has to belong to: the owner of the home directory.
/// Only Unix is asked; elsewhere every file passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Owner {
    /// The user id a file must have.
    #[cfg(unix)]
    pub(super) uid: Uid,
}

/// Which user id [`Owner`] stands for.
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Uid {
    /// This one.
    Of(u32),
    /// None: the owner of the home directory cannot be read.
    Unknown,
    /// Every one, for telling why a repository was passed over.
    Anyone,
}

impl Owner {
    /// The owner of `home`.
    #[cfg(unix)]
    pub(super) fn of(home: &Path) -> Self {
        use std::os::unix::fs::MetadataExt;
        let uid = fs::metadata(home).map_or(Uid::Unknown, |meta| Uid::Of(meta.uid()));
        Self { uid }
    }

    /// Everybody: off Unix the owner of a file is not asked.
    #[cfg(not(unix))]
    pub(super) fn of(_home: &Path) -> Self {
        Self {}
    }

    /// Everybody: every file belongs to this owner.
    #[cfg(unix)]
    pub(super) fn anyone() -> Self {
        Self { uid: Uid::Anyone }
    }

    /// Everybody, as everywhere off Unix.
    #[cfg(not(unix))]
    pub(super) fn anyone() -> Self {
        Self {}
    }

    /// Whether `path` belongs to this owner: the entry itself, and where it
    /// is a symbolic link, what it leads to as well. A path that cannot be
    /// read belongs to nobody but [`Uid::Anyone`].
    #[cfg(unix)]
    pub(super) fn owns(self, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let uid = match self.uid {
            Uid::Of(uid) => uid,
            Uid::Unknown => return false,
            Uid::Anyone => return true,
        };
        let owned = |meta: fs::Metadata| meta.uid() == uid;
        fs::symlink_metadata(path).is_ok_and(owned) && fs::metadata(path).is_ok_and(owned)
    }

    /// Always true: off Unix the owner of a file is not asked.
    #[cfg(not(unix))]
    pub(super) fn owns(self, _path: &Path) -> bool {
        true
    }

    /// Whether what `path` leads to belongs to this owner, as the metadata
    /// of the path says. Asked of a file that could not be opened, to tell
    /// one of the owner's own from a stranger's.
    #[cfg(unix)]
    pub(super) fn owns_target(self, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        match self.uid {
            Uid::Of(uid) => fs::metadata(path).is_ok_and(|meta| meta.uid() == uid),
            Uid::Unknown => false,
            Uid::Anyone => true,
        }
    }

    /// Always true: off Unix the owner of a file is not asked.
    #[cfg(not(unix))]
    pub(super) fn owns_target(self, _path: &Path) -> bool {
        true
    }

    /// Whether the file that `file` is open on belongs to this owner. Asked
    /// of the open file, not of its path: the path may lead somewhere else
    /// than when it was last asked.
    #[cfg(unix)]
    pub(super) fn owns_open(self, file: &fs::File) -> bool {
        use std::os::unix::fs::MetadataExt;
        match self.uid {
            Uid::Of(uid) => file.metadata().is_ok_and(|meta| meta.uid() == uid),
            Uid::Unknown => false,
            Uid::Anyone => true,
        }
    }

    /// Always true: off Unix the owner of a file is not asked.
    #[cfg(not(unix))]
    pub(super) fn owns_open(self, _file: &std::fs::File) -> bool {
        true
    }
}
