//! The command an offloaded task is started with: fixed flags that shut the
//! client off from its user's setup, the shell, the network and everything
//! outside the run's directory.

use std::collections::BTreeMap;
use std::path::Path;

use crate::clients::{ExecPlan, RunMode};

/// Every flag the offload passes, which the client's help must name; see
/// [`super::program::resolve`].
pub(crate) const REQUIRED_FLAGS: [&str; 14] = [
    "--print",
    "--output-format",
    "--safe-mode",
    "--restricted",
    "--strict-mcp-config",
    "--disable-slash-commands",
    "--permission-mode",
    "--permission-prompts",
    "--tools",
    "--disallowedTools",
    "--settings",
    "--no-session-persistence",
    "--system-prompt",
    "--max-budget-usd",
];

/// The tools no offloaded task may have, named on top of the tool list: what
/// runs commands, reaches the network or starts other agents.
pub(crate) const DENIED_TOOLS: [&str; 7] = [
    "Bash",
    "PowerShell",
    "WebFetch",
    "WebSearch",
    "Agent",
    "Task",
    "TaskStop",
];

/// The tools a writing task gets. A reading task gets none and answers from
/// the task alone.
pub(crate) const WRITE_TOOLS: &str = "Read,Grep,Glob,Edit,Write";

/// The system prompt of every offloaded task.
pub(crate) const SYSTEM_PROMPT: &str = "You are a coding assistant. Work only on the task you are given, only in the current directory, and answer in plain text. You have no shell and no network. Put any file you are asked for into the current directory.";

/// Variables set for every offloaded task: no auto memory, no CLAUDE.md
/// files, no traffic beyond the model's own, no telemetry, no error reports,
/// no surveys.
pub(crate) const OFFLOAD_ENV: [(&str, &str); 7] = [
    ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
    ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1"),
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("DISABLE_TELEMETRY", "1"),
    ("DISABLE_ERROR_REPORTING", "1"),
    ("DISABLE_FEEDBACK_COMMAND", "1"),
    ("CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY", "1"),
];

/// The settings file of a run: file tools may not reach outside the working
/// directory, no other directory is added, and permissions cannot be
/// bypassed.
pub(crate) const SETTINGS: &str = r#"{
  "permissions": {
    "additionalDirectories": [],
    "disableBypassPermissionsMode": "disable",
    "deny": ["Bash", "PowerShell", "WebFetch", "WebSearch"]
  },
  "blockReadsOutsideWorkingDirectories": true,
  "blockWritesOutsideWorkingDirectories": true
}
"#;

/// What a plan is made of beyond the mode: the program, the settings file,
/// the task, and the limits of the run.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Inputs<'a> {
    /// The client by absolute path.
    pub(crate) program: &'a Path,
    /// The run's settings file.
    pub(crate) settings: &'a Path,
    /// The task, given on standard input.
    pub(crate) task: &'a str,
    /// The client's cost limit.
    pub(crate) budget_usd: f64,
    /// The model, if one was asked for.
    pub(crate) model: Option<&'a str>,
}

/// The command for an offloaded task of `mode`, which is `read` or `write`.
/// The pot's own arguments are not used: no pot setting can add a tool or a
/// directory. Nothing here depends on anything but the inputs.
pub(crate) fn offload_plan(mode: RunMode, inputs: &Inputs) -> ExecPlan {
    let (permission_mode, tools) = match mode {
        RunMode::Write => ("acceptEdits", WRITE_TOOLS),
        RunMode::Read | RunMode::Full => ("dontAsk", ""),
    };
    let mut args: Vec<String> = [
        "--print",
        "--output-format",
        "json",
        "--safe-mode",
        "--restricted",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--no-session-persistence",
        "--permission-mode",
        permission_mode,
        "--permission-prompts",
        "none",
        "--tools",
        tools,
        "--disallowedTools",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    args.extend(DENIED_TOOLS.iter().map(|tool| (*tool).to_string()));
    args.extend([
        "--settings".to_string(),
        inputs.settings.to_string_lossy().into_owned(),
        "--system-prompt".to_string(),
        SYSTEM_PROMPT.to_string(),
        "--max-budget-usd".to_string(),
        format!("{:.2}", inputs.budget_usd),
    ]);
    if let Some(model) = inputs.model {
        args.extend(["--model".to_string(), model.to_string()]);
    }
    let env: BTreeMap<String, String> = OFFLOAD_ENV
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect();
    ExecPlan {
        program: inputs.program.to_string_lossy().into_owned(),
        args,
        stdin: Some(inputs.task.to_string()),
        env,
        ..ExecPlan::default()
    }
}

/// Whether `model` may be passed: letters, digits, dots, dashes and
/// underscores, 1 to 64 of them, and not starting with a dash.
pub(crate) fn valid_model(model: &str) -> bool {
    (1..=64).contains(&model.len())
        && !model.starts_with('-')
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}
