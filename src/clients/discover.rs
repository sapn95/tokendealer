//! What `setup` asks of an adapter to find a client on this machine: the
//! defaults behind [`Client::program_names`], [`Client::discover_homes`],
//! [`Client::hook_files`] and the helpers an adapter calls to say more.
//!
//! Everything here only looks. It reads the names of directories and a few
//! small files, and it never starts a program.

use std::fs;
use std::path::{Path, PathBuf};

use super::Client;
use crate::config::{Config, Settings, VERSION};
use crate::install;
use crate::paths::Env;

/// The most directories of one client that discovery reports. A home
/// directory with more than this many `.claude-*` entries is not one a person
/// set up by hand.
const MAX_HOMES: usize = 16;

/// How a client names other directories of its own next to the default one,
/// and which file inside such a directory shows that the client really keeps
/// its files there. A directory that holds none of the files is somebody
/// else's directory with a similar name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Siblings {
    /// What the name of the directory starts with, such as `.copilot-`.
    pub prefix: &'static str,
    /// Files or directories of which at least one has to be inside.
    pub markers: &'static [&'static str],
}

/// A configuration with nothing in it, to ask an adapter where its default
/// directory is: with no pot, `client_dirs` answers with that directory alone.
fn bare_config() -> Config {
    Config {
        version: VERSION,
        settings: Settings::default(),
        profiles: Vec::new(),
        pots: Vec::new(),
        offload: None,
        project: None,
    }
}

/// The directory `adapter` uses when nothing names another one, below `home`.
pub(super) fn default_home(adapter: &(impl Client + ?Sized), home: &Path) -> PathBuf {
    let dirs = adapter.client_dirs(&bare_config(), home);
    dirs.into_iter()
        .next()
        .unwrap_or_else(|| home.to_path_buf())
}

/// Every directory of `adapter` that exists: the default one, the one its
/// directory variable names in `env`, and the siblings the adapter says it
/// can recognise, in that order and each once.
pub(super) fn homes(adapter: &(impl Client + ?Sized), home: &Path, env: Env) -> Vec<PathBuf> {
    let mut found = vec![adapter.default_home(home)];
    let named = adapter
        .dir_env()
        .and_then(env)
        .filter(|dir| !dir.is_empty());
    found.extend(named.map(PathBuf::from).filter(|dir| dir.is_absolute()));
    if let Some(siblings) = adapter.home_siblings() {
        found.extend(sibling_dirs(home, &siblings));
    }
    let mut kept: Vec<PathBuf> = Vec::new();
    for dir in found.into_iter().filter(|dir| dir.is_dir()) {
        if !kept.contains(&dir) {
            kept.push(dir);
        }
    }
    kept.truncate(MAX_HOMES);
    kept
}

/// The directories directly below `home` whose name starts with the prefix
/// and that hold one of the markers, sorted by name. Links are not followed.
fn sibling_dirs(home: &Path, siblings: &Siblings) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(home) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(siblings.prefix) && name.len() > siblings.prefix.len()
        })
        .map(|entry| entry.path())
        .filter(|dir| {
            siblings
                .markers
                .iter()
                .any(|marker| fs::symlink_metadata(dir.join(marker)).is_ok())
        })
        .collect();
    dirs.sort();
    dirs
}

/// Whether one of the hook files of `adapter` in `dir` holds a hook command
/// of ours; a status line of ours does not count. A file that cannot be read,
/// is not JSON or is not a regular file holds none. The type is checked
/// before the file is opened, because opening a pipe waits for a writer and
/// discovery would never end.
pub(super) fn hooks_installed(adapter: &(impl Client + ?Sized), dir: &Path) -> bool {
    adapter.hook_files(dir).iter().any(|file| {
        if !fs::metadata(file).is_ok_and(|meta| meta.is_file()) {
            return false;
        }
        let text = install::read_text(file).ok().flatten();
        let json = text.and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        json.is_some_and(|value| has_our_command(&value))
    })
}

/// Whether a JSON value holds, at any depth, a text that is a hook command of
/// ours.
fn has_our_command(value: &serde_json::Value) -> bool {
    use serde_json::Value;
    match value {
        Value::String(text) => install::is_hook(text),
        Value::Array(items) => items.iter().any(has_our_command),
        Value::Object(members) => members.values().any(has_our_command),
        _ => false,
    }
}
