//! What a command knows of the machine it runs on: where things are, which
//! program this is, and whether the configuration can be read.

use std::path::{Path, PathBuf};

use super::NAME;
use super::output::Output;
use crate::clients;
use crate::config::Config;
use crate::dealer::{ClientLookup, World};
use crate::error::Result;
use crate::install;
use crate::paths::{self, Dirs, Env};
use crate::process;
use crate::store::Store;
use crate::time::{self, Unix};

/// This program as it is written into hook files and named in commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Program {
    /// The path `install` writes into hook files: the entry on `PATH` when
    /// that is this very file, not resolved through symbolic links, so that
    /// an update which moves the link's target leaves the hooks working; else
    /// the path this process was started from.
    pub(crate) path: PathBuf,
    /// How a command shown to the assistant or the user names the program:
    /// the bare word `tokendealer` when `PATH` leads to this file, else its
    /// path as [`install::shown_word`] writes it for the shell of the
    /// platform.
    pub(crate) word: String,
}

/// This program on this machine; see [`Program`].
pub(crate) fn this_program(env: Env) -> Program {
    let exe = std::env::current_exe().ok();
    let on_path = process::find_program(NAME, env);
    program_from(exe, on_path, &same_file, cfg!(windows))
}

/// The rule behind [`this_program`], with the look at the file system handed
/// in. `exe` is where this process was started from, `on_path` what `PATH`
/// finds under our name, and `same` says whether two paths are one file.
/// `windows` says for which platform's shell the path is written as a word.
pub(super) fn program_from(
    exe: Option<PathBuf>,
    on_path: Option<PathBuf>,
    same: &dyn Fn(&Path, &Path) -> bool,
    windows: bool,
) -> Program {
    match (on_path, exe) {
        (Some(found), Some(exe)) if same(&found, &exe) => Program {
            path: found,
            word: NAME.to_string(),
        },
        // Another file of our name on `PATH` is another build; a command
        // that named it would not reach this one.
        (_, Some(exe)) => Program {
            word: install::shown_word(&exe.to_string_lossy(), windows),
            path: exe,
        },
        // A process that cannot tell where it was started from can only go
        // by its name.
        (found, None) => Program {
            path: found.unwrap_or_else(|| PathBuf::from(NAME)),
            word: NAME.to_string(),
        },
    }
}

/// Whether two paths lead to the same file once every symbolic link is
/// followed. A path that cannot be followed is the same as nothing.
pub(super) fn same_file(one: &Path, other: &Path) -> bool {
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    real(one).zip(real(other)).is_some_and(|(a, b)| a == b)
}

/// What a command knows of this machine before it reads the configuration.
/// A [`World`] is made of this, a configuration and the store; a test builds
/// one from a tempdir and a map of variables.
pub(super) struct Scene<'a> {
    /// The environment of this process.
    pub(super) env: Env<'a>,
    /// Where things are.
    pub(super) dirs: Dirs,
    /// The directory this process was started in; empty when it has none,
    /// which matches no rule and no pin.
    pub(super) cwd: PathBuf,
    /// This program.
    pub(super) program: Program,
    /// The adapters.
    pub(super) clients: ClientLookup,
    /// The current time.
    pub(super) now: Unix,
}

impl Scene<'static> {
    /// The machine this process runs on.
    pub(super) fn here() -> Result<Self> {
        let env: Env<'static> = &paths::process_env;
        Ok(Self {
            env,
            dirs: paths::dirs(env)?,
            cwd: std::env::current_dir().unwrap_or_default(),
            program: this_program(env),
            clients: clients::client,
            now: time::now(),
        })
    }
}

impl Scene<'_> {
    /// Run `act` in the world of this scene and `config`. The state
    /// directory is opened here, once per command. Usage is read up to
    /// `max_bytes`, and the lock of the store is waited for as long as
    /// `caller` can wait.
    pub(super) fn with_world<R>(
        &self,
        config: &Config,
        max_bytes: Option<u64>,
        caller: Caller,
        act: impl FnOnce(&World) -> Result<R>,
    ) -> Result<R> {
        let store = Store::open(&self.dirs.state_dir)?;
        let store = match caller {
            Caller::Client => store,
            Caller::Person => store.patient(),
        };
        let world = World {
            config,
            store: &store,
            dirs: &self.dirs,
            env: self.env,
            clients: self.clients,
            program: &self.program.word,
            max_bytes,
            now: self.now,
        };
        act(&world)
    }

    /// Run `act` in the world a command of the user gets: the configuration
    /// must be there and readable, usage is read without a byte limit, and
    /// an update waits seconds for the lock of the store, not 250 ms.
    pub(super) fn in_world(&self, act: impl FnOnce(&World) -> Result<Output>) -> Result<Output> {
        let config = Config::load(&self.dirs.config_file)?;
        self.with_world(&config, None, Caller::Person, act)
    }
}

/// Run `act` on this machine, in the world a command of the user gets; see
/// [`Scene::in_world`]. The scene is handed in as well, for what a world
/// does not hold: where the command was started and where this program is.
pub(super) fn in_world(act: impl FnOnce(&Scene, &World) -> Result<Output>) -> Result<Output> {
    let scene = Scene::here()?;
    scene.in_world(|world| act(&scene, world))
}

/// Who started a command, which decides how long it may wait for the lock
/// of the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Caller {
    /// A client, for a hook or its status line: 250 ms.
    Client,
    /// A person, for every other command: [`crate::store::PATIENT_LOCK_WAIT`].
    Person,
}

/// What a hook finds where the configuration file should be.
pub(super) enum Configuration {
    /// A configuration that can be used.
    Loaded(Box<Config>),
    /// No file: tokendealer is installed and not set up, which is nobody's
    /// mistake and nothing to talk about.
    Missing,
    /// A file that cannot be read or does not hold a valid configuration.
    Broken,
}

/// Look for the configuration the way a hook does, which has to tell a file
/// that is not there from one that is there and wrong. What is wrong with it
/// is not kept: the parser's message can quote the file, and nothing of the
/// file may reach a hook's output.
pub(super) fn configuration(file: &Path) -> Configuration {
    match Config::load(file) {
        Ok(config) => Configuration::Loaded(Box::new(config)),
        Err(_) if matches!(file.try_exists(), Ok(false)) => Configuration::Missing,
        Err(_) => Configuration::Broken,
    }
}
