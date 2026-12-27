//! Offering profile rules from the git remotes of a directory the user names.
//!
//! The walk stays inside the directory it is given. It does not follow a
//! symbolic link, does not read a hidden directory, does not go into a
//! repository, and reads nothing of a repository but the remotes in its own
//! `.git/config`, through [`git::remotes_at`], which strips credentials.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::git;

/// How many levels below the named directory are looked at. A checkout lives
/// in `<dir>/<repo>` or `<dir>/<group>/<repo>`, rarely deeper.
const MAX_DEPTH: usize = 3;

/// How many directories one scan visits at most.
const MAX_VISITED: usize = 5_000;

/// How many groups are offered at most.
pub const MAX_GROUPS: usize = 20;

/// Directories that hold other people's checkouts or build output, never
/// the user's own repositories.
const SKIPPED: [&str; 2] = ["node_modules", "target"];

/// The repositories of one host and owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteGroup {
    /// What the group is: `git.example.com/team`.
    pub key: String,
    /// The glob a profile rule would hold for it: `git.example.com/team/*`.
    pub pattern: String,
    /// How many of the repositories found have a remote there.
    pub repos: usize,
}

/// The remotes of the repositories below `dir`, grouped by host and owner,
/// the biggest group first.
pub fn scan(dir: &Path, home: &Path) -> Vec<RemoteGroup> {
    scan_counting(dir, home).0
}

/// [`scan`], and how many directories could not be listed and so were left
/// out, so that a caller can say the scan is incomplete instead of offering
/// fewer groups as if that were all there is.
pub fn scan_counting(dir: &Path, home: &Path) -> (Vec<RemoteGroup>, usize) {
    let (repos, unreadable) = repositories(dir, home);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, repo) in repos {
        let keys: BTreeSet<String> = repo.iter().map(|remote| group_key(remote)).collect();
        for key in keys {
            *counts.entry(key).or_default() += 1;
        }
    }
    let mut groups: Vec<RemoteGroup> = counts
        .into_iter()
        .map(|(key, repos)| RemoteGroup {
            pattern: format!("{key}/*"),
            key,
            repos,
        })
        .collect();
    groups.sort_by(|a, b| b.repos.cmp(&a.repos).then_with(|| a.key.cmp(&b.key)));
    groups.truncate(MAX_GROUPS);
    (groups, unreadable)
}

/// The group a remote belongs to: its host and, when the path has a repository
/// below an owner, the owner: `host/owner/repo` is `host/owner`, and anything
/// shorter is the host.
fn group_key(remote: &str) -> String {
    let mut parts = remote.splitn(3, '/');
    let host = parts.next().unwrap_or_default();
    match (parts.next(), parts.next()) {
        (Some(owner), Some(_)) => format!("{host}/{owner}"),
        _ => host.to_string(),
    }
}

/// Every repository at or below `dir` that has remotes, with the remotes,
/// and how many directories could not be listed.
pub(crate) fn repositories(dir: &Path, home: &Path) -> (Vec<(PathBuf, Vec<String>)>, usize) {
    let mut found = Vec::new();
    let mut unreadable = 0;
    let mut queue: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];
    let mut visited = 0;
    while let Some((current, depth)) = queue.pop() {
        visited += 1;
        if visited > MAX_VISITED {
            break;
        }
        if fs::symlink_metadata(current.join(".git")).is_ok() {
            let remotes = git::remotes_at(&current, home);
            if !remotes.is_empty() {
                found.push((current, remotes));
            }
            continue;
        }
        if depth < MAX_DEPTH {
            let Some(dirs) = children(&current) else {
                unreadable += 1;
                continue;
            };
            queue.extend(dirs.into_iter().map(|child| (child, depth + 1)));
        }
    }
    (found, unreadable)
}

/// The directories directly inside `dir` that a scan goes into: no link, no
/// hidden directory and none of [`SKIPPED`]. Sorted, so that a scan that
/// stops at its limit stops at the same place every time. `None` when `dir`
/// or one of its entries cannot be read, so the scan is known to be
/// incomplete; the entries that could be read are still not offered then.
fn children(dir: &Path) -> Option<Vec<PathBuf>> {
    let entries = fs::read_dir(dir).ok()?;
    let entries: Vec<fs::DirEntry> = entries.collect::<Result<_, _>>().ok()?;
    let mut dirs: Vec<PathBuf> = entries
        .into_iter()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            !name.starts_with('.') && !SKIPPED.contains(&name.as_str())
        })
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    dirs.reverse();
    Some(dirs)
}
