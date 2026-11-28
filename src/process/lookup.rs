//! Finding a program on `PATH`.

use std::path::{Path, PathBuf};

use crate::paths::{Env, is_absolute};

/// The extensions of files Windows can create a process from, in lower case.
const RUNNABLE_EXTENSIONS: [&str; 4] = [".com", ".exe", ".bat", ".cmd"];

/// What Windows takes `PATHEXT` to be while the variable is not set.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// The absolute path of a program on `PATH`.
///
/// Only absolute entries of `PATH` are searched, in order; empty and relative
/// entries are skipped, and the current directory is never searched. On Unix
/// a match is a regular file with an execute bit. On Windows a name without
/// an extension is tried with those extensions of `PATHEXT` a process can be
/// created from (`.com`, `.exe`, `.bat`, `.cmd`), in `PATHEXT` order and
/// spelled in lower case, and never without one; a name that already ends in
/// one of the four is tried as it is, and a `PATHEXT` that is not set counts
/// as those four. A `name` with a path separator must be absolute and is only
/// checked the same way.
pub fn find_program(name: &str, env: Env) -> Option<PathBuf> {
    let path = env("PATH").unwrap_or_default();
    let pathext = env("PATHEXT").unwrap_or_default();
    locate(name, &path, &pathext, cfg!(windows), &is_runnable)
}

/// The rule behind [`find_program`]: the first candidate that `runnable`
/// accepts. The platform and the look at the file system are passed in so
/// that a test on any system can check both rule sets.
pub(super) fn locate(
    name: &str,
    path: &str,
    pathext: &str,
    windows: bool,
    runnable: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    candidates(name, path, pathext, windows)
        .into_iter()
        .map(PathBuf::from)
        .find(|candidate| runnable(candidate))
}

/// Every file that may be the program `name`, in the order in which it is
/// tried. Built as text with the separator of the platform asked about, not
/// of the one this runs on.
pub(super) fn candidates(name: &str, path: &str, pathext: &str, windows: bool) -> Vec<String> {
    if name.is_empty() {
        return Vec::new();
    }
    let names = spellings(name, pathext, windows);
    if has_separator(name, windows) {
        // A path is taken as it stands or not at all. Searching for it below
        // each entry, or reading it against the current directory, would run
        // whatever a repository happens to hold.
        return if is_absolute(name, windows) {
            names
        } else {
            Vec::new()
        };
    }
    path_entries(path, windows)
        .iter()
        .filter(|dir| is_absolute(dir, windows))
        .flat_map(|dir| names.iter().map(move |name| join(dir, name, windows)))
        .collect()
}

/// The entries of a `PATH` value. Off Windows the colons split it. On Windows
/// the semicolons split it, except inside double quotes, and the quotes are
/// not part of an entry: `"C:\Program Files\Tools";C:\bin` is two entries,
/// the way [`std::env::split_paths`] reads it there.
fn path_entries(path: &str, windows: bool) -> Vec<String> {
    if !windows {
        return path.split(':').map(str::to_string).collect();
    }
    let mut entries = Vec::new();
    let mut entry = String::new();
    let mut quoted = false;
    for c in path.chars() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => entries.push(std::mem::take(&mut entry)),
            _ => entry.push(c),
        }
    }
    entries.push(entry);
    entries
}

/// The file names that `name` can stand for. Only Windows has more than one:
/// there a name without a runnable extension is spelled out with each one
/// `PATHEXT` allows, and is never tried bare, because Windows would not start
/// such a file either.
fn spellings(name: &str, pathext: &str, windows: bool) -> Vec<String> {
    if !windows || has_runnable_extension(name) {
        return vec![name.to_string()];
    }
    runnable_extensions(pathext)
        .map(|extension| format!("{name}{extension}"))
        .collect()
}

/// Whether `name` already ends in an extension a process can be created from.
fn has_runnable_extension(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    RUNNABLE_EXTENSIONS
        .iter()
        .any(|extension| name.ends_with(extension))
}

/// The entries of `PATHEXT` a process can be created from, in its order and
/// in lower case, so that the answer does not depend on how the variable
/// happens to spell them. `PATHEXT` also lists script types such as `.JS`
/// that only a shell knows how to open; nothing here goes through a shell.
fn runnable_extensions(pathext: &str) -> impl Iterator<Item = &'static str> {
    let listed = if pathext.is_empty() {
        DEFAULT_PATHEXT
    } else {
        pathext
    };
    listed.split(';').filter_map(|entry| {
        RUNNABLE_EXTENSIONS
            .into_iter()
            .find(|extension| entry.eq_ignore_ascii_case(extension))
    })
}

/// Whether `name` is a path rather than the name of a program. On Windows a
/// colon counts as well: `C:tool` is a path relative to a drive.
fn has_separator(name: &str, windows: bool) -> bool {
    name.contains('/') || (windows && name.contains(['\\', ':']))
}

/// `name` below `dir`, as text in the spelling of the platform. An entry of
/// `PATH` may or may not end in a separator; the result has exactly one.
pub(super) fn join(dir: &str, name: &str, windows: bool) -> String {
    let closed = dir.ends_with('/') || (windows && dir.ends_with('\\'));
    let separator = match (closed, windows) {
        (true, _) => "",
        (false, true) => "\\",
        (false, false) => "/",
    };
    format!("{dir}{separator}{name}")
}

/// Whether `path` is a file this user could start: a regular file, looked at
/// through symbolic links, with at least one execute bit. A directory has
/// execute bits too, which is why the kind is checked first.
#[cfg(unix)]
pub(super) fn is_runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

/// Whether `path` is a file this user could start. Without execute bits that
/// is any regular file; the extension has already been checked by the caller.
#[cfg(not(unix))]
pub(super) fn is_runnable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|file| file.is_file())
}
