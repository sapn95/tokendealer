use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::clients::{
    Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput, RunMode,
    SourceCtx,
};
use crate::config::{Config, Pot, Settings, VERSION};
use crate::dealer::World;
use crate::error::{Error, Result};
use crate::paths::{Dirs, Env};
use crate::quota::Reading;
use crate::store::Store;
use crate::time::Unix;

use super::apply::{MAX_BACKUPS_PER_SECOND, Mode, replace, write_new};
use super::diff::{MAX_DIFF_CELLS, Mark};
use super::files::{MAX_TEXT_BYTES, create_filled};
use super::mask::masked;
use super::plan::command_file;
use super::preview::{HIDDEN_LINE, shown_edits};
use super::shell::{PLACEHOLDER, quote_arg};

/// A time `apply` can be told it is.
const NOW: Unix = 1_800_000_000;

/// Every shell a command line can be written for.
const SHELLS: [Shell; 3] = [Shell::Posix, Shell::Cmd, Shell::PowerShell];

/// A plan to turn `before` into `content` at `path`, for a file that is
/// shared with others and so gets a backup.
fn plan(path: &Path, before: Option<&str>, content: &str) -> FilePlan {
    FilePlan {
        path: path.to_path_buf(),
        content: content.to_string(),
        what: "hooks for Example".to_string(),
        before: before.map(str::to_string),
        backup: true,
    }
}

/// A plan to delete the file at `path`, which is ours alone and held
/// `before` when the plan was made.
fn removal(path: &Path, before: Option<&str>) -> FilePlan {
    FilePlan {
        backup: false,
        ..plan(path, before, "")
    }
}

/// A plan to replace `old` with `new` in a file that is ours alone, so
/// that no backup is asked for.
fn own_file(path: &Path, old: &str, new: &str) -> FilePlan {
    FilePlan {
        backup: false,
        ..plan(path, Some(old), new)
    }
}

/// The names of the entries of a directory, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// `count` numbered lines, each with a line ending.
fn numbered(count: usize) -> Vec<String> {
    (1..=count).map(|n| format!("line {n}\n")).collect()
}

/// Lines as a diff shows them when all carry the same mark.
fn marked(prefix: &str, lines: &[String]) -> String {
    lines.iter().map(|line| format!("{prefix}{line}")).collect()
}

/// Whether a result is the error a refused command line gets.
fn is_usage_error(result: &Result<String>) -> bool {
    matches!(result, Err(Error::Usage(_)))
}

/// Whether a result is an I/O error that names `path`.
fn is_io_error_at<T>(result: &Result<T>, path: &Path) -> bool {
    matches!(result, Err(Error::Io { path: named, .. }) if named == path)
}

/// ASCII text of exactly `len` bytes, different for every length.
fn text_of(len: usize) -> String {
    let text: String = (0..len)
        .map(|at| char::from(b'!' + ((at * 7 + len) % 94) as u8))
        .collect();
    assert_eq!(text.len(), len);
    text
}

/// An adapter that plans one file from exactly what it is handed, so that
/// a test can see what `plans` passed on. Everything else about it is as
/// plain as the trait allows.
struct Echo;

impl Client for Echo {
    fn client_dirs(&self, _config: &Config, _home: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    fn kind(&self) -> ClientKind {
        ClientKind::Kiro
    }

    fn program(&self) -> &'static str {
        "example-client"
    }

    fn shell_tools(&self) -> &'static [&'static str] {
        &[]
    }

    fn account_env(&self) -> &'static [&'static str] {
        &[]
    }

    fn session_env(&self) -> Option<&'static str> {
        None
    }

    fn owns_session(&self, _: &Pot, _: Env, _: &Path) -> bool {
        true
    }

    fn parse_event(&self, _: Option<&str>, _: &str) -> Result<Event> {
        Err(Error::Client("the example client has no events".into()))
    }

    fn can_block(&self, _: EventKind) -> bool {
        false
    }

    fn render(&self, _: &Event, _: &Decision) -> HookOutput {
        HookOutput::default()
    }

    fn read_usage(&self, _: &Pot, _: &SourceCtx) -> Result<Option<Reading>> {
        Ok(None)
    }

    fn usage_command(&self, _: &Pot, _: &Path) -> Option<ExecPlan> {
        None
    }

    fn absorb_usage(&self, _: &Pot, _: &str, _: &SourceCtx) -> Result<Option<Reading>> {
        Ok(None)
    }

    fn exec_plan(&self, _: &Pot, _: RunMode, _: &str, _: &Path) -> ExecPlan {
        ExecPlan::default()
    }

    fn install_plan(
        &self,
        config: &Config,
        exe: &Path,
        home: &Path,
        remove: bool,
    ) -> Result<Vec<FilePlan>> {
        Ok(vec![FilePlan {
            path: home.join("example-hooks.json"),
            content: format!("{}\n", exe.display()),
            what: format!("{} pots, remove {remove}", config.pots.len()),
            before: None,
            backup: false,
        }])
    }
}

/// The adapter of every client in the worlds of these tests.
fn echo(_: ClientKind) -> &'static dyn Client {
    &Echo
}

/// What `plans` returns in a world without pots whose home is `home` and
/// whose only adapter is [`Echo`].
fn echoed_plan(home: &Path, exe: &Path, remove: bool) -> FilePlan {
    let config = Config {
        version: VERSION,
        settings: Settings::default(),
        profiles: Vec::new(),
        pots: Vec::new(),
        offload: None,
        project: None,
    };
    let dirs = Dirs {
        home: home.to_path_buf(),
        config_file: home.join("config.toml"),
        state_dir: home.join("state"),
    };
    let store = Store::open(&dirs.state_dir).unwrap();
    let world = World {
        config: &config,
        store: &store,
        dirs: &dirs,
        env: &|_| None,
        clients: echo,
        program: "tokendealer",
        max_bytes: None,
        now: NOW,
    };
    let mut planned = plans(&world, ClientKind::Kiro, exe, remove).unwrap();
    assert_eq!(planned.len(), 1);
    planned.remove(0)
}

// plans

/// A settings file as a client keeps it: a variable with its value at
/// its head, another value at its tail, and `filler` lines of other
/// settings between each of them and the one line a plan changes.
fn settings_with_values(filler: usize, changed: &str) -> String {
    let other: String = (1..=filler)
        .map(|n| format!("  \"example{n}\": {n},\n"))
        .collect();
    let head = "{\n  \"env\": {\n    \"EXAMPLE_TOKEN\": \"Zebrafinch-head\"\n  },\n";
    let tail = "  \"helper\": \"Zebrafinch-tail\"\n}\n";
    format!("{head}{other}  \"statusLine\": \"{changed}\",\n{other}{tail}")
}

/// A settings file whose last member is an `env` object, right behind
/// the one line a plan changes, so that its values are context of the
/// change.
fn settings_ending_in_env(changed: &str) -> String {
    [
        "{\n",
        &format!("  \"statusLine\": \"{changed}\",\n"),
        "  \"env\": {\n",
        "    \"EXAMPLE_TOKEN\": \"Zebrafinch-env\"\n",
        "  }\n",
        "}\n",
    ]
    .concat()
}

mod apply;
mod b64;
mod diff;
mod files;
mod hook;
mod links;
mod mask;
mod plan;
mod preview;
mod shell;
