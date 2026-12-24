//! Where tokendealer keeps its files, and how paths in rules are read.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, Result};

/// A lookup of environment variables. Passed in rather than read globally so a
/// test can describe a machine without changing its own environment.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The directories tokendealer works with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// The user's home directory.
    pub home: PathBuf,
    /// The configuration file.
    pub config_file: PathBuf,
    /// The directory for readings, pins and session records.
    pub state_dir: PathBuf,
}

/// The directory below the configuration and state locations that is ours.
const APP: &str = "tokendealer";

/// Read a variable from the real process environment. Unset, empty and
/// non-Unicode values are all `None`.
pub fn process_env(name: &str) -> Option<String> {
    usable(std::env::var_os(name))
}

/// Work out the directories from the environment.
///
/// - `TOKENDEALER_CONFIG` names the configuration file and `TOKENDEALER_STATE`
///   the state directory; each wins over everything below.
/// - On Windows the file is `%APPDATA%\tokendealer\config.toml` and the state
///   is `%LOCALAPPDATA%\tokendealer`; where a variable is missing, its usual
///   place `AppData\Roaming` or `AppData\Local` below the home directory
///   stands in. The XDG variables are not read there.
/// - Everywhere else, macOS included, the XDG layout applies:
///   `$XDG_CONFIG_HOME/tokendealer/config.toml` (default `~/.config`) and
///   `$XDG_STATE_HOME/tokendealer` (default `~/.local/state`).
///
/// A value of `TOKENDEALER_CONFIG`, `TOKENDEALER_STATE`, `XDG_CONFIG_HOME` or
/// `XDG_STATE_HOME` that is not an absolute path is ignored, as if the
/// variable were not set. A hook runs in whatever directory its client works
/// in, so a relative value would name another file in every repository, and
/// one that the assistant can write.
///
/// The home directory is `USERPROFILE` on Windows, where `HOME` is not looked
/// at, and `HOME` everywhere else. Without it the result is an
/// [`crate::Error::Config`].
pub fn dirs(env: Env) -> Result<Dirs> {
    dirs_for(env, cfg!(windows))
}

/// The rule behind [`dirs`], with the platform passed in so that a test on any
/// system can check both rule sets.
fn dirs_for(env: Env, windows: bool) -> Result<Dirs> {
    let home = home_dir(env, windows)?;
    let config_file = absolute(env, "TOKENDEALER_CONFIG", windows).unwrap_or_else(|| {
        config_base(env, windows, &home)
            .join(APP)
            .join("config.toml")
    });
    let state_dir = absolute(env, "TOKENDEALER_STATE", windows)
        .unwrap_or_else(|| state_base(env, windows, &home).join(APP));
    Ok(Dirs {
        home,
        config_file,
        state_dir,
    })
}

/// The value of a variable for [`process_env`]: text that is not empty. Kept
/// apart from the lookup so that a test can state the rule without changing
/// its own environment.
fn usable(value: Option<OsString>) -> Option<String> {
    value?.into_string().ok().filter(|text| !text.is_empty())
}

/// A variable that is set to something. An empty value counts as unset, as the
/// XDG specification asks, also when the lookup is not [`process_env`].
fn set(env: Env, name: &str) -> Option<String> {
    env(name).filter(|value| !value.is_empty())
}

/// The user's home directory: `USERPROFILE` on Windows and `HOME` everywhere
/// else. On Windows `HOME` is not asked at all, not even when `USERPROFILE` is
/// missing: the clients keep their files below `USERPROFILE`, and a `HOME`
/// that a Unix shell set there may point somewhere else, so standing in for
/// it would quietly look for every account in the wrong place.
fn home_dir(env: Env, windows: bool) -> Result<PathBuf> {
    let name = if windows { "USERPROFILE" } else { "HOME" };
    set(env, name)
        .map(PathBuf::from)
        .ok_or_else(|| Error::Config(format!("no home directory: {name} is not set")))
}

/// The directory that holds the configuration directories of all programs.
fn config_base(env: Env, windows: bool, home: &Path) -> PathBuf {
    if windows {
        // Where Windows puts %APPDATA% unless it was moved.
        set(env, "APPDATA").map_or_else(|| home.join("AppData").join("Roaming"), PathBuf::from)
    } else {
        absolute(env, "XDG_CONFIG_HOME", windows).unwrap_or_else(|| home.join(".config"))
    }
}

/// The directory that holds the state directories of all programs.
fn state_base(env: Env, windows: bool, home: &Path) -> PathBuf {
    if windows {
        // Where Windows puts %LOCALAPPDATA% unless it was moved.
        set(env, "LOCALAPPDATA").map_or_else(|| home.join("AppData").join("Local"), PathBuf::from)
    } else {
        absolute(env, "XDG_STATE_HOME", windows)
            .unwrap_or_else(|| home.join(".local").join("state"))
    }
}

/// A variable that names a file or a directory, taken only when its value is
/// an absolute path. A relative value is ignored: the XDG specification asks
/// for that, and for our own two variables the reason is the same one, a
/// relative path means another place in every working directory.
fn absolute(env: Env, name: &str, windows: bool) -> Option<PathBuf> {
    set(env, name)
        .filter(|value| is_absolute(value, windows))
        .map(PathBuf::from)
}

/// Whether `text` is an absolute path by the rules of the platform. It is
/// judged on the text and not through [`Path::is_absolute`], which only knows
/// the rules of the system it runs on.
///
/// Off Windows a path is absolute when it starts with a slash. On Windows it
/// needs a drive and a root (`C:\work` or `C:/work`) or two leading
/// separators (`\\server\share`). `C:work` is relative to the drive's
/// current directory and `\work` to the current drive, so neither counts.
///
/// This is the one statement of the rule: the search on `PATH` in
/// [`crate::process`] and the reading of `when_env` in [`crate::dealer`] ask
/// here as well.
pub(crate) fn is_absolute(text: &str, windows: bool) -> bool {
    if !windows {
        return text.starts_with('/');
    }
    let mut chars = text.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(drive), Some(':'), Some(root)) => drive.is_ascii_alphabetic() && is_separator(root),
        (Some(first), Some(second), _) => is_separator(first) && is_separator(second),
        _ => false,
    }
}

/// Whether Windows reads `c` as the separator between two path components.
fn is_separator(c: char) -> bool {
    matches!(c, '\\' | '/')
}

/// Replace a leading `~` or `~/`, on Windows also `~\\`, with `home`. Any
/// other text is returned as a path unchanged; `~user` is not expanded. Off
/// Windows a backslash is part of a name, so `~\\work` is a directory of
/// that name and not `work` below the home directory.
pub fn expand_tilde(text: &str, home: &Path) -> PathBuf {
    expand_tilde_on(text, home, cfg!(windows))
}

/// The rule behind [`expand_tilde`], with the platform passed in so that a
/// test on any system can check both.
pub(crate) fn expand_tilde_on(text: &str, home: &Path, windows: bool) -> PathBuf {
    if text == "~" {
        return home.to_path_buf();
    }
    let separators: &[char] = if windows { &['/', '\\'] } else { &['/'] };
    let rest = text
        .strip_prefix('~')
        .filter(|rest| rest.starts_with(separators));
    match rest {
        // Joining a path that starts with a separator would replace `home`
        // instead of extending it, so `~//etc` must not keep its second slash.
        Some(rest) => join_on(home, rest.trim_start_matches(separators), windows),
        None => PathBuf::from(text),
    }
}

/// `rest` below `dir`, joined with the separator of the platform `windows`
/// names and not with that of the system this runs on: a path of the other
/// platform comes out as that platform writes it, `/home/example-user/work`
/// on a Windows machine as well. One separator stands between the two, and
/// none is added to a `dir` that already ends in one, or to an empty `dir`
/// or `rest`; this is what [`Path::join`] does on its own platform for a
/// `rest` that is relative.
fn join_on(dir: &Path, rest: &str, windows: bool) -> PathBuf {
    if rest.is_empty() {
        return dir.to_path_buf();
    }
    let text = dir.as_os_str();
    if text.is_empty() {
        return PathBuf::from(rest);
    }
    let closed = text
        .to_string_lossy()
        .ends_with(|c| c == '/' || (windows && c == '\\'));
    let mut joined = text.to_os_string();
    if !closed {
        joined.push(if windows { "\\" } else { "/" });
    }
    joined.push(rest);
    PathBuf::from(joined)
}

/// `text` with a leading `~` or `~/`, on Windows also `~\\`, replaced by
/// `home`, as text; any other text as it is. This is how a value of the
/// configuration that may name a place below the home directory is read: an
/// argument, a variable. Off Windows a backslash is part of a name, and an
/// argument such as `~\\n` is left alone.
pub fn home_text(text: &str, home: &Path) -> String {
    home_text_on(text, home, cfg!(windows))
}

/// The rule behind [`home_text`], with the platform passed in so that a test
/// on any system can check both.
fn home_text_on(text: &str, home: &Path, windows: bool) -> String {
    let below_home = text.starts_with("~/") || (windows && text.starts_with("~\\"));
    if text == "~" || below_home {
        expand_tilde_on(text, home, windows)
            .to_string_lossy()
            .into_owned()
    } else {
        text.to_string()
    }
}

/// Whether two [`normalize`]d directories are the same one. Windows names
/// one directory in more than one spelling, `c:/Users` and `C:/users`, so
/// case is ignored when `windows` is set. This is the one statement of the
/// rule for pins, rules and `when_env`.
pub fn same_dir(left: &str, right: &str, windows: bool) -> bool {
    if windows {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

/// The directory that `dir` names when it is typed in `base`, in the one
/// spelling everything else compares.
///
/// A relative `dir` is joined onto `base`. When the result exists, it is
/// replaced by what [`std::fs::canonicalize`] says: symbolic links followed,
/// `.` and `..` resolved, and on Windows without the `\\?\` prefix and with
/// the drive letter in upper case. When it does not exist, or cannot be
/// looked at, as much of it as is there is replaced in the same way, and
/// what is left stands behind that with `.` and `..` folded on the text
/// alone. A session keeps firing hooks from a directory that was removed
/// under it, and it has to arrive in the spelling a rule is matched in. It
/// never fails.
///
/// Pins and path rules compare directories as text, and the same directory
/// has more than one text: a pin on `.` must mean the directory it was typed
/// in, `~/work/../src` must not match a rule for `~/work/*`, and macOS
/// reports one directory as `/tmp` and as `/private/tmp`.
pub fn resolve_dir(dir: &Path, base: &Path) -> PathBuf {
    let joined = base.join(dir);
    match std::fs::canonicalize(&joined) {
        Ok(real) => plain(real, cfg!(windows)),
        // A path that is still relative has no base to stand on. It stays
        // relative and is folded as text, so that it matches no rule and no
        // pin, whatever the directory this process happens to stand in holds.
        Err(_) if !joined.is_absolute() => fold(&joined),
        Err(_) => {
            // The first pass resolves what stands before the first name
            // that is not there. Folding then takes away the `..` behind
            // such a name, and what follows may be there after all, so it
            // is looked at once more. That is as far as it goes: a link
            // that only shows after the second folding, behind a missing
            // name and in front of more `..`, is folded as the text it is.
            let once = fold(&as_far_as_it_is_there(&joined));
            fold(&as_far_as_it_is_there(&once))
        }
    }
}

/// `path` with the longest part of it that can be resolved in the spelling
/// [`std::fs::canonicalize`] gives, and the rest behind it as written. A
/// path of which nothing can be resolved stays as it is.
///
/// A session keeps firing hooks from a directory that was removed under it,
/// a deleted git worktree for one. A rule is matched as the directory its
/// literal part resolves to, so such a session has to arrive in the same
/// spelling. Left as typed, `~/work/gone` would stop matching `~/work/*`
/// wherever `~/work`, or the home directory, is reached through a link, and
/// the session would fall through to a pin or to the default profile.
///
/// The part is found by halving. Whether a part of a path can be resolved
/// changes once on the way up and never back: a part that can be, can be
/// with everything above it. Asking every part in turn is a walk that grows
/// with the square of the depth on top of what each lookup costs, and a
/// hook has a second and a half.
fn as_far_as_it_is_there(path: &Path) -> PathBuf {
    let real = |part: &Path| std::fs::canonicalize(part).ok();
    // The whole path first, its root last.
    let parts: Vec<&Path> = path.ancestors().collect();
    let nearest = parts.partition_point(|part| real(part).is_none());
    let resolved = parts.get(nearest).and_then(|part| {
        let rest = path.strip_prefix(part).ok()?;
        Some(plain(real(part)?, cfg!(windows)).join(rest))
    });
    resolved.unwrap_or_else(|| path.to_path_buf())
}

/// Whether the file system ignores letter case at the directory `dir`: the
/// path written all in upper case and the path written all in lower case
/// both lead somewhere, and to the same place. `dir` is a directory as
/// [`resolve_dir`] spells it. Only ASCII letters are changed, which is also
/// all that a rule folds when it ignores case.
///
/// The answer is `false` whenever that cannot be told, and a path rule is
/// then compared with regard to case, as it is written:
///
/// - `dir` is not there. A rule whose own directory is gone is compared with
///   regard to case; only a session in a directory that was removed under it
///   still asks such a rule.
/// - Its path holds no letter to write in another case.
/// - The system does not report a path in the spelling the disk has. Linux
///   gives a path back as it was asked for, so a directory there that folds
///   case is not recognised.
///
/// The question is put to the directories the path leads through. Where
/// `dir` itself is the mount point of a volume that treats case otherwise
/// than the volume it is mounted on, the answer is that of the outer one.
pub fn ignores_case(dir: &Path) -> bool {
    let text = dir.to_string_lossy();
    let (upper, lower) = (text.to_ascii_uppercase(), text.to_ascii_lowercase());
    if upper == lower {
        return false;
    }
    let real = |spelling: &str| std::fs::canonicalize(spelling).ok();
    real(&upper)
        .zip(real(&lower))
        .is_some_and(|(one, other)| one == other)
}

/// A canonical path the way people write it. Only Windows has two ways:
/// there [`std::fs::canonicalize`] answers in the `\\?\` form, which no pin
/// and no rule is ever written in. A path that is not Unicode is left as it
/// is. The platform is passed in so that a test on any system can check it.
fn plain(path: PathBuf, windows: bool) -> PathBuf {
    if !windows {
        return path;
    }
    match path.to_str().map(plain_windows) {
        Some(text) => PathBuf::from(text),
        None => path,
    }
}

/// What Windows puts in front of a path that is to be taken literally.
const VERBATIM: &str = "\\\\?\\";

/// The everyday spelling of a Windows path: `\\?\C:\work` becomes `C:\work`,
/// `\\?\UNC\server\share` becomes `\\server\share`, and a drive letter is
/// written in upper case. Any other `\\?\` path, such as a volume named by
/// its id, has no everyday spelling and stays as it is.
fn plain_windows(text: &str) -> String {
    let rest = text.strip_prefix(VERBATIM);
    if let Some(share) = rest.and_then(|rest| rest.strip_prefix("UNC\\")) {
        return format!("\\\\{share}");
    }
    upper_drive(rest.unwrap_or(text)).unwrap_or_else(|| text.to_string())
}

/// `text` with its drive letter in upper case, or `None` when it does not
/// start with a drive. Windows does not tell `c:` from `C:`, but a comparison
/// of two texts does.
fn upper_drive(text: &str) -> Option<String> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(drive), Some(':')) if drive.is_ascii_alphabetic() => {
            let rest = chars.as_str();
            Some(format!("{}:{rest}", drive.to_ascii_uppercase()))
        }
        _ => None,
    }
}

/// `path` without its `.` and `..` components, worked out on the text alone
/// for a path that is not there to be asked.
fn fold(path: &Path) -> PathBuf {
    let mut folded = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => step_up(&mut folded),
            other => folded.push(other),
        }
    }
    folded
}

/// Apply one `..` to a path that [`fold`] is building.
fn step_up(path: &mut PathBuf) {
    match path.components().next_back() {
        Some(Component::Normal(_)) => {
            path.pop();
        }
        // Above the root there is only the root again.
        Some(Component::RootDir | Component::Prefix(_)) => {}
        // A relative path with nothing left to step out of keeps its `..`.
        _ => path.push(Component::ParentDir),
    }
}

/// A path as text for comparing and matching: forward slashes only, no
/// trailing slash (the root stays `/`), and no `.` components. The path is
/// not resolved against the file system, so a missing path normalizes too;
/// `..` and symbolic links are the business of [`resolve_dir`].
///
/// A backslash becomes a slash on Windows only, where it separates two
/// components. Elsewhere it is a character of a name like any other: the
/// directory `work\evil` is not `work/evil`.
pub fn normalize(path: &Path) -> String {
    normalize_on(path, cfg!(windows))
}

/// The rule behind [`normalize`], with the platform passed in so that a test
/// on any system can check both, and so that a caller that reads a path of
/// the platform it was given can say which one that is.
pub(crate) fn normalize_on(path: &Path, windows: bool) -> String {
    let text = path.to_string_lossy();
    let text = if windows {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    };
    let parts: Vec<&str> = text
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let joined = parts.join("/");
    if text.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    }
}

#[cfg(test)]
mod tests;

/// Whether two paths lead to the same file. A path that cannot be looked up
/// is the same as nothing, so it equals no other.
///
/// On Unix the files are the same when device and inode are, so two hard
/// links to one file are the same file. Elsewhere the canonical paths are
/// compared, once every symbolic link is followed.
pub(crate) fn same_file(one: &Path, other: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let identity = |path: &Path| {
            std::fs::metadata(path)
                .ok()
                .map(|meta| (meta.dev(), meta.ino()))
        };
        identity(one)
            .zip(identity(other))
            .is_some_and(|(a, b)| a == b)
    }
    #[cfg(not(unix))]
    {
        let real = |path: &Path| std::fs::canonicalize(path).ok();
        real(one).zip(real(other)).is_some_and(|(a, b)| a == b)
    }
}
