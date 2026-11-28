//! The hook file `install` plans for Copilot CLI.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::DEFAULT_HOME;
use super::hooks::{PRE_TOOL_USE, PROMPT_SUBMITTED};
use crate::clients::hook_files::own_file_plan;
use crate::clients::pots::pot_dirs;
use crate::clients::{ClientKind, FilePlan};
use crate::config::{Config, OnMismatch, Settings, UnknownProfile};
use crate::error::Result;
use crate::install::{self, Shell};

/// The name of the hook file `install` writes into the client's `hooks/`.
pub(super) const HOOK_FILE: &str = "tokendealer.json";

/// Seconds the client waits for one of our hooks. A hook answers within
/// milliseconds; the bound only keeps a stuck one from holding up a prompt.
const HOOK_TIMEOUT_SECS: u64 = 5;

/// What a planned hook file is for, in one line for the user.
const HOOK_FILE_PURPOSE: &str = "hooks that let GitHub Copilot CLI call tokendealer";

/// The events the hook file asks for. The prompt is where a session is told
/// things. A tool hook runs before every tool call, and one that fails
/// denies the call, so it is installed only where a setting can refuse
/// something: a prompt cannot be refused, a tool call can. `handover` refuses
/// tool calls as well.
///
/// The start of a session is not among them. The client does not pass what
/// a session-start hook answers on to the model (see the module doc), so a
/// hook there could tell the session nothing, and what it was given to say
/// would count as said.
fn hook_events(settings: &Settings) -> Vec<&'static str> {
    let mut events = vec![PROMPT_SUBMITTED];
    let refuses = settings.unknown_profile == UnknownProfile::Block
        || matches!(
            settings.on_mismatch,
            OnMismatch::Block | OnMismatch::Handover
        );
    if refuses {
        events.push(PRE_TOOL_USE);
    }
    events
}

/// One entry of the hook file: the command that reports `event`, written for
/// both shells. Both are always written, whatever system this runs on: the
/// client runs `bash` on macOS and Linux and `powershell` on Windows, and a
/// file that has both is right on each of them.
fn hook_entry(exe: &Path, event: &str) -> Result<Value> {
    let command = |shell| install::hook_command(exe, shell, ClientKind::Copilot, Some(event));
    Ok(json!({
        "type": "command",
        "bash": command(Shell::Posix)?,
        "powershell": command(Shell::PowerShell)?,
        "timeoutSec": HOOK_TIMEOUT_SECS,
    }))
}

/// The whole content of the hook file: pretty JSON with a final newline, so
/// that a person can read it and a diff of it stays small.
fn hook_file(settings: &Settings, exe: &Path) -> Result<String> {
    let mut hooks = Map::new();
    for event in hook_events(settings) {
        hooks.insert(event.to_string(), json!([hook_entry(exe, event)?]));
    }
    let file = json!({ "version": 1, "hooks": hooks });
    // The alternate form of a JSON value is its pretty form, two spaces deep.
    Ok(format!("{file:#}\n"))
}

/// The plans for the hook file of every Copilot directory; see
/// [`Client::install_plan`](crate::clients::Client::install_plan). With
/// `remove` the content is empty, which `apply` takes as "delete".
pub(super) fn plans(
    config: &Config,
    exe: &Path,
    home: &Path,
    remove: bool,
) -> Result<Vec<FilePlan>> {
    let content = if remove {
        String::new()
    } else {
        hook_file(&config.settings, exe)?
    };
    let mut plans = Vec::new();
    for dir in client_dirs(config, home) {
        let path = dir.join("hooks").join(HOOK_FILE);
        plans.extend(own_file_plan(path, &content, HOOK_FILE_PURPOSE)?);
    }
    Ok(plans)
}

/// The directories that get a hook file: that of every configured Copilot
/// pot, each once and in the order of the file, or the default directory when
/// no pot is configured for the client.
pub(super) fn client_dirs(config: &Config, home: &Path) -> Vec<std::path::PathBuf> {
    pot_dirs(
        config,
        ClientKind::Copilot,
        DEFAULT_HOME,
        home,
        cfg!(windows),
    )
}
