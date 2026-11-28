//! Handing a task to Kiro without a terminal, and the commands that ask it
//! for usage and models.

use std::path::Path;

use serde_json::Value;

use super::PROGRAM;
use crate::clients::{ExecPlan, Model, RunMode, pot_args};
use crate::config::Pot;

/// A command of the client with `args` and nothing on standard input.
fn command(args: [&str; 4]) -> ExecPlan {
    ExecPlan {
        program: PROGRAM.to_string(),
        args: args.map(String::from).to_vec(),
        ..ExecPlan::default()
    }
}

/// `kiro-cli chat --v2 --no-interactive /usage`: the v2 engine prints the
/// plan's count and ends.
pub(super) fn usage_command() -> ExecPlan {
    command(["chat", "--v2", "--no-interactive", "/usage"])
}

/// `kiro-cli chat --list-models --format json`, which prints the models with
/// their credit multiplier and asks no model anything.
pub(super) fn models_command() -> ExecPlan {
    command(["chat", "--list-models", "--format", "json"])
}

/// The models in what `kiro-cli chat --list-models --format json` printed
/// (3.6.2): `{"models": [{"model_id": …, "rate_multiplier": 1.3,
/// "rate_unit": "Credit"}, …], "default_model": "auto"}`. Text that is not
/// that gives no models; an entry without an id is left out.
pub(super) fn parse_model_list(output: &str) -> Vec<Model> {
    let Some(start) = output.find('{') else {
        return Vec::new();
    };
    // The first JSON value; what follows it, a line the client adds, is
    // not part of the list.
    let mut values = serde_json::Deserializer::from_str(output.get(start..).unwrap_or_default())
        .into_iter::<Value>();
    let Some(Ok(root)) = values.next() else {
        return Vec::new();
    };
    let default = root.get("default_model").and_then(Value::as_str);
    let Some(models) = root.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    models
        .iter()
        .filter_map(|model| model_entry(model, default))
        .collect()
}

/// One entry of the model list, or `None` when it has no id. The note says
/// what the model costs, and `default` in front when it is the default.
fn model_entry(model: &Value, default: Option<&str>) -> Option<Model> {
    let id = model.get("model_id")?.as_str()?.to_string();
    let rate = model.get("rate_multiplier").and_then(Value::as_f64);
    let unit = model.get("rate_unit").and_then(Value::as_str);
    let cost = rate.map(|rate| match unit {
        Some(unit) => format!("{rate}x {}s", unit.to_lowercase()),
        None => format!("{rate}x"),
    });
    let note = match (default == Some(id.as_str()), cost) {
        (true, Some(cost)) => Some(format!("default, {cost}")),
        (true, None) => Some("default".to_string()),
        (false, cost) => cost,
    };
    Some(Model { id, note })
}

/// The flag that tells the client which tools a handed-over task may use
/// without asking. Without a terminal a tool that is not trusted is refused.
///
/// A task runs on the v2 engine, whose own names these are. On 3.6.2 the v3
/// engine started without a terminal built its list of tools before the MCP
/// servers that run as local programs had answered, so a task there saw
/// none of them; v2 waits for them (measured on 28.11.2026). On v2 read
/// mode read a file and refused both writing one and running a command.
/// `fs_write` creates and edits files; a command, a deletion among them,
/// needs the shell tool, which only `full` trusts.
///
/// `read_tools`, the MCP tools a pot lists as reading ones, are trusted in
/// `read` and `write` mode as well. `full` trusts every tool anyway.
pub(super) fn trust_flag(mode: RunMode, read_tools: &[String]) -> String {
    let own: &[&str] = match mode {
        RunMode::Read => &["fs_read", "grep", "glob"],
        RunMode::Write => &["fs_read", "fs_write", "grep", "glob"],
        RunMode::Full => return "--trust-all-tools".to_string(),
    };
    let names: Vec<&str> = own
        .iter()
        .copied()
        .chain(read_tools.iter().map(String::as_str))
        .collect();
    format!("--trust-tools={}", names.join(","))
}

/// The command that hands `prompt` to the client; see
/// [`Client::exec_plan`](crate::clients::Client::exec_plan).
pub(super) fn exec_plan(pot: &Pot, mode: RunMode, prompt: &str, home: &Path) -> ExecPlan {
    let fixed = [
        "chat",
        "--agent-engine",
        "v2",
        "--no-interactive",
        "--wrap",
        "never",
    ];
    let mut args: Vec<String> = fixed.map(String::from).to_vec();
    args.push(trust_flag(mode, &pot.read_tools));
    args.extend(pot_args(pot, home));
    ExecPlan {
        program: PROGRAM.to_string(),
        args,
        stdin: Some(prompt.to_string()),
        ..ExecPlan::default()
    }
}
