//! An invented machine: a home directory and a `PATH` of stand-in clients.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use crate::clients;
use crate::setup::Machine;

/// A home directory and a directory of programs, in a tempdir.
pub(super) struct Fake {
    /// Keeps the tempdir until the test is over.
    pub(super) dir: TempDir,
    /// The variables a lookup sees.
    pub(super) env: BTreeMap<String, String>,
}

impl Fake {
    /// A machine with an empty home and an empty `bin` on its `PATH`.
    pub(super) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("home")).unwrap();
        fs::create_dir_all(dir.path().join("bin")).unwrap();
        let bin = dir.path().join("bin").to_string_lossy().into_owned();
        let env = BTreeMap::from([("PATH".to_string(), bin)]);
        Self { dir, env }
    }

    /// The home directory.
    pub(super) fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    /// A directory below the home directory, created.
    pub(super) fn make(&self, below_home: &str) -> PathBuf {
        let dir = self.home().join(below_home);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A file below the home directory, with its directories.
    pub(super) fn file(&self, below_home: &str, text: &str) -> PathBuf {
        let file = self.home().join(below_home);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        file
    }

    /// A program on `PATH` that prints `output` and ends with `code`.
    #[cfg(unix)]
    pub(super) fn program(&self, name: &str, output: &str, code: i32) {
        self.script(name, &format!("echo '{output}'\nexit {code}"));
    }

    /// A program on `PATH` that runs this shell script.
    #[cfg(unix)]
    pub(super) fn script(&self, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let text = self.dir.path().join(format!("{name}.txt"));
        let script = self.dir.path().join("bin").join(name);
        fs::write(&text, format!("#!/bin/sh\n{body}\n")).unwrap();
        // Put in place by another process, so that no thread of this test run
        // holds the file open while a child starts it.
        let copied = std::process::Command::new("/bin/cp")
            .arg(&text)
            .arg(&script)
            .status();
        assert!(copied.unwrap().success());
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A program on `PATH` that only exists.
    pub(super) fn installed(&self, name: &str) {
        #[cfg(unix)]
        self.program(name, "", 0);
        #[cfg(windows)]
        fs::write(
            self.dir.path().join("bin").join(format!("{name}.cmd")),
            "@exit /b 0\r\n",
        )
        .unwrap();
    }

    /// Run `act` with the machine as discovery sees it.
    pub(super) fn machine<R>(&self, act: impl FnOnce(&Machine) -> R) -> R {
        let env = |name: &str| self.env.get(name).cloned();
        let home = self.home();
        let machine = Machine {
            env: &env,
            home: &home,
            clients: clients::client,
        };
        act(&machine)
    }
}
