//! Which repository a directory belongs to, read straight from `.git`.
//!
//! A profile rule matches on the remotes of the repositories around the
//! directory a session works in. Reading them from the config files rather
//! than asking `git` keeps a hook free of a process start, and works where
//! `git` is not on the hook's PATH.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// How many directories [`repo_root`] and [`remotes`] look at, `dir` included.
const MAX_LEVELS: usize = 64;

/// How much of a config file is read.
const CONFIG_LIMIT: u64 = 1024 * 1024;

/// How much of a `.git` or `commondir` file is read. Each holds one path, and
/// no system has paths anywhere near this long.
const POINTER_LIMIT: u64 = 16 * 1024;

/// The longest remote URL that is kept, in characters. A remote is shown to
/// the user and to the assistant, and no real one comes near this.
const MAX_REMOTE_CHARS: usize = 200;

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
/// Some repositories are not asked, because somebody else may have put them
/// there; see [`roots`]. `home` is the user's home directory, in the spelling
/// `dir` has.
pub fn remotes(dir: &Path, home: &Path) -> Vec<String> {
    remotes_owned_by(dir, home, Owner::of(home))
}

/// Whether a repository around `dir` that [`remotes`] asks has an
/// `[include]` or `[includeIf]` section in the config file it reads. The
/// remotes of an included file are not read, so `doctor` says so.
pub fn has_include(dir: &Path, home: &Path) -> bool {
    roots(dir, home, Owner::of(home))
        .filter_map(|root| config_text(&root))
        .any(|config| includes(&config))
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
        .filter_map(|root| config_text(&root))
        .flat_map(|config| remote_urls(&config))
        .filter_map(|url| normalize_remote(&url))
        .collect();
    unique.into_iter().collect()
}

/// The top directory of every working tree around `dir`, the nearest first:
/// `dir` and its ancestors, as far as [`MAX_LEVELS`] reaches, that are the
/// root of a repository.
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
fn roots<'a>(dir: &'a Path, home: &'a Path, owner: Owner) -> impl Iterator<Item = PathBuf> + 'a {
    candidates(dir, home)
        .filter(move |candidate| is_root(candidate, owner))
        .map(Path::to_path_buf)
}

/// The directories [`roots`] looks at: `dir` and its ancestors within
/// [`MAX_LEVELS`], none above `home` when `dir` lies inside it, and no root
/// of a file system or a drive.
fn candidates<'a>(dir: &'a Path, home: &'a Path) -> impl Iterator<Item = &'a Path> + 'a {
    let in_home = dir.starts_with(home);
    dir.ancestors()
        .take(MAX_LEVELS)
        .take_while(move |candidate| !in_home || candidate.starts_with(home))
        .filter(|candidate| !is_volume_root(candidate))
}

/// Whether `path` is the root of a file system or of a drive: `/`, `C:\`,
/// `\\server\share\`. Every user of the machine can reach it, and some can
/// write it.
fn is_volume_root(path: &Path) -> bool {
    path.parent().is_none()
}

/// Whether `candidate` is the top of a working tree: its `.git` entry leads
/// to a git directory, and everything on the way belongs to `owner`. The
/// name alone is not enough. Anybody can create an empty `.git` in a
/// subdirectory, git itself looks past it, and so must this, or the
/// subdirectory would lose the remotes of its repository.
fn is_root(candidate: &Path, owner: Owner) -> bool {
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
fn is_git_dir(git_dir: &Path, owner: Owner) -> bool {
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
fn is_readable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|entry| entry.is_file()) && fs::File::open(path).is_ok()
}

/// The user a repository has to belong to: the owner of the home directory.
/// Only Unix is asked; elsewhere every file passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Owner {
    /// The user id a file must have.
    #[cfg(unix)]
    uid: Uid,
}

/// Which user id [`Owner`] stands for.
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Uid {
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
    fn of(home: &Path) -> Self {
        use std::os::unix::fs::MetadataExt;
        let uid = fs::metadata(home).map_or(Uid::Unknown, |meta| Uid::Of(meta.uid()));
        Self { uid }
    }

    /// Everybody: off Unix the owner of a file is not asked.
    #[cfg(not(unix))]
    fn of(_home: &Path) -> Self {
        Self {}
    }

    /// Everybody: every file belongs to this owner.
    #[cfg(unix)]
    fn anyone() -> Self {
        Self { uid: Uid::Anyone }
    }

    /// Everybody, as everywhere off Unix.
    #[cfg(not(unix))]
    fn anyone() -> Self {
        Self {}
    }

    /// Whether `path` belongs to this owner: the entry itself, and where it
    /// is a symbolic link, what it leads to as well. A path that cannot be
    /// read belongs to nobody but [`Uid::Anyone`].
    #[cfg(unix)]
    fn owns(self, path: &Path) -> bool {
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
    fn owns(self, _path: &Path) -> bool {
        true
    }
}

/// Reduce a remote URL to `host/path`: lower-case host, no scheme, no user or
/// password, no port, no `.git` suffix and no trailing slash.
///
/// `git@git.example.com:team/repo.git`, `ssh://git@git.example.com:7999/team/repo.git`
/// and `https://user:secret@git.example.com/team/repo` all become
/// `git.example.com/team/repo`. A local path or anything without a host is
/// `None`. The credentials of a URL never appear in the result.
pub fn normalize_remote(url: &str) -> Option<String> {
    let url = url.trim();
    // The result is shown to the user, and a control character in it could
    // rewrite the terminal. No real remote has one.
    if url.chars().any(char::is_control) {
        return None;
    }
    let (authority, path) = match url.split_once("://") {
        Some((scheme, rest)) => url_parts(scheme, rest)?,
        None => scp_parts(url)?,
    };
    // An `@` belongs in front of the host. One behind it means the text was
    // split in the wrong place, as a password with a slash or a colon in it
    // does, and the path would then show a piece of that password.
    if path.contains('@') {
        return None;
    }
    let host = host_of(authority)?;
    let path = repository_path(path);
    let remote = if path.is_empty() {
        host
    } else {
        format!("{host}/{path}")
    };
    // The result is shown to the user and to the assistant, and free text
    // could talk to the assistant. No real host and path has a blank or
    // anything outside this set; the brackets are those of an IPv6 address.
    // It is checked after the user and the password are gone, which may
    // hold any character.
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "._~:/@%+-[]".contains(c);
    (remote.chars().count() <= MAX_REMOTE_CHARS && remote.chars().all(is_plain)).then_some(remote)
}

/// The text of the config file that holds the remotes of the repository
/// whose working tree starts at `root`, or `None` when it cannot be read.
fn config_text(root: &Path) -> Option<String> {
    let git_dir = git_dir(root)?;
    read_bounded(&common_dir(&git_dir).join("config"), CONFIG_LIMIT)
}

/// The directory git keeps its files in for the working tree at `root`:
/// `.git` itself, or where a `.git` file points with its `gitdir:` line. A
/// relative pointer starts at `root`.
fn git_dir(root: &Path) -> Option<PathBuf> {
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
fn common_dir(git_dir: &Path) -> PathBuf {
    let pointer = read_bounded(&git_dir.join("commondir"), POINTER_LIMIT).unwrap_or_default();
    match pointer.lines().next().map(str::trim) {
        Some(target) if !target.is_empty() => git_dir.join(target),
        _ => git_dir.to_path_buf(),
    }
}

/// Read at most `limit` bytes of a regular file as text. When the file is
/// longer, the line the cut falls in is dropped: half a URL would be a
/// different URL. Bytes that are not UTF-8 become replacement characters.
fn read_bounded(path: &Path, limit: u64) -> Option<String> {
    // A pipe or a device in place of the file could block a hook for good.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    // One byte past the bound tells a file that fits from one that was cut.
    let wanted = limit.saturating_add(1);
    let read = fs::File::open(path)
        .ok()?
        .take(wanted)
        .read_to_end(&mut bytes)
        .ok()?;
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

/// Whether a git config file has an `[include]` or an `[includeIf "…"]`
/// section, in whatever case git accepts.
fn includes(config: &str) -> bool {
    let config = config.strip_prefix('\u{feff}').unwrap_or(config);
    let headers = config
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix('['));
    headers.map(str::trim_start).any(|header| {
        let name_end = header
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(header.len());
        header.get(..name_end).is_some_and(|name| {
            name.eq_ignore_ascii_case("include") || name.eq_ignore_ascii_case("includeif")
        })
    })
}

/// The value of every `url` key in a `[remote "…"]` section of a git config
/// file, in file order. The file is read the way git reads it, as far as that
/// decides where a section starts and what a value is; a line git would
/// reject is skipped.
fn remote_urls(config: &str) -> Vec<String> {
    // Editors on Windows put a byte order mark in front, and git skips it.
    let config = config.strip_prefix('\u{feff}').unwrap_or(config);
    let mut urls = Vec::new();
    let mut in_remote = false;
    let mut lines = config.lines();
    while let Some(line) = lines.next() {
        let mut line = line.trim_start();
        if let Some(header) = line.strip_prefix('[') {
            // A header that cannot be read starts a section of no interest.
            let (is_remote, rest) = section_header(header).unwrap_or((false, ""));
            in_remote = is_remote;
            // A key may follow its header on the same line.
            line = rest.trim_start();
        }
        let Some((name, raw)) = key_and_raw_value(line) else {
            continue;
        };
        // The value is read even when it is not wanted, because it may run on
        // into the next lines.
        let value = value(raw, &mut lines);
        if in_remote && name.eq_ignore_ascii_case("url") {
            urls.push(value);
        }
    }
    urls
}

/// Read a section header from the text after its `[`: whether it names a
/// remote, and the text after its `]`. Git accepts `[remote "origin"]`, any
/// case of `remote`, any blanks before the quote, and the old `[remote.origin]`.
/// A bare `[remote]` has no remote to name and does not count.
fn section_header(text: &str) -> Option<(bool, &str)> {
    let name_end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.'))?;
    let (name, rest) = text.split_at_checked(name_end)?;
    if let Some(rest) = rest.strip_prefix(']') {
        let is_remote = name
            .split_once('.')
            .is_some_and(|(section, _)| section.eq_ignore_ascii_case("remote"));
        return Some((is_remote, rest));
    }
    let rest = after_subsection(rest.trim_start().strip_prefix('"')?)?;
    Some((name.eq_ignore_ascii_case("remote"), rest.strip_prefix(']')?))
}

/// The text after the quote that closes a subsection name; `text` starts
/// right after the opening quote. A backslash makes the next character part
/// of the name, so `\"` does not close it and a `]` inside it ends nothing.
fn after_subsection(text: &str) -> Option<&str> {
    let mut chars = text.chars();
    loop {
        match chars.next()? {
            '\\' => {
                chars.next()?;
            }
            '"' => return Some(chars.as_str()),
            _ => {}
        }
    }
}

/// Split a `name = value` line into the name and the text after the `=`.
/// `None` for a blank line, a comment, a key without a value, and anything
/// that is not a key.
fn key_and_raw_value(line: &str) -> Option<(&str, &str)> {
    let name_end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(line.len());
    let (name, rest) = line.split_at_checked(name_end)?;
    let raw = rest.trim_start().strip_prefix('=')?;
    (!name.is_empty()).then_some((name, raw))
}

/// Read a value the way git does: blanks around it are dropped, a `#` or `;`
/// outside double quotes starts a comment, the quotes themselves are not part
/// of the value, and a backslash escapes the next character. A backslash at
/// the end of a line continues the value on the next one, which is why the
/// remaining `lines` are passed in.
fn value<'a>(raw: &'a str, lines: &mut impl Iterator<Item = &'a str>) -> String {
    let mut value = String::new();
    // The length up to the last character that is not a trailing blank.
    let mut kept = 0;
    let mut quoted = false;
    let mut chars = raw.trim_start().chars();
    loop {
        match chars.next() {
            Some('"') => {
                quoted = !quoted;
                kept = value.len();
            }
            Some('\\') => match chars.next() {
                Some(escaped) => {
                    value.push(unescaped(escaped));
                    kept = value.len();
                }
                None => match lines.next() {
                    Some(next) => chars = next.chars(),
                    None => break,
                },
            },
            Some('#' | ';') if !quoted => break,
            Some(c) => {
                value.push(c);
                if quoted || !c.is_whitespace() {
                    kept = value.len();
                }
            }
            None => break,
        }
    }
    value.truncate(kept);
    value
}

/// The character an escape stands for: `\n`, `\t` and `\b` as git defines
/// them, and any other character for itself, which covers `\"` and `\\`.
fn unescaped(escaped: char) -> char {
    match escaped {
        'n' => '\n',
        't' => '\t',
        'b' => '\u{8}',
        other => other,
    }
}

/// Split the text after `scheme://` into `[user[:password]@]host[:port]` and
/// the path. `None` for `file://`, which names a local repository, and for a
/// scheme that is not one, which makes the text a local path with `://` in it.
fn url_parts<'a>(scheme: &str, rest: &'a str) -> Option<(&'a str, &'a str)> {
    let is_scheme = !scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !is_scheme || scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    Some(rest.split_once('/').unwrap_or((rest, "")))
}

/// Split the short form `[user@]host:path` into `[user@]host` and the path.
/// `None` when the text is a local path instead: no colon, a separator before
/// the colon, or a single letter before it, which is a Windows drive. The
/// drive rule holds on every system so that the same config reads the same
/// everywhere.
fn scp_parts(url: &str) -> Option<(&str, &str)> {
    let (before_colon, after_colon) = url.split_once(':')?;
    let (authority, path) = if before_colon.contains('[') {
        // An IPv6 address in brackets has colons of its own; the host ends
        // at the bracket.
        let (authority, rest) = url.split_at_checked(url.find("]:")? + 1)?;
        (authority, rest.strip_prefix(':')?)
    } else {
        (before_colon, after_colon)
    };
    let is_drive = authority.len() == 1 && authority.chars().all(|c| c.is_ascii_alphabetic());
    let is_local = is_drive || authority.contains(['/', '\\']);
    (!is_local).then_some((authority, path))
}

/// The host in `[user[:password]@]host[:port]`, in lower case and without the
/// rest. `None` when there is no host, or when the port is not a number: then
/// the text is not what it seemed, and guessing could let a piece of a
/// password through.
fn host_of(authority: &str) -> Option<String> {
    // Everything up to the last `@` is user and password.
    let host_and_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host_and_port)| host_and_port);
    let (host, port) = if host_and_port.starts_with('[') {
        // An IPv6 address keeps its brackets, so its colons cannot be taken
        // for the one before a port.
        let (host, rest) = host_and_port.split_at_checked(host_and_port.find(']')? + 1)?;
        let port = if rest.is_empty() {
            rest
        } else {
            rest.strip_prefix(':')?
        };
        (host, port)
    } else {
        host_and_port
            .rsplit_once(':')
            .unwrap_or((host_and_port, ""))
    };
    let is_host =
        !host.is_empty() && host != "[]" && (host.starts_with('[') || !host.contains(':'));
    let is_port = port.bytes().all(|byte| byte.is_ascii_digit());
    (is_host && is_port).then(|| host.to_ascii_lowercase())
}

/// The path of a repository on its host without what differs between two
/// spellings of the same remote: slashes at either end and a `.git` suffix.
fn repository_path(path: &str) -> &str {
    let path = path.trim_matches('/');
    path.strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/')
}

#[cfg(test)]
mod tests;
