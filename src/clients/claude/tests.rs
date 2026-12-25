use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use tempfile::TempDir;

use super::install_plan::{commands, settings_dirs};
use super::jsonc::{without_comments, without_trailing_commas};
use super::*;
use crate::clients::pots::same_dir;
use crate::clients::{FilePlan, Tool};
use crate::config::{Config, Pot};
use crate::error::Error;
use crate::install;
use crate::quota::Window;
use crate::store::Store;
use crate::time::Unix;

/// The moment the tests look at a reading: before every reset time in the
/// fixtures, so that no window counts as started afresh.
const NOW: Unix = 1_795_800_000;

/// A session id as the client makes them up.
const SESSION: &str = "0a1b2c3d-0000-4000-8000-000000000001";

/// The home directory of the machine the fixtures describe.
const HOME: &str = "/home/example-user";

/// The directory the session in the fixtures works in.
const PROJECT: &str = "/home/example-user/src/example";

/// What the user typed. It must never show up anywhere.
const PROMPT: &str = "Example prompt text";

/// Where tokendealer is installed on the machine of the fixtures.
const EXE: &str = "/opt/example/bin/tokendealer";

/// The hook command `install` writes for [`EXE`].
const HOOK: &str = "/opt/example/bin/tokendealer hook claude-code";

/// The status line command `install` writes for [`EXE`], without a chain.
const STATUS: &str = "/opt/example/bin/tokendealer statusline";

/// A status line command of the user's own.
const FOREIGN_STATUS: &str = "/home/example-user/bin/example-status.sh --short";

/// A settings file with hooks and a status line of other tools, in the
/// layout `install` writes, so that a text can be compared with it.
const ORIGINAL: &str = r#"{
  "model": "example-model",
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "/home/example-user/bin/example-guard.sh"
          }
        ]
      }
    ],
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/home/example-user/bin/example-greeting.sh",
            "timeout": 10
          }
        ]
      }
    ]
  },
  "statusLine": {
    "type": "command",
    "command": "/home/example-user/bin/example-status.sh --short",
    "padding": 0
  },
  "permissions": {
    "allow": [
      "Bash(ls:*)"
    ]
  }
}
"#;

/// What `install` writes where there was no settings file.
const NEW_FILE: &str = r#"{
  "hooks": {
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/opt/example/bin/tokendealer hook claude-code",
            "timeout": 5
          }
        ]
      }
    ],
    "UserPromptSubmit": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/opt/example/bin/tokendealer hook claude-code",
            "timeout": 5
          }
        ]
      }
    ],
    "PreToolUse": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/opt/example/bin/tokendealer hook claude-code",
            "timeout": 5
          }
        ]
      }
    ]
  },
  "statusLine": {
    "type": "command",
    "command": "/opt/example/bin/tokendealer statusline"
  }
}
"#;

// Fixtures

/// A configuration with the profiles `work` and `private` and these pots,
/// written as TOML.
fn config(pots: &str) -> Config {
    let profiles = "version = 1\n[[profile]]\nname = \"work\"\n[[profile]]\nname = \"private\"\n";
    Config::parse(&format!("{profiles}{pots}")).unwrap()
}

/// The TOML of one pot of the profile `work`, with further keys in `more`.
fn pot_toml(id: &str, client: &str, more: &str) -> String {
    format!("[[pot]]\nid = \"{id}\"\nclient = \"{client}\"\nprofiles = [\"work\"]\n{more}\n")
}

/// A Claude Code pot with further keys in `more`, as the configuration
/// reads it.
fn pot(more: &str) -> Pot {
    config(&pot_toml("claude-work", "claude-code", more))
        .pots
        .remove(0)
}

/// The environment of a session: `CLAUDE_CONFIG_DIR` with this value, or
/// without the variable.
fn env_with(config_dir: Option<&str>) -> impl Fn(&str) -> Option<String> + use<> {
    let config_dir = config_dir.map(str::to_string);
    move |name| config_dir.clone().filter(|_| name == "CLAUDE_CONFIG_DIR")
}

/// A hook payload as the client sends it for a prompt.
fn prompt_payload() -> Value {
    json!({
        "session_id": SESSION,
        "transcript_path": "/home/example-user/.claude/projects/example/0a1b2c3d.jsonl",
        "cwd": PROJECT,
        "permission_mode": "default",
        "hook_event_name": "UserPromptSubmit",
        "prompt": PROMPT,
    })
}

/// A hook payload for the event of this name, without a prompt.
fn payload_named(event: &str) -> String {
    let mut payload = prompt_payload();
    payload["hook_event_name"] = Value::from(event);
    payload.as_object_mut().unwrap().shift_remove("prompt");
    payload.to_string()
}

/// The message of the client error that `result` must be.
fn client_error(result: Result<Event>) -> String {
    match result {
        Err(Error::Client(message)) => message,
        other => panic!("expected a client error, got {other:?}"),
    }
}

/// An event of this kind in the session of the fixtures.
fn event(kind: EventKind) -> Event {
    Event {
        client: ClientKind::ClaudeCode,
        kind,
        session_id: Some(SESSION.to_string()),
        cwd: Some(PathBuf::from(PROJECT)),
        tool: None,
        override_asked: false,
        tool_use_id: None,
    }
}

/// A decision with this refusal and this context.
fn decision(block: Option<&str>, context: Option<&str>) -> Decision {
    Decision {
        block: block.map(str::to_string),
        context: context.map(str::to_string),
        ask: false,
    }
}

/// What the adapter writes to standard output for a decision on an event.
fn stdout(kind: EventKind, decision: &Decision) -> String {
    Claude.render(&event(kind), decision).stdout
}

/// Every kind of event there is.
const KINDS: [EventKind; 6] = [
    EventKind::SessionStart,
    EventKind::PromptSubmit,
    EventKind::PreToolUse,
    EventKind::Stop,
    EventKind::SessionEnd,
    EventKind::Other,
];

/// The status line JSON of a subscription account with these limits.
fn status_json(rate_limits: Value) -> Value {
    json!({
        "hook_event_name": "Status",
        "session_id": SESSION,
        "cwd": PROJECT,
        "model": {"id": "example-model", "display_name": "Example"},
        "workspace": {"current_dir": PROJECT, "project_dir": PROJECT},
        "version": "2.1.0",
        "rate_limits": rate_limits,
    })
}

/// The limits of an account that has used a third of its five hours, most
/// of its week and a little of one model's week.
fn usual_limits() -> Value {
    json!({
        "five_hour": {"used_percentage": 34.5, "resets_at": 1_795_830_000},
        "seven_day": {"used_percentage": 61, "resets_at": 1_796_200_000},
        "seven_day_opus": {"used_percentage": 10, "resets_at": 1_796_200_000},
    })
}

/// What the status line with these limits is read as.
fn parsed(rate_limits: Value) -> StatusInput {
    parse_statusline(&status_json(rate_limits).to_string())
}

/// An input in which nothing was found.
fn empty_input() -> StatusInput {
    StatusInput {
        session_id: None,
        cwd: None,
        windows: Vec::new(),
        extras: Vec::new(),
    }
}

/// The names of the windows of an input, in their order.
fn window_names(input: &StatusInput) -> Vec<&str> {
    input.windows.iter().map(|w| w.name.as_str()).collect()
}

/// Text split into the arguments it lists.
fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

/// The arguments of a read task, as the contract lists them.
const READ_ARGS: &str = "-p --output-format text --restricted --safe-mode --strict-mcp-config \
        --permission-prompts none --permission-mode manual --tools Read,Grep,Glob";

/// The settings file of the default client directory below `home`.
fn settings_path(home: &Path) -> PathBuf {
    home.join(".claude").join("settings.json")
}

/// A home directory whose default client directory holds this settings
/// file, or none.
fn home_with(settings: Option<&str>) -> TempDir {
    let home = TempDir::new().unwrap();
    if let Some(text) = settings {
        write_settings(home.path(), text);
    }
    home
}

/// Write the settings file of the default client directory below `home`.
fn write_settings(home: &Path, text: &str) {
    let path = settings_path(home);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// The plans for a machine without configured Claude pots.
fn plans(home: &Path, remove: bool) -> Result<Vec<FilePlan>> {
    Claude.install_plan(&config(""), Path::new(EXE), home, remove)
}

/// The one plan for the default client directory below `home`.
fn plan(home: &Path, remove: bool) -> FilePlan {
    let mut plans = plans(home, remove).unwrap();
    assert_eq!(plans.len(), 1);
    plans.remove(0)
}

/// The settings a plan for this file would write, as JSON.
fn planned(settings: &str, remove: bool) -> Value {
    let home = home_with(Some(settings));
    serde_json::from_str(&plan(home.path(), remove).content).unwrap()
}

/// The settings file after `install` was applied to this one.
fn installed(settings: &str) -> String {
    let home = home_with(Some(settings));
    plan(home.path(), false).content
}

/// The hook entry `install` writes for a command.
fn entry_for(command: &str) -> Value {
    json!({"hooks": [{"type": "command", "command": command, "timeout": 5}]})
}

/// `text`, which is indented by two spaces a level, indented by `unit`
/// a level instead.
fn indented_by(text: &str, unit: &str) -> String {
    let line = |line: &str| {
        let body = line.trim_start_matches(' ');
        let depth = (line.len() - body.len()) / 2;
        format!("{}{body}", unit.repeat(depth))
    };
    text.split_inclusive('\n').map(line).collect()
}

/// `text` with the line ends Windows editors write.
fn with_crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

/// `text` in every form `install` keeps: indented by two spaces, four
/// spaces and tabs, each with both line ends, each with and without a
/// final newline.
fn forms_of(text: &str) -> Vec<String> {
    let mut forms = Vec::new();
    for unit in ["  ", "    ", "\t"] {
        let indented = indented_by(text, unit);
        for ended in [indented.clone(), indented.trim_end().to_string()] {
            forms.extend([with_crlf(&ended), ended]);
        }
    }
    forms
}

/// The message of the configuration error that `result` must be.
fn config_error(result: Result<Vec<FilePlan>>) -> String {
    match result {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    }
}

mod hooks;
mod install_plan;
mod run_plan;
mod session;
mod settings_files;
mod statusline;
mod tool;
mod tool_hook;
