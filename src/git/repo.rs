//! Finding the repositories around a directory and the files they keep.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::owner::Owner;

/// How many directories [`super::repo_root`] and [`super::remotes`] look at, `dir` included.
pub(super) const MAX_LEVELS: usize = 64;

/// How much of a config file is read.
pub(super) const CONFIG_LIMIT: u64 = 1024 * 1024;

/// How much of a `.git` or `commondir` file is read. Each holds one path, and
/// no system has paths anywhere near this long.
pub(super) const POINTER_LIMIT: u64 = 16 * 1024;

/// The top directory of every working tree around `dir`, the nearest first:
/// `dir` and its ancestors, as far as [`MAX_LEVELS`] reaches, that are the
/// root of a repository.
///
/// Which repositories are passed over is said at [`super::remotes`].
pub(super) fn roots<'a>(
    dir: &'a Path,
    home: &'a Path,
    owner: Owner,
) -> impl Iterator<Item = PathBuf> + 'a {
    candidates(dir, home)
        .filter(move |candidate| is_root(candidate, owner))
        .map(Path::to_path_buf)
}

/// The directories [`roots`] looks at: `dir` and its ancestors within
/// [`MAX_LEVELS`], none above `home` when `dir` lies inside it, and no root
/// of a file system or a drive.
pub(super) fn candidates<'a>(dir: &'a Path, home: &'a Path) -> impl Iterator<Item = &'a Path> + 'a {
    let in_home = dir.starts_with(home);
    dir.ancestors()
        .take(MAX_LEVELS)
        .take_while(move |candidate| !in_home || candidate.starts_with(home))
        .filter(|candidate| !is_volume_root(candidate))
}

/// Whether `path` is the root of a file system or of a drive: `/`, `C:\`,
/// `\\server\share\`. Every user of the machine can reach it, and some can
/// write it.
pub(super) fn is_volume_root(path: &Path) -> bool {
    path.parent().is_none()
}

/// Whether `candidate` is the top of a working tree: its `.git` entry leads
/// to a git directory, and everything on the way belongs to `owner`. The
/// name alone is not enough. Anybody can create an empty `.git` in a
/// subdirectory, git itself looks past it, and so must this, or the
/// subdirectory would lose the remotes of its repository.
pub(super) fn is_root(candidate: &Path, owner: Owner) -> bool {
    if !owner.owns(&candidate.join(".git")) {
        return false;
    }
    git_dir(candidate).is_some_and(|git_dir| is_git_dir(&git_dir, owner))
}

/// Whether `git_dir` holds what every git directory has and this module
/// reads: a `HEAD`, and the config file, which for a linked worktree lies in
/// the common directory. The git directory, the common directory and the
/// config file have to belong to `owner`, and so does the `commondir` file
/// that points a linked worktree at its common directory, when there is one:
/// whoever can change that file chooses the config that is read.
pub(super) fn is_git_dir(git_dir: &Path, owner: Owner) -> bool {
    let pointer = git_dir.join("commondir");
    if fs::symlink_metadata(&pointer).is_ok() && !owner.owns(&pointer) {
        return false;
    }
    let common = common_dir(git_dir);
    let config = common.join("config");
    [git_dir, &common, &config]
        .into_iter()
        .all(|path| owner.owns(path))
        && is_readable_file(&git_dir.join("HEAD"))
        && is_readable_file(&config)
}

/// Whether `path` is a regular file that can be opened for reading. A
/// directory, a pipe or a device of that name does not count.
pub(super) fn is_readable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|entry| entry.is_file()) && fs::File::open(path).is_ok()
}

/// The text of the config file that holds the remotes of the repository
/// whose working tree starts at `root`, or `None` when it cannot be read or
/// does not belong to `owner`. [`is_root`] has checked the same file, but
/// somebody who can rename entries of the working tree may have put another
/// one in its place since, so the owner is asked again of the file that is
/// open, and what is read is that very file.
pub(super) fn config_text(root: &Path, owner: Owner) -> Option<String> {
    let git_dir = git_dir(root)?;
    read_owned(&common_dir(&git_dir).join("config"), CONFIG_LIMIT, owner)
}

/// The directory git keeps its files in for the working tree at `root`:
/// `.git` itself, or where a `.git` file points with its `gitdir:` line. A
/// relative pointer starts at `root`.
pub(super) fn git_dir(root: &Path) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let text = read_bounded(&dot_git, POINTER_LIMIT)?;
    let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    (!target.is_empty()).then(|| root.join(target))
}

/// The directory that holds what all working trees of a repository share, the
/// config file included. A linked worktree names it in a `commondir` file,
/// relative to its own git directory; everything else is its own common
/// directory.
pub(super) fn common_dir(git_dir: &Path) -> PathBuf {
    let pointer = read_bounded(&git_dir.join("commondir"), POINTER_LIMIT).unwrap_or_default();
    match pointer.lines().next().map(str::trim) {
        Some(target) if !target.is_empty() => git_dir.join(target),
        _ => git_dir.to_path_buf(),
    }
}

/// Read at most `limit` bytes of a regular file as text. When the file is
/// longer, the line the cut falls in is dropped: half a URL would be a
/// different URL. Bytes that are not UTF-8 become replacement characters.
pub(super) fn read_bounded(path: &Path, limit: u64) -> Option<String> {
    read_owned(path, limit, Owner::anyone())
}

/// [`read_bounded`] of a file that has to belong to `owner`.
pub(super) fn read_owned(path: &Path, limit: u64, owner: Owner) -> Option<String> {
    // A pipe or a device in place of the file could block a hook for good.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    if !owner.owns_open(&file) {
        return None;
    }
    let mut bytes = Vec::new();
    // One byte past the bound tells a file that fits from one that was cut.
    let wanted = limit.saturating_add(1);
    let read = file.take(wanted).read_to_end(&mut bytes).ok()?;
    if u64::try_from(read).is_ok_and(|read| read > limit) {
        bytes.pop();
        let whole_lines = bytes
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |newline| newline + 1);
        bytes.truncate(whole_lines);
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}
