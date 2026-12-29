use std::fs;
use std::path::{Path, PathBuf};

use super::choose::choose_with;
#[cfg(unix)]
use super::model::models_of;
use super::model::{ModelList, models_key};
use super::plan::{merge_env, passed, plan_with};
use super::require::{MAX_REQUIRE_BYTES, file_contains, require_fault};
use super::usage::usage_plan;
use super::*;
use crate::clients::{self, ClientKind, ExecPlan, Model};
use crate::config::{self, Require};
use crate::dealer::DEPTH_ENV;
use crate::dealer::fixtures::{
    ADAPTER_ENV, ADAPTER_REMOVES, CLAUDE_ACCOUNT_ENV, CLAUDE_DIR_ENV, CLAUDE_EXTRA_ENV,
    CLAUDE_SESSION_ENV, COPILOT_ACCOUNT_ENV, COPILOT_ALLOW_ENV, KIRO_ACCOUNT_ENV, KIRO_SESSION_ENV,
    Machine, reading, window,
};
use crate::paths;
use crate::store;
use crate::store::Session;

/// The pots of the invented user: a flat one and a metered one for work,
/// and one for private.
const POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]
reserve_percent = 10

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
cost = "metered"
when_env = { EXAMPLE_BACKEND = "1" }

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
when_env = { EXAMPLE_BACKEND = "" }
"#;

/// The id of the session a command is started from.
const SESSION: &str = "example-session-1";

/// The task that is handed over.
const TASK: &str = "Summarise the README.";

/// Three days and two hours in seconds, which reads `3d 2h`.
const IN_3D_2H: i64 = 3 * 86_400 + 2 * 3_600;

/// A lookup that finds every client installed.
fn all_installed(name: &str, _env: Env) -> Option<PathBuf> {
    Some(Path::new("/opt/example/bin").join(name))
}

/// A lookup on a machine where the Kiro stand-in is not installed.
fn kiro_missing(name: &str, env: Env) -> Option<PathBuf> {
    all_installed(name, env).filter(|_| name != "example-kiro")
}

/// The rule of [`crate::process::covers`], for the tests of the
/// environment: a name, or a prefix that ends in `*`.
fn covers(entry: &str, variable: &str) -> bool {
    match entry.strip_suffix('*') {
        Some(prefix) => variable.starts_with(prefix),
        None => entry == variable,
    }
}

/// A machine with the [`POTS`] and default settings.
fn machine() -> Machine {
    Machine::new("", POTS)
}

/// A request to hand [`TASK`] over from `cwd`, with nothing else asked.
fn request(cwd: &Path) -> RunRequest {
    RunRequest {
        profile: None,
        pot: None,
        mode: RunMode::Read,
        task: TASK.to_string(),
        cwd: cwd.to_path_buf(),
        timeout_secs: None,
        model: None,
        allow_expensive: false,
    }
}

/// The pot and the profile [`choose`] decides on, with `find` saying
/// which clients are installed.
fn chosen_with(
    machine: &Machine,
    request: &RunRequest,
    find: ProgramFinder,
) -> Result<(String, String)> {
    machine.with(|world| {
        let chosen = choose_with(world, request, find)?;
        Ok((chosen.pot.id.clone(), chosen.profile))
    })
}

/// The pot and the profile [`choose`] decides on when every client is
/// installed.
fn chosen(machine: &Machine, request: &RunRequest) -> Result<(String, String)> {
    chosen_with(machine, request, all_installed)
}

/// The decision for `pot` under `profile`.
fn goes_to(pot: &str, profile: &str) -> (String, String) {
    (pot.to_string(), profile.to_string())
}

/// The text of a refusal; panics when the task was allowed or the error
/// is of another kind.
fn refusal(result: Result<(String, String)>) -> String {
    match result {
        Err(Error::Policy(reason)) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// Make this command one that is started from the Kiro session
/// [`SESSION`], whose record is changed by `change`.
fn called_from_session(machine: &mut Machine, change: impl FnOnce(&mut Session)) {
    machine.set(KIRO_SESSION_ENV, SESSION);
    machine
        .store
        .update_session(ClientKind::Kiro, SESSION, change)
        .unwrap();
}

/// A directory the way a session record holds it.
fn recorded(dir: &Path) -> Option<String> {
    Some(paths::normalize(&dealer::resolved_dir(dir)))
}

/// Put text that is no JSON where a state file should be.
fn damage(machine: &Machine, key: &str) {
    let file = machine.dirs.state_dir.join(key);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, "{ not json").unwrap();
}

/// Let the Kiro stand-in report that `kiro-work` has used `used` of a
/// month that ends in three days and two hours.
fn kiro_has_used(machine: &Machine, used: f64) {
    let month = window("month", used, IN_3D_2H);
    machine.client_says("kiro-work", &reading("kiro-work", 0, vec![month]));
}

mod choose;
mod command;
mod describe;
mod handover;
mod models;
mod project;
mod refresh;
mod require;
mod run;
