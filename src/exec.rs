//! Handing a task to a client, and asking a client for its usage.
//!
//! This is where the profile rule is enforced: a task only ever goes to a pot
//! its profile may use, and without a profile it goes nowhere. It is a guard
//! rail against mistakes, not a sandbox: a process that can run commands can
//! start a client itself.

mod choose;
mod describe;
mod handover;
mod model;
mod plan;
mod require;
mod usage;

use std::path::PathBuf;

use crate::clients::RunMode;
use crate::config::Pot;
use crate::dealer::{self, World};
use crate::error::{Error, Result};
use crate::paths::Env;
use crate::process;

pub use self::choose::choose;
pub(crate) use self::choose::mode_name;
pub use self::describe::describe;
pub use self::handover::handover_pot;
pub(crate) use self::handover::no_pots;
pub use self::model::{check_model, models};
pub(crate) use self::plan::passed;
pub use self::plan::plan;
pub(crate) use self::require::check_require;
pub use self::usage::refresh;

/// Complete the environment of a command planned for `pot` the way every
/// hand-over's is completed; see [`plan`](fn@plan). The offload builds on it.
pub(crate) fn with_environment(
    world: &World,
    pot: &Pot,
    command: crate::clients::ExecPlan,
) -> crate::clients::ExecPlan {
    self::plan::with_environment(world, pot, command, process::covers)
}

/// Seconds a usage command may take.
pub(crate) const USAGE_TIMEOUT_SECS: u64 = 60;

/// How a program is looked up on `PATH`: [`crate::process::find_program`] in
/// the program, and a stand-in in a test, which has no clients installed.
pub type ProgramFinder = fn(&str, Env) -> Option<PathBuf>;

/// What `tokendealer run` was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// The profile named on the command line.
    pub profile: Option<String>,
    /// The pot named on the command line.
    pub pot: Option<String>,
    /// How much the task may do.
    pub mode: RunMode,
    /// The task, as the user or the requesting assistant wrote it.
    pub task: String,
    /// The directory the task works in.
    pub cwd: PathBuf,
    /// Seconds the task may run; the configured limit when `None`.
    pub timeout_secs: Option<u64>,
    /// The model the client is told to use; its own choice when `None`.
    pub model: Option<String>,
}

/// The pot a task goes to, and the profile that allowed it.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen<'a> {
    /// The pot.
    pub pot: &'a Pot,
    /// The profile the task runs under.
    pub profile: String,
}

/// A refusal: the one error [`choose`](fn@choose) gives for everything a rule forbids.
fn refuse<T>(reason: String) -> Result<T> {
    Err(Error::Policy(reason))
}

/// Whether the client of the chosen pot can be started: its program is on
/// `PATH`. A pot named with `--pot` is taken without this look, and [`run`]
/// then fails as it starts the program, with this very error, so a dry run
/// asks here and fails the same way instead of describing a start that
/// cannot happen. A [`crate::Error::Client`], exit code 5, when it is not.
pub fn check_installed(world: &World, chosen: &Chosen) -> Result<()> {
    check_installed_with(world, chosen, process::find_program)
}

/// [`check_installed`] with the lookup of programs handed in.
fn check_installed_with(world: &World, chosen: &Chosen, find: ProgramFinder) -> Result<()> {
    let program = (world.clients)(chosen.pot.client).program();
    match find(program, world.env) {
        Some(_) => Ok(()),
        None => Err(Error::Client(format!("{program} is not on PATH"))),
    }
}

/// Hand over a task and wait for it: [`choose`](fn@choose), [`plan`](fn@plan), then
/// [`crate::process::run_to_end`] in the directory of the request after
/// [`crate::paths::resolve_dir`]. Returns the client's exit code. The time
/// limit is `request.timeout_secs`, at most `settings.run_timeout_secs`.
/// Nothing is printed here: what would be started is [`describe`](fn@describe)d by the
/// caller that was asked for a dry run, which then does not call this.
pub fn run(world: &World, request: &RunRequest) -> Result<i32> {
    let chosen = choose(world, request)?;
    check_model(world, &chosen, request)?;
    let plan = plan(world, &chosen, request);
    let limit = time_limit(request.timeout_secs, world.config.settings.run_timeout_secs);
    // The directory is resolved the way `choose` resolved it, so that the
    // task starts in the directory its profile was decided for.
    let cwd = dealer::resolved_dir(&request.cwd);
    process::run_to_end(&plan, &cwd, limit, world.env)
}

/// The seconds a task may run: what was asked for, but never more than the
/// configuration allows.
fn time_limit(asked: Option<u64>, max: u64) -> u64 {
    asked.map_or(max, |asked| asked.min(max))
}

#[cfg(test)]
mod tests;
