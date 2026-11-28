//! The hook file `install` plans for Kiro.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::DEFAULT_HOME;
use crate::clients::hook_files::{own_file_plan, platform_shell};
use crate::clients::pots::pot_dirs;
use crate::clients::{ClientKind, FilePlan};
use crate::config::{Config, OnMismatch, Settings, UnknownProfile};
use crate::error::Result;
use crate::install;

/// The name of the hook file `install` writes into the client's `hooks/`.
pub(super) const HOOK_FILE: &str = "tokendealer.json";

/// The directory below the client's directory that holds its hook files.
pub(super) const HOOKS_DIR: &str = "hooks";

/// What the hook file is for, in one line for the user.
const WHAT: &str = "hooks that let Kiro call tokendealer";

/// Whether the configuration can ask for a refusal, by `block` or by
/// `handover`. Only then is the tool hook worth its price: it starts a
/// process before every tool call.
fn can_refuse(settings: &Settings) -> bool {
    settings.unknown_profile == UnknownProfile::Block
        || matches!(
            settings.on_mismatch,
            OnMismatch::Block | OnMismatch::Handover
        )
}

/// The content of the hook file: a session-start and a prompt hook that run
/// `command`, and with `tool_hook` one before every tool call. Pretty JSON
/// with two spaces and a final newline, so that a second `install` writes
/// the same bytes.
pub(super) fn hook_file(command: &str, tool_hook: bool) -> String {
    let hook = |name: &str, trigger: &str| {
        json!({
            "name": format!("tokendealer: {name}"),
            "trigger": trigger,
            "action": {"type": "command", "command": command},
        })
    };
    let mut hooks = vec![
        hook("session start", "SessionStart"),
        hook("prompt", "UserPromptSubmit"),
    ];
    if tool_hook {
        hooks.push(hook("tool use", "PreToolUse"));
    }
    format!("{:#}\n", json!({"version": "v1", "hooks": hooks}))
}

/// The directories of the configured Kiro pots, each once and in the order of
/// the configuration, or the default directory when no pot is a Kiro pot.
/// Two spellings of one directory, as the platform `windows` names sees them,
/// are one.
pub(super) fn client_dirs(config: &Config, home: &Path, windows: bool) -> Vec<PathBuf> {
    pot_dirs(config, ClientKind::Kiro, DEFAULT_HOME, home, windows)
}

/// The plans for the hook file of every Kiro directory; see
/// [`Client::install_plan`](crate::clients::Client::install_plan). With
/// `remove` the content is empty, which `apply` takes as "delete".
pub(super) fn plans(
    config: &Config,
    exe: &Path,
    home: &Path,
    remove: bool,
) -> Result<Vec<FilePlan>> {
    let windows = cfg!(windows);
    let content = if remove {
        String::new()
    } else {
        // The POSIX side of the shell was measured; the Windows side is an
        // assumption that nobody has measured yet.
        let shell = platform_shell(windows);
        let command = install::hook_command(exe, shell, ClientKind::Kiro, None)?;
        hook_file(&command, can_refuse(&config.settings))
    };
    let mut plans = Vec::new();
    for dir in client_dirs(config, home, windows) {
        let path = dir.join(HOOKS_DIR).join(HOOK_FILE);
        plans.extend(own_file_plan(path, &content, WHAT)?);
    }
    Ok(plans)
}
