//! Handing a task to Claude Code without a terminal.

use std::collections::BTreeMap;
use std::path::Path;

use super::{CONFIG_DIR_ENV, DEFAULT_HOME, PROGRAM};
use crate::clients::{ExecPlan, RunMode, pot_args, pot_home};
use crate::config::Pot;

/// The arguments of every hand-over: print mode, with the answer as plain text.
const PRINT_ARGS: [&str; 3] = ["-p", "--output-format", "text"];

/// The arguments that shut a read or write hand-over off from the user's own
/// settings, servers and permission prompts.
const LOCKED_ARGS: [&str; 5] = [
    "--restricted",
    "--safe-mode",
    "--strict-mcp-config",
    "--permission-prompts",
    "none",
];

/// The arguments that limit a hand-over to what `mode` allows; see
/// [`Client::exec_plan`](crate::clients::Client::exec_plan).
fn mode_args(mode: RunMode) -> Vec<&'static str> {
    let (permission_mode, tools) = match mode {
        RunMode::Read => ("manual", "Read,Grep,Glob"),
        RunMode::Write => ("acceptEdits", "Read,Grep,Glob,Edit,Write"),
        // Nothing is added, so the client's own settings apply.
        RunMode::Full => return Vec::new(),
    };
    let limits = ["--permission-mode", permission_mode, "--tools", tools];
    LOCKED_ARGS.into_iter().chain(limits).collect()
}

/// The command that hands `prompt` to the client; see
/// [`Client::exec_plan`](crate::clients::Client::exec_plan).
pub(super) fn exec_plan(pot: &Pot, mode: RunMode, prompt: &str, home: &Path) -> ExecPlan {
    let fixed = PRINT_ARGS.into_iter().chain(mode_args(mode));
    let mut env = BTreeMap::new();
    if pot.home.is_some() {
        let dir = pot_home(pot, DEFAULT_HOME, home);
        env.insert(
            CONFIG_DIR_ENV.to_string(),
            dir.to_string_lossy().into_owned(),
        );
    }
    ExecPlan {
        program: PROGRAM.to_string(),
        args: fixed
            .map(str::to_string)
            .chain(pot_args(pot, home))
            .collect(),
        stdin: Some(prompt.to_string()),
        env,
        ..ExecPlan::default()
    }
}
