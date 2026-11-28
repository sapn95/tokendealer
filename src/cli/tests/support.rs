//! Shared fixtures: an invented machine and the texts the tests run on.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;
use tempfile::TempDir;

use crate::cli::NAME;
use crate::cli::scene::{Caller, Program, Scene};
use crate::clients;
use crate::config::Config;
use crate::dealer::World;
use crate::paths::Dirs;
use crate::quota::{Reading, Window};
use crate::time::Unix;

/// The instant the tests call "now"; any value far from zero will do.
pub(super) const NOW: Unix = 1_800_000_000;

/// The path the program has on the invented machine.
pub(super) const EXE: &str = "/opt/example/bin/tokendealer";

/// A configuration as a user would write it: two profiles, a Kiro pot
/// for work and a Claude Code pot for private.
pub(super) const CONFIG: &str = r#"
version = 1

[[profile]]
name = "work"
paths = ["~/work/*"]

[[profile]]
name = "private"
paths = ["~/src/*"]

[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
"#;

/// An invented machine: a home directory, a state directory and a
/// configuration file in a tempdir, and an environment of its own.
pub(super) struct Rig {
    /// Keeps the tempdir until the test is over.
    pub(super) dir: TempDir,
    /// The variables a command sees.
    pub(super) env: BTreeMap<String, String>,
}

impl Rig {
    /// A machine with this text as its configuration file, or without
    /// one.
    pub(super) fn new(config: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("home")).unwrap();
        if let Some(text) = config {
            fs::write(dir.path().join("config.toml"), text).unwrap();
        }
        Self {
            dir,
            env: BTreeMap::new(),
        }
    }

    /// A machine with the [`CONFIG`].
    pub(super) fn configured() -> Self {
        Self::new(Some(CONFIG))
    }

    /// A directory below the home directory, created if need be.
    pub(super) fn dir(&self, below_home: &str) -> PathBuf {
        let dir = self.dir.path().join("home").join(below_home);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Run `act` as a command started in `cwd` would run.
    pub(super) fn scene<R>(&self, cwd: &Path, act: impl FnOnce(&Scene) -> R) -> R {
        let env = |name: &str| self.env.get(name).cloned();
        let scene = Scene {
            env: &env,
            dirs: Dirs {
                home: self.dir.path().join("home"),
                config_file: self.dir.path().join("config.toml"),
                state_dir: self.dir.path().join("state"),
            },
            cwd: cwd.to_path_buf(),
            program: Program {
                path: PathBuf::from(EXE),
                word: NAME.to_string(),
            },
            clients: clients::client,
            now: NOW,
        };
        act(&scene)
    }

    /// Run `act` in the world a command of the user gets in `cwd`.
    pub(super) fn world<R>(&self, cwd: &Path, act: impl FnOnce(&World) -> R) -> R {
        self.scene(cwd, |scene| {
            let config = Config::load(&scene.dirs.config_file).unwrap();
            scene
                .with_world(&config, None, Caller::Person, |world| Ok(act(world)))
                .unwrap()
        })
    }
}

/// Put a client named `name` into `dir` that the search on `PATH` finds
/// on this system.
pub(super) fn installed(dir: &Path, name: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = dir.join(name);
        fs::write(&file, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    fs::write(dir.join(format!("{name}.cmd")), "@exit /b 0\r\n").unwrap();
}

/// A command line as the operating system hands it over.
pub(super) fn args(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// The JSON of a Claude Code hook for `event` in `cwd`.
pub(super) fn claude_payload(event: &str, cwd: &Path) -> String {
    json!({
        "session_id": "example-session-1",
        "hook_event_name": event,
        "cwd": cwd.to_string_lossy(),
    })
    .to_string()
}

/// A reading of `pot` with one window that has used `used`.
pub(super) fn reading(pot: &str, used: f64) -> Reading {
    Reading {
        pot: pot.to_string(),
        observed_at: NOW,
        source: "example-logs".to_string(),
        estimate: false,
        windows: vec![Window {
            name: "month".to_string(),
            used,
            resets_at: Some(NOW + 86_400),
            length_secs: Some(30 * 86_400),
            detail: None,
        }],
        note: None,
    }
}
