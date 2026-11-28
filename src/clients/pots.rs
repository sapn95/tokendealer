//! What every adapter derives from a pot: its directory, its arguments and its
//! variables, and which directories a client's hook files go into.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::clients::ClientKind;
use crate::config::{Config, Pot};
use crate::paths::Env;

/// A pot's extra arguments with a leading `~/`, on Windows also `~\\`,
/// replaced by the home directory.
pub fn pot_args(pot: &Pot, home: &Path) -> Vec<String> {
    pot.args
        .iter()
        .map(|arg| crate::paths::home_text(arg, home))
        .collect()
}

/// A pot's variables with a leading `~/` in each value, on Windows also
/// `~\\`, replaced by the home directory.
pub fn pot_env(pot: &Pot, home: &Path) -> BTreeMap<String, String> {
    pot.env
        .iter()
        .map(|(name, value)| (name.clone(), crate::paths::home_text(value, home)))
        .collect()
}

/// A pot's own data directory: its `home` with `~` expanded, or `default`
/// below the home directory.
pub fn pot_home(pot: &Pot, default: &str, home: &Path) -> PathBuf {
    match &pot.home {
        Some(dir) => crate::paths::expand_tilde(dir, home),
        None => home.join(default),
    }
}

/// Whether two directories are the same one, compared as
/// [`crate::paths::normalize`]d text for the platform `windows` names.
/// Windows does not tell upper case from lower case in a path, so the
/// comparison does not either there. The platform is passed in so that a
/// test on any system can check both rules.
pub(super) fn same_dir(one: &Path, other: &Path, windows: bool) -> bool {
    let normalized = |dir: &Path| crate::paths::normalize_on(dir, windows);
    crate::paths::same_dir(&normalized(one), &normalized(other), windows)
}

/// The distinct directories of the pots of `kind`, in the order of the
/// configuration, or `default` below the home directory when there is no such
/// pot. Two spellings of one directory, as [`same_dir`] sees them on the
/// platform `windows` names, are one.
pub(super) fn pot_dirs(
    config: &Config,
    kind: ClientKind,
    default: &str,
    home: &Path,
    windows: bool,
) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for pot in config.pots.iter().filter(|pot| pot.client == kind) {
        let dir = pot_home(pot, default, home);
        if !dirs.iter().any(|known| same_dir(known, &dir, windows)) {
            dirs.push(dir);
        }
    }
    if dirs.is_empty() {
        dirs.push(home.join(default));
    }
    dirs
}

/// Whether a session whose hooks see `env` works in the directory of `pot`.
///
/// The session's directory is what the variable `dir_env` says, or `default`
/// below the home directory when that is unset or empty.
pub(super) fn owns_session(
    pot: &Pot,
    dir_env: Option<&str>,
    default: &str,
    env: Env,
    home: &Path,
    windows: bool,
) -> bool {
    let from_env = dir_env.and_then(env).filter(|dir| !dir.is_empty());
    let session_dir = match from_env {
        Some(dir) => PathBuf::from(dir),
        None => home.join(default),
    };
    same_dir(&session_dir, &pot_home(pot, default, home), windows)
}
