//! Which repository a directory belongs to, read straight from `.git`.
//!
//! A profile rule matches on the remotes of the repositories around the
//! directory a session works in. Reading them from the config files rather
//! than asking `git` keeps a hook free of a process start, and works where
//! `git` is not on the hook's PATH.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

mod config;
mod normalize;
mod owner;
mod repo;

pub use normalize::normalize_remote;

use config::{includes, remote_urls};
use owner::Owner;
#[cfg(unix)]
use owner::Uid;
use repo::{candidates, config_text, is_root, roots};

/// The top directory of the working tree that contains `dir`: the nearest
/// ancestor (or `dir` itself) whose `.git` entry leads to a git directory.
/// An entry that leads nowhere, such as an empty directory of that name, is
/// passed over, as git passes over it. The search stops after 64 levels.
/// `home` is the user's home directory, in the spelling `dir` has; which
/// repositories it rules out is said at [`remotes`].
pub fn repo_root(dir: &Path, home: &Path) -> Option<PathBuf> {
    roots(dir, home, Owner::of(home)).next()
}

/// Every remote of every repository around `dir`, normalized with
/// [`normalize_remote`], sorted and without duplicates. Empty when `dir` is
/// in no repository or none of them has a remote.
///
/// All enclosing repositories within 64 levels are asked, not only the
/// nearest. A profile rule on remotes has to hold for everything below a
/// checkout, and `git init` in a subdirectory, or a submodule, would
/// otherwise be a way out of the rule of the repository around it.
///
/// `.git` may be a directory, or a file with a `gitdir:` line as worktrees and
/// submodules have; in a worktree the remotes come from the `commondir`. Each
/// config file is read up to 1 MiB, and only `url` keys of `[remote "…"]`
/// sections count. `[include]`, `[includeIf]` and `insteadOf` are not
/// followed.
///
/// Three kinds of repository are passed over, because another user of the
/// machine could have put them there, and a `.git` that decides the profile
/// of every directory below it would then be theirs to write:
///
/// - one whose root is above `home`, when `dir` lies inside `home`;
/// - one at the root of a file system or a drive, such as `/.git` or
///   `C:\.git`;
/// - on Unix, one whose `.git`, git directory, common directory or config
///   file belongs to another user than `home` does. Where the owner of
///   `home` cannot be read, no repository counts.
///
/// `home` is the user's home directory, in the spelling `dir` has.
pub fn remotes(dir: &Path, home: &Path) -> Vec<String> {
    remotes_owned_by(dir, home, Owner::of(home))
}

/// The remotes of the one repository whose working tree starts at `root`,
/// normalized, sorted and without duplicates: [`remotes`] for a caller that
/// must not look at what lies around `root`. Nothing above `root` is read.
/// Empty when `root` is not the top of a working tree, or is one that
/// [`remotes`] would pass over for its owner.
pub fn remotes_at(root: &Path, home: &Path) -> Vec<String> {
    let owner = Owner::of(home);
    if !is_root(root, owner) {
        return Vec::new();
    }
    let urls = config_text(root, owner).map(|config| remote_urls(&config));
    let unique: BTreeSet<String> = urls
        .into_iter()
        .flatten()
        .filter_map(|url| normalize_remote(&url))
        .collect();
    unique.into_iter().collect()
}

/// Whether a repository around `dir` that [`remotes`] asks has an
/// `[include]` or `[includeIf]` section in the config file it reads. The
/// remotes of an included file are not read, so `doctor` says so.
pub fn has_include(dir: &Path, home: &Path) -> bool {
    let owner = Owner::of(home);
    roots(dir, home, owner)
        .filter_map(|root| config_text(&root, owner))
        .any(|config| includes(&config))
}

/// Whether the file that `file` is open on belongs to the owner of `home`.
/// This is the test a repository has to pass, and a project file is judged by
/// it too ([`crate::project`]). It is asked of the open file, not of its
/// path, so that a path swapped for a link after it was opened cannot change
/// the answer. Off Unix every file passes; a home directory whose owner
/// cannot be read does not pass.
pub fn open_owned_like_home(file: &fs::File, home: &Path) -> bool {
    Owner::of(home).owns_open(file)
}

/// Why [`remotes`] passes over a repository around `dir` on Unix, when it
/// does so for its owner: its files belong to another user than `home`, or
/// the owner of `home` cannot be read. `None` when every repository around
/// `dir` is asked, and always off Unix. `doctor` says so, because a
/// `remotes` rule then cannot match there.
pub fn skipped_for_owner(dir: &Path, home: &Path) -> Option<OwnerSkip> {
    skipped_by(dir, home, Owner::of(home))
}

/// [`skipped_for_owner`] with the owner handed in, for a test.
fn skipped_by(dir: &Path, home: &Path, owner: Owner) -> Option<OwnerSkip> {
    let skipped = candidates(dir, home)
        .any(|candidate| is_root(candidate, Owner::anyone()) && !is_root(candidate, owner));
    if !skipped {
        return None;
    }
    #[cfg(unix)]
    if owner.uid == Uid::Unknown {
        return Some(OwnerSkip::HomeOwnerUnknown);
    }
    Some(OwnerSkip::OtherUser)
}

/// Whether what `path` leads to belongs to the owner of `home`, asked of the
/// path where the file cannot be opened. Off Unix every file passes.
pub fn target_owned_like_home(path: &Path, home: &Path) -> bool {
    Owner::of(home).owns_target(path)
}

/// Why a repository was passed over for its owner; see
/// [`skipped_for_owner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerSkip {
    /// Its files belong to another user than the home directory.
    OtherUser,
    /// The owner of the home directory cannot be read.
    HomeOwnerUnknown,
}

/// [`remotes`] with the owner every repository must have handed in, so that
/// a test can name an owner the files do not have.
fn remotes_owned_by(dir: &Path, home: &Path, owner: Owner) -> Vec<String> {
    let unique: BTreeSet<String> = roots(dir, home, owner)
        .filter_map(|root| config_text(&root, owner))
        .flat_map(|config| remote_urls(&config))
        .filter_map(|url| normalize_remote(&url))
        .collect();
    unique.into_iter().collect()
}

#[cfg(test)]
mod tests;
