//! Handing a task to Copilot CLI without a terminal, and asking it for its
//! models.

use std::collections::BTreeMap;
use std::path::Path;

use super::{DEFAULT_HOME, HOME_ENV, PROGRAM};
use crate::clients::{ExecPlan, Model, RunMode, pot_args, pot_home};
use crate::config::{Pot, Unit};

/// The tool flags that hold a handed-over task to what `mode` allows.
fn mode_flags(mode: RunMode) -> &'static [&'static str] {
    match mode {
        RunMode::Read => &["--deny-tool=shell", "--deny-tool=write"],
        RunMode::Write => &["--allow-tool=write", "--deny-tool=shell"],
        RunMode::Full => &["--allow-all-tools"],
    }
}

/// The command that hands `prompt` to the client; see
/// [`Client::exec_plan`](crate::clients::Client::exec_plan).
pub(super) fn exec_plan(pot: &Pot, mode: RunMode, prompt: &str, home: &Path) -> ExecPlan {
    let mut args = vec!["--no-ask-user".to_string(), "-s".to_string()];
    args.extend(mode_flags(mode).iter().map(ToString::to_string));
    args.extend(pot_args(pot, home));
    let pot_dir = pot_home(pot, DEFAULT_HOME, home);
    let pot_dir = pot_dir.to_string_lossy().into_owned();
    ExecPlan {
        program: PROGRAM.to_string(),
        args,
        stdin: Some(prompt.to_string()),
        env: BTreeMap::from([(HOME_ENV.to_string(), pot_dir)]),
        ..ExecPlan::default()
    }
}

/// The least the client takes for `--max-ai-credits` (`copilot help limits`,
/// 1.0.129).
const LEAST_CREDIT_LIMIT: f64 = 30.0;

/// The arguments that tie a run to the session `session` and hold it to
/// `cap`; see [`Client::run_args`](crate::clients::Client::run_args). The
/// limit is a whole number of credits. The client has no limit in premium
/// requests, so a pot counted in those gets the session alone.
pub(super) fn run_args(pot: &Pot, session: &str, cap: f64) -> Vec<String> {
    let mut args = vec!["--session-id".to_string(), session.to_string()];
    if pot.unit() == Unit::Credits {
        let credits = cap.floor().max(LEAST_CREDIT_LIMIT);
        args.extend(["--max-ai-credits".to_string(), format!("{credits:.0}")]);
    }
    args
}

/// `copilot help config`, whose entry for `model` lists the models the client
/// takes.
pub(super) fn models_command() -> ExecPlan {
    ExecPlan {
        program: PROGRAM.to_string(),
        args: ["help", "config"].map(String::from).to_vec(),
        ..ExecPlan::default()
    }
}

/// The models named in `copilot help config`: the lines `- "name"` that
/// follow the entry for `model`, up to the first line that is not one.
pub(super) fn parse_model_list(output: &str) -> Vec<Model> {
    let mut lines = output
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("`model`:"));
    if lines.next().is_none() {
        return Vec::new();
    }
    lines
        .map(str::trim)
        .take_while(|line| line.starts_with("- \""))
        .filter_map(|line| {
            let id = line.strip_prefix("- \"")?.strip_suffix('"')?;
            (!id.is_empty()).then(|| Model {
                id: id.to_string(),
                note: None,
            })
        })
        .collect()
}
