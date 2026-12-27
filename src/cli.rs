//! The command line.
//!
//! Each subcommand is a thin layer: read the configuration, call into the
//! library, print. Two of them are started by other programs and follow rules
//! of their own; see [`run`].
//!
//! The layout follows the responsibilities: `args` holds what clap reads,
//! `guard` the rules the two client-started commands share, `scene` what
//! a command knows of its machine, `output` what a command leaves behind,
//! and one module per subcommand (or family) does the work.

mod allow;
mod args;
mod config;
mod config_report;
mod doctor;
mod guard;
mod handover;
mod hook;
mod install;
mod models;
mod offload;
mod output;
mod overview;
mod profile;
mod refresh;
mod scene;
mod setup;
mod status;
mod statusline;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::time::Instant;

use clap::Parser;

use self::args::{Cli, Command, OffloadAction, ProfileAction};
use self::output::{Output, emit};
use self::scene::in_world;
use crate::error::Result;

pub use self::allow::HANDOVER_COMMANDS;
pub(crate) use self::allow::handover_may_run;
pub use self::guard::{HOOK_DEADLINE_MS, TEST_DEADLINE_ENV};
pub(crate) use self::scene::this_program;
pub use self::statusline::CHAIN_TIMEOUT_MS;

/// The name this program is installed under and is looked for on `PATH`.
const NAME: &str = "tokendealer";

/// Run the command line and return the exit code.
///
/// Errors are printed to standard error as `tokendealer: <message>` and exit
/// with [`crate::Error::exit_code`]. The command line is parsed with
/// `try_parse_from`, so that this function decides how a mistake ends.
///
/// **`hook` and `statusline`** are started by a client on every prompt, so a
/// broken tokendealer must never stand between a user and their assistant.
/// When the first argument is one of the two, looked at before clap sees
/// anything:
///
/// - a command line that does not parse, any error and any panic end in exit
///   code 0 with at most one line on standard error; a panic hook that prints
///   nothing is installed first. The only non-zero exit a hook ever makes is
///   the one [`crate::clients::Client::render`] returned for a decision;
/// - input is read on a thread of its own, up to `MAX_PAYLOAD_BYTES`. If it
///   has not ended after `HOOK_STDIN_WAIT_MS`, or standard input is a
///   terminal, the answer is nothing;
/// - a watchdog ends the process with exit code 0 after
///   [`HOOK_DEADLINE_MS`], whatever it is doing, except that an answer being
///   written then is let finish and keeps its exit code;
/// - usage is read with [`crate::dealer::HOOK_MAX_BYTES`];
/// - without a configuration file both are silent. With one that cannot be
///   read, a session-start hook answers with the context line
///   `[tokendealer] The configuration cannot be read, so no profile rules are
///   applied. Run: <program> config check`, written through the adapter, and
///   the status line shows `tokendealer: config error`. The line never quotes
///   the file.
///
/// **`statusline`** reads Claude Code's JSON, stores the reading it holds for
/// the session's pot, and prints the chained command's output followed by
/// [`crate::render::statusline`] for the session's profile, on stored
/// readings only. The chained command is started through the platform shell
/// (`sh -c`, on Windows `cmd /D /S /C`), gets the same input, and may
/// take [`CHAIN_TIMEOUT_MS`] less the time this process has used before it
/// starts the command, the wait for its own input included: about a second
/// at best. A command that needs longer loses its output, never ours. Its
/// last line and ours are joined with ` | `.
///
/// **The other commands**: `status`, `next`, `profile show` and `run` use the
/// profile of the calling session ([`crate::dealer::calling_session`]) and
/// else of the current directory. `status` and `next` read usage afresh and
/// without a byte limit. `status --all` ranks every pot. `next` prints the id
/// of the first usable pot of the profile in ranked order
/// ([`crate::rank::best`]), the subscription to turn to, and exits with a
/// policy error when there is none; where a task would go is another
/// question, which `run --dry-run` answers
/// ([`crate::exec::handover_pot`]). `profile set` without `--dir` and
/// `--session` pins the current directory, and `profile unset` takes the
/// same options to remove that pin again. `run` takes the task from its
/// arguments, joined with spaces, or from standard input when there are
/// none; `--timeout 0` is a usage error. `install` prints
/// [`crate::install::preview`] of every planned file and writes only with
/// `--apply`. `config check` prints the profiles and pots it understood, and
/// `config init` writes the example configuration where `config path` says,
/// creating the directory, and refuses when a file is there. `doctor` exits
/// 1 when a check fails.
pub fn run(args: impl IntoIterator<Item = OsString>) -> i32 {
    let args: Vec<OsString> = args.into_iter().collect();
    let output = if guard::is_guarded(&args) {
        guard::guarded(&args)
    } else {
        command(&args)
    };
    emit(&output)
}

/// Parse the command line of every other command, answer it, and turn an
/// error into the output [`run`] promises for it.
fn command(args: &[OsString]) -> Output {
    match Cli::try_parse_from(args) {
        Ok(cli) => {
            answer(cli.command, Instant::now()).unwrap_or_else(|error| Output::failure(&error))
        }
        Err(error) => usage_output(&error),
    }
}

/// What clap's verdict on a command line becomes: help and version go to
/// standard output and are a success, a mistake goes to standard error with
/// the exit code of a usage error.
fn usage_output(error: &clap::Error) -> Output {
    let text = error.render().to_string();
    if error.use_stderr() {
        Output::usage(text.trim_end())
    } else {
        Output::text(text)
    }
}

/// Answer one parsed command: the dispatch table of the program, and
/// nothing else. `started` is when this process began to work, for the one
/// command that has to share out a deadline.
///
/// The configuration commands make no [`scene::Scene`] and open no state
/// directory: looking at the configuration must not create anything, and the
/// example needs nothing of this machine, not even a home directory.
fn answer(command: Command, started: Instant) -> Result<Output> {
    match command {
        Command::Config { action } => config::run(&action),
        Command::Hook { client, event } => hook::run(client, event.as_deref()),
        Command::Statusline { chain_b64 } => statusline::run(chain_b64.as_deref(), started),
        Command::Doctor => doctor::run(),
        Command::Setup(args) => setup::run(&args),
        Command::Status { json, profile, all } => {
            in_world(|scene, world| status::show(world, &scene.cwd, json, profile.as_deref(), all))
        }
        Command::Next { profile } => {
            in_world(|scene, world| status::next(world, &scene.cwd, profile.as_deref()))
        }
        Command::Profile { action } => {
            let action = action.unwrap_or(ProfileAction::Show { dir: None });
            in_world(|scene, world| profile::run(world, &scene.cwd, &action))
        }
        Command::Run(args) => in_world(|scene, world| handover::run(world, &scene.cwd, args)),
        Command::Refresh { pots } => in_world(|_, world| refresh::run(world, &pots)),
        Command::Models { pots, json } => in_world(|_, world| models::run(world, &pots, json)),
        Command::Offload { action } => match action {
            OffloadAction::Clean { all } => in_world(|_, world| offload::clean(world, all)),
            OffloadAction::Markers {
                scan,
                profile,
                apply,
            } => offload::markers(scan, profile, apply),
        },
        Command::Install {
            client,
            apply,
            remove,
        } => {
            in_world(|scene, world| install::run(world, &scene.program.path, client, apply, remove))
        }
    }
}
