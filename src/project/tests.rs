//! The project file: where it is looked for, whom it is trusted from, what
//! it may say, and what it makes of the configuration.

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::*;
use crate::config::Config;
use crate::paths;

/// A configuration with the two profiles of the examples and these lines
/// under `[settings]`.
fn config_with(settings: &str) -> Config {
    let text = format!(
        "version = 1\n[settings]\n{settings}\n\
         [[profile]]\nname = \"work\"\npaths = [\"~/work/*\"]\n\
         [[profile]]\nname = \"private\"\n\
         [[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n"
    );
    Config::parse(&text).unwrap()
}

/// The default configuration of the examples.
fn config() -> Config {
    config_with("")
}

/// A home directory and a tree below it, in a tempdir.
struct Tree {
    /// The tempdir, which goes when the test is over.
    _tempdir: TempDir,
    /// The tempdir in the spelling the disk has for it.
    root: PathBuf,
}

impl Tree {
    /// An empty machine: a home directory and nothing else.
    fn new() -> Self {
        let tempdir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tempdir.path()).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        Self {
            _tempdir: tempdir,
            root,
        }
    }

    /// The home directory.
    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// A directory below the root, made if need be.
    fn dir(&self, below_root: &str) -> PathBuf {
        let dir = self.root.join(below_root);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A project file in `dir` with this text, readable and writable by its
    /// owner alone.
    fn project(&self, dir: &Path, text: &str) -> PathBuf {
        let file = dir.join(FILE_NAME);
        fs::write(&file, text).unwrap();
        mode(&file, 0o600);
        file
    }

    /// What [`effective`] finds for `dir` in `config`.
    fn found(&self, config: &Config, dir: &Path) -> Found {
        effective(config, dir, &self.home()).found
    }
}

/// Give `path` this mode.
#[cfg(unix)]
fn mode(path: &Path, bits: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

/// Off Unix a mode means nothing.
#[cfg(not(unix))]
fn mode(_path: &Path, _bits: u32) {}

mod apply;
mod find;
mod keys;
mod trust;
