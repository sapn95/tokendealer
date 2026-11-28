//! Writing a planned file: checked, backed up, and replaced in one step.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::clients::FilePlan;
use crate::error::{Error, Result};
use crate::time::Unix;

use super::files::{read_up_to, sibling};
use super::plan::COMMAND_NAME;
use super::preview::is_removal;

/// The most symbolic links [`real_path`] follows from one path. A longer
/// chain is taken for a loop.
const MAX_LINK_HOPS: usize = 16;

/// The most backups of one file that one second may hold. Nobody changes a
/// settings file this often by hand; the bound keeps a loop gone wrong from
/// filling a directory.
pub(super) const MAX_BACKUPS_PER_SECOND: u32 = 100;

/// What became of one planned file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The file, as the plan named it.
    pub path: PathBuf,
    /// Whether it was written or removed.
    pub changed: bool,
    /// Where the previous content was kept, if a backup was made.
    pub backup: Option<PathBuf>,
}

/// Carry out one planned file.
///
/// - The file must still hold what the plan was made from, `plan.before`,
///   where `None` means that there is no file. Otherwise nothing is touched
///   and the answer is [`crate::Error::Io`]: a change made between preview and
///   apply is not ours to overwrite. The comparison comes right before the
///   write, which narrows the gap to an instant but cannot close it.
/// - A plan with empty content and without a backup means "delete this
///   file": it is removed if it is there, and `changed` says whether it was.
/// - A file that already has the planned content is left untouched.
/// - Otherwise the new content is written to a temporary file in the same
///   directory and renamed into place, with the permissions of the file it
///   replaces. Parent directories are created. With `plan.backup` the
///   previous content is first kept next to the file as
///   `<name>.tokendealer-backup-<unix time>`, or with `.1`, `.2` and so on
///   behind that while a backup of the same second has the name: no backup
///   is ever written over.
///
/// A symbolic link is followed: what is compared, backed up and replaced is
/// the file it leads to, and the link stays a link. Only a removal takes the
/// path as it is named and deletes the link, not what it points at.
pub fn apply(plan: &FilePlan, now: Unix) -> Result<Outcome> {
    apply_with(plan, now, Mode::Keep)
}

/// [`apply`] for a file that must be for its owner alone, such as the
/// configuration: the replacement is created owner-only and stays that way,
/// so it is never readable by others, not while it is written and not after
/// it has taken the place of a file that others could read.
pub fn apply_private(plan: &FilePlan, now: Unix) -> Result<Outcome> {
    apply_with(plan, now, Mode::Private)
}

/// What the replacement file does about the permissions of the file it
/// replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// Take them over, so that a file keeps its access rules.
    Keep,
    /// Leave the replacement owner-only.
    Private,
}

/// [`apply`], with the choice of what the replacement's permissions are.
fn apply_with(plan: &FilePlan, now: Unix, mode: Mode) -> Result<Outcome> {
    let real = real_path(&plan.path)?;
    require_as_planned(plan, &real)?;
    let before = plan.before.as_deref();
    let outcome = |changed, backup| Outcome {
        path: plan.path.clone(),
        changed,
        backup,
    };
    if is_removal(plan) {
        if before.is_some() {
            fs::remove_file(&plan.path).map_err(|source| Error::io(&plan.path, source))?;
            remove_command_dir(&plan.path);
        }
        return Ok(outcome(before.is_some(), None));
    }
    if before == Some(plan.content.as_str()) {
        return Ok(outcome(false, None));
    }
    let backup = match before {
        Some(old) if plan.backup => Some(back_up(&real, old, now)?),
        _ => None,
    };
    replace(&real, &plan.content, mode)?;
    Ok(outcome(true, backup))
}

/// After the command file is gone, its folder `skills/td` goes too, so that
/// no client lists an empty command. Only an empty folder is removed, and a
/// failure leaves it: the command is gone either way.
fn remove_command_dir(file: &Path) {
    let Some(dir) = file.parent() else {
        return;
    };
    let is_command = file.file_name().is_some_and(|name| name == "SKILL.md")
        && dir.file_name().is_some_and(|name| name == COMMAND_NAME);
    if is_command {
        let _ = fs::remove_dir(dir);
    }
}

/// The file a path leads to: the path itself, or what its symbolic link
/// points at, link after link. Users keep settings files in a repository of
/// their own and link them into place; a rename onto the link would cut that
/// tie, so every write goes to the real file. Only the last component is
/// looked at, the system follows links in the directories above it.
fn real_path(path: &Path) -> Result<PathBuf> {
    let mut real = path.to_path_buf();
    for _ in 0..MAX_LINK_HOPS {
        // Whatever cannot be read as a link is not one: a file, or nothing yet.
        let Ok(target) = fs::read_link(&real) else {
            return Ok(real);
        };
        // A relative target starts at the directory the link is in.
        real = match real.parent() {
            Some(dir) => dir.join(target),
            None => target,
        };
    }
    let source = io::Error::new(io::ErrorKind::InvalidInput, "too many symbolic links");
    Err(Error::io(path, source))
}

/// Refuse to go on when the file at `real` does not hold what the plan was
/// made from. The error names the path of the plan, the one the user knows.
fn require_as_planned(plan: &FilePlan, real: &Path) -> Result<()> {
    let planned_from = plan.before.as_deref().map(str::as_bytes);
    // One byte more than expected is enough to tell a longer file apart.
    let limit = planned_from.map_or(0, <[u8]>::len).saturating_add(1);
    if read_up_to(real, limit)?.as_deref() == planned_from {
        return Ok(());
    }
    let why = "changed since the plan was made; nothing was written, run the command again";
    Err(Error::io(&plan.path, io::Error::other(why)))
}

/// Keep `content`, which is what the file at `path` holds, next to it and
/// return where; [`new_backup`] names the file. The bytes are those `apply`
/// has just compared with the file, so they need no second read.
fn back_up(path: &Path, content: &str, now: Unix) -> Result<PathBuf> {
    let (backup, mut file) = new_backup(path, now)?;
    let failed = |source| Error::io(&backup, source);
    file.write_all(content.as_bytes()).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    Ok(backup)
}

/// Create the backup file for the file at `path` under the first name that
/// is free: `<name>.tokendealer-backup-<unix time>`, and when a backup of
/// the same second has that name, the same with `.1`, `.2` and so on behind
/// it. An install and its removal can follow each other within one second,
/// and neither may fail over the name of a backup or write over an older
/// one.
fn new_backup(path: &Path, now: Unix) -> Result<(PathBuf, fs::File)> {
    let numbered = (1..MAX_BACKUPS_PER_SECOND).map(|count| format!(".{count}"));
    for suffix in std::iter::once(String::new()).chain(numbered) {
        let backup = sibling(path, &format!(".tokendealer-backup-{now}{suffix}"))?;
        match create_private(&backup) {
            Ok(file) => return Ok((backup, file)),
            Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {}
            Err(source) => return Err(Error::io(&backup, source)),
        }
    }
    let why = "too many backups of this file from one second";
    let source = io::Error::new(io::ErrorKind::AlreadyExists, why);
    Err(Error::io(path, source))
}

/// Create a file for a backup or for a replacement. It must not exist yet: a
/// backup made earlier in the same second holds older content, and writing
/// over it would lose exactly that; [`new_backup`] then tries the next name.
/// On Unix only its owner may read it, whatever the original allowed, because
/// a settings file can hold a token. Windows has no such mode; there the file
/// gets the access rules of its directory.
fn create_private(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Put `content` in place of the file at `path` in one step, so that a client
/// reading the file at that moment sees the old or the new content and never
/// half of one.
pub(super) fn replace(path: &Path, content: &str, mode: Mode) -> Result<()> {
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|source| Error::io(parent, source))?;
    }
    // In the same directory, because a rename across file systems is a copy.
    let temporary = sibling(path, &format!(".tokendealer-tmp-{}", std::process::id()))?;
    let done = write_new(&temporary, content, path, mode)
        .and_then(|()| fs::rename(&temporary, path).map_err(|source| Error::io(path, source)));
    if done.is_err() {
        // Best effort: the error that is reported is the one that stopped us.
        let _ = fs::remove_file(&temporary);
    }
    done
}

/// Create the temporary file with `content`, flushed to disk. It is created
/// for its owner alone, so that no one else can open it while it is still
/// empty and keep the descriptor until the content arrives. Before anything
/// is written it takes the permissions of the file it is about to replace, so
/// a settings file that only its owner may read stays that way. With
/// [`Mode::Private`] it does not, and stays owner-only.
pub(super) fn write_new(
    temporary: &Path,
    content: &str,
    replaces: &Path,
    mode: Mode,
) -> Result<()> {
    let failed = |source| Error::io(temporary, source);
    let mut file = create_private(temporary).map_err(failed)?;
    if mode == Mode::Keep
        && let Ok(existing) = fs::metadata(replaces)
    {
        file.set_permissions(existing.permissions())
            .map_err(failed)?;
    }
    file.write_all(content.as_bytes()).map_err(failed)?;
    file.sync_all().map_err(failed)
}
