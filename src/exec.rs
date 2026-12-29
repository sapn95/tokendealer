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

use crate::budget::Guard;
use crate::clients::RunMode;
use crate::config::Pot;
use crate::dealer::{self, World};
use crate::error::{Error, Result};
use crate::paths::Env;
use crate::process::{self, Ending};

pub use self::choose::choose;
pub(crate) use self::choose::mode_name;
pub use self::describe::describe;
pub use self::handover::handover_pot;
pub(crate) use self::handover::no_pots;
use self::model::models_of;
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
    /// Whether the model may be one the pot's budget counts as expensive.
    pub allow_expensive: bool,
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
/// the client in the directory of the request after
/// [`crate::paths::resolve_dir`]. Returns the client's exit code. The time
/// limit is `request.timeout_secs`, at most `settings.run_timeout_secs`.
///
/// On a pot with a budget the run first takes a place, for which it waits up
/// to its time limit, and it is ended when it uses more than it may; see
/// [`crate::budget`]. What there is to tell about that goes to `say`, line by
/// line, while it happens. Nothing else is printed here: what would be
/// started is [`describe`](fn@describe)d by the caller that was asked for a dry run,
/// which then does not call this.
pub fn run(world: &World, request: &RunRequest, say: &mut dyn FnMut(&str)) -> Result<i32> {
    let chosen = choose(world, request)?;
    let guard = guard(world, &chosen);
    let request = with_default_model(request, &chosen, guard.as_ref());
    check_model(world, &chosen, &request)?;
    let limit = time_limit(request.timeout_secs, world.config.settings.run_timeout_secs);
    // The directory is resolved the way `choose` resolved it, so that the
    // task starts in the directory its profile was decided for.
    let cwd = dealer::resolved_dir(&request.cwd);
    let mut plan = plan(world, &chosen, &request);
    let Some(guard) = guard else {
        return process::run_to_end(&plan, &cwd, limit, world.env);
    };
    let model = model_of(&chosen, &request);
    guard.check_model(model, request.allow_expensive)?;
    // Nobody should wait for a place and then hear that there is no client.
    check_installed(world, &chosen)?;
    let ticket = guard.admit(model, &cwd, limit, say)?;
    plan.args.extend(ticket.args());
    match process::run_watched(&plan, &cwd, limit, world.env, || ticket.is_over()) {
        Ok(Ending::Exited(code)) => {
            say(&ticket.settle(Some(code)));
            Ok(code)
        }
        Ok(Ending::Stopped) => {
            let error = ticket.overrun();
            say(&ticket.settle(None));
            Err(error)
        }
        // The client was not found, or could not be waited for. Whether it
        // left a session tells which, and what it cost.
        Err(error) => {
            say(&ticket.settle(Some(1)));
            Err(error)
        }
    }
}

/// What a dry run finds out: the pot, the plan, and on a pot with a budget
/// the line about it.
pub struct Preview<'a> {
    /// The pot and the profile.
    pub chosen: Chosen<'a>,
    /// The command that would be started. The arguments that tie a real run
    /// to its place in the budget are not among it.
    pub plan: crate::clients::ExecPlan,
    /// What the pot has left and what the run would use.
    pub budget: Option<String>,
}

/// Make every check [`run`] makes, in the same order, and start nothing.
pub fn preview<'a>(world: &World<'a>, request: &RunRequest) -> Result<Preview<'a>> {
    let chosen = choose(world, request)?;
    let guard = guard(world, &chosen);
    let request = with_default_model(request, &chosen, guard.as_ref());
    check_model(world, &chosen, &request)?;
    let model = model_of(&chosen, &request);
    if let Some(guard) = &guard {
        guard.check_model(model, request.allow_expensive)?;
    }
    check_installed(world, &chosen)?;
    let budget = guard.map(|guard| guard.preview(model)).transpose()?;
    let plan = plan(world, &chosen, &request);
    Ok(Preview {
        chosen,
        plan,
        budget,
    })
}

/// The budget guard of the chosen pot, if the pot has one.
fn guard<'a>(world: &'a World<'a>, chosen: &'a Chosen<'a>) -> Option<Guard<'a>> {
    let models = models_of(world, chosen.pot);
    Guard::new(world, chosen.pot, &chosen.profile, models)
}

/// The request with the default model of the pot's budget, where neither the
/// request nor the pot's `args` name a model.
fn with_default_model(request: &RunRequest, chosen: &Chosen, guard: Option<&Guard>) -> RunRequest {
    let mut request = request.clone();
    if request.model.is_none() && chosen.pot.model_in_args().is_none() {
        let default = guard.and_then(Guard::default_model);
        request.model = default.map(str::to_string);
    }
    request
}

/// The model a run is started with, as far as tokendealer picks it.
fn model_of<'a>(chosen: &'a Chosen, request: &'a RunRequest) -> Option<&'a str> {
    let asked = request.model.as_deref();
    asked.or_else(|| chosen.pot.model_in_args())
}

/// The seconds a task may run: what was asked for, but never more than the
/// configuration allows.
fn time_limit(asked: Option<u64>, max: u64) -> u64 {
    asked.map_or(max, |asked| asked.min(max))
}

#[cfg(test)]
mod tests;
