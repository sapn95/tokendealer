//! The settings files `install` plans for Claude Code.

use std::path::{Path, PathBuf};

use serde_json::Map;

use super::DEFAULT_HOME;
use super::entries::{put_hooks, put_status_line, take_hooks, take_status_line};
use super::form::Form;
use super::jsonc::parse_settings;
use crate::clients::hook_files::platform_shell;
use crate::clients::pots::pot_dirs;
use crate::clients::{ClientKind, FilePlan};
use crate::config::{Config, OnMismatch, Settings};
use crate::error::Result;
use crate::install;

/// The file in the client's directory that holds hooks and the status line.
pub(super) const SETTINGS_FILE: &str = "settings.json";

/// What a plan of this adapter says its file is for.
const WHAT: &str = "Claude Code hooks and status line";

/// The two command lines `install` writes into a settings file.
pub(super) struct Commands {
    /// What the client runs for a hook event.
    pub(super) hook: String,
    /// What the client runs for its status line, without a chain.
    pub(super) status: String,
    /// Whether the hook also runs before every tool call.
    pub(super) tool_hook: bool,
}

/// The command lines for `exe`, quoted for the shell the client runs them
/// in: a POSIX shell, and `cmd.exe` on Windows, where which shell the client
/// uses has not been measured. The platform is passed in so that a test on any
/// system can check both.
///
/// With `tool_hook` the hook also runs before every tool call, which only
/// `on_mismatch = "handover"` asks for.
pub(super) fn commands(exe: &Path, windows: bool, tool_hook: bool) -> Result<Commands> {
    let shell = platform_shell(windows);
    let program = install::quote_program(exe, shell)?;
    Ok(Commands {
        hook: install::hook_command(exe, shell, ClientKind::ClaudeCode, None)?,
        status: format!("{program} statusline"),
        tool_hook,
    })
}

/// Whether the configuration needs a hook before every tool call. Only
/// `handover` does: Claude Code can refuse a prompt itself, so `block` needs
/// no tool hook, while `handover` lets the prompt through and refuses the
/// tool calls.
fn wants_tool_hook(settings: &Settings) -> bool {
    settings.on_mismatch == OnMismatch::Handover
}

/// The distinct directories of the configured Claude Code pots, in the order
/// of the configuration, or the default directory when there is no such pot.
/// Two spellings of one directory are one.
pub(super) fn settings_dirs(config: &Config, home: &Path, windows: bool) -> Vec<PathBuf> {
    pot_dirs(config, ClientKind::ClaudeCode, DEFAULT_HOME, home, windows)
}

/// The text a settings file should have: with our entries when `ours` holds
/// the commands, without them when it is `None`. `before` is what the file
/// holds now.
///
/// A file whose settings are already what they should be keeps its text to
/// the byte, whatever its layout. Any other is written again in the
/// [`Form`] it has: its own indentation, its own line ends, a final newline
/// only where it had one, and the key order it had. The lines of others in
/// a file that was pretty JSON therefore stay what they were, which keeps a
/// preview from showing them as changed. A file that is not there yet gets
/// two spaces and a final newline.
fn planned_content(path: &Path, before: Option<&str>, ours: Option<&Commands>) -> Result<String> {
    let original = match before {
        Some(text) => parse_settings(path, text)?,
        None => Map::new(),
    };
    let mut settings = original.clone();
    match ours {
        Some(commands) => {
            put_hooks(&mut settings, &commands.hook, commands.tool_hook, path)?;
            put_status_line(&mut settings, &commands.status, path)?;
        }
        None => {
            take_hooks(&mut settings);
            take_status_line(&mut settings);
        }
    }
    match before {
        Some(text) if settings == original => Ok(text.to_string()),
        Some(text) => Form::of(text).write(&settings, path),
        None => Form::of_new_file().write(&settings, path),
    }
}

/// The plans for the settings files of every Claude Code directory; see
/// [`Client::install_plan`](crate::clients::Client::install_plan).
pub(super) fn plans(
    config: &Config,
    exe: &Path,
    home: &Path,
    remove: bool,
) -> Result<Vec<FilePlan>> {
    let windows = cfg!(windows);
    // Taking our entries out needs no command, so a program path that cannot
    // be quoted does not stand in the way of a removal.
    let ours = if remove {
        None
    } else {
        Some(commands(exe, windows, wants_tool_hook(&config.settings))?)
    };
    let mut plans = Vec::new();
    for dir in settings_dirs(config, home, windows) {
        let path = dir.join(SETTINGS_FILE);
        let before = install::read_text(&path)?;
        if remove && before.is_none() {
            continue;
        }
        plans.push(FilePlan {
            content: planned_content(&path, before.as_deref(), ours.as_ref())?,
            path,
            what: WHAT.to_string(),
            before,
            backup: true,
        });
    }
    Ok(plans)
}
