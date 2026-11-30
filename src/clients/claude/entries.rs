//! Our entries in a settings file: the hook commands and the status line.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::hooks::{
    POST_TOOL_USE, POST_TOOL_USE_FAILURE, PRE_TOOL_USE, PROMPT_SUBMIT, SESSION_START,
};
use crate::error::{Error, Result};
use crate::install;

/// The events `install` always hooks into, the tool event included. Whether
/// a tool call is refused is decided when the hook runs, from the settings
/// that hold for the session's directory, which a project file may have
/// tightened; so the hook is written whatever the global settings say. A
/// tool hook that has nothing to refuse answers nothing and writes nothing.
const HOOK_EVENTS: [&str; 3] = [SESSION_START, PROMPT_SUBMIT, PRE_TOOL_USE];

/// The events after a tool call, hooked only while
/// `settings.override_by_asking` is on: their end tells that the user let a
/// call run that a hook had put to them. Only the global settings can turn
/// asking on, so `install` can tell whether they are needed, and without
/// them no process starts after every tool call.
const AFTER_TOOL_EVENTS: [&str; 2] = [POST_TOOL_USE, POST_TOOL_USE_FAILURE];

/// Seconds the client waits for one of our hooks.
const HOOK_TIMEOUT_SECS: u64 = 5;

/// The key of the hooks in the settings file.
const HOOKS: &str = "hooks";

/// The key of the status line in the settings file.
const STATUS_LINE: &str = "statusLine";

/// The `type` of a status line that runs a command, the only one `install`
/// can chain and give back.
const COMMAND_TYPE: &str = "command";

/// The flag that carries a replaced status line command, encoded with
/// [`install::b64_encode`], along to `tokendealer statusline`.
const CHAIN_FLAG: &str = "--chain-b64";

/// The error for a member of a settings file that has another type than the
/// client gives it. Our entries cannot be added to it without replacing what
/// is there, so the file is left alone.
fn wrong_shape(path: &Path, member: &str) -> Error {
    Error::Config(format!(
        "`{member}` in {} has an unexpected type, so the file is left as it is",
        path.display()
    ))
}

/// Put our entry into the list of every event in [`HOOK_EVENTS`], and with
/// `after_tools` of [`AFTER_TOOL_EVENTS`], replacing an earlier one of ours.
/// Without `after_tools` an entry of ours for those events is taken out.
/// Lists of other events and entries of other tools stay as they are.
pub(super) fn put_hooks(
    settings: &mut Map<String, Value>,
    command: &str,
    after_tools: bool,
    path: &Path,
) -> Result<()> {
    let hooks = settings
        .entry(HOOKS)
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(hooks) = hooks.as_object_mut() else {
        return Err(wrong_shape(path, HOOKS));
    };
    for event in HOOK_EVENTS {
        let entries = hooks
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()));
        let Some(entries) = entries.as_array_mut() else {
            return Err(wrong_shape(path, &format!("{HOOKS}.{event}")));
        };
        replace_ours(entries, Some(hook_entry(command)));
    }
    for event in AFTER_TOOL_EVENTS {
        if after_tools {
            let entries = hooks
                .entry(event)
                .or_insert_with(|| Value::Array(Vec::new()));
            let Some(entries) = entries.as_array_mut() else {
                return Err(wrong_shape(path, &format!("{HOOKS}.{event}")));
            };
            replace_ours(entries, Some(hook_entry(command)));
        } else if hooks.get_mut(event).is_some_and(emptied_of_ours) {
            hooks.shift_remove(event);
        }
    }
    Ok(())
}

/// The entry that makes the client run `command` for an event.
fn hook_entry(command: &str) -> Value {
    json!({
        "hooks": [{
            "type": COMMAND_TYPE,
            "command": command,
            "timeout": HOOK_TIMEOUT_SECS,
        }]
    })
}

/// Take our commands out of the entries of one event and, when `new` is
/// given, put that entry in: where the first entry of ours stood, or at the
/// end when there was none. Doing both in one pass is what makes a second
/// `install` leave the list as the first one wrote it.
fn replace_ours(entries: &mut Vec<Value>, mut new: Option<Value>) {
    let mut kept = Vec::with_capacity(entries.len() + 1);
    for mut entry in entries.drain(..) {
        if !strip_ours(&mut entry) {
            kept.push(entry);
        } else {
            // Only the first entry of ours gets a successor; a second one
            // just goes.
            kept.extend(new.take());
        }
    }
    kept.extend(new);
    *entries = kept;
}

/// Take our commands out of one hook entry. True when the entry held
/// commands and all of them were ours, so that the entry itself has to go.
/// An entry that also runs somebody else's command keeps that command.
fn strip_ours(entry: &mut Value) -> bool {
    let Some(commands) = entry.get_mut(HOOKS).and_then(Value::as_array_mut) else {
        return false;
    };
    let had = commands.len();
    commands.retain(|hook| !command_of(hook).is_some_and(install::is_ours));
    had > 0 && commands.is_empty()
}

/// The command line of a hook or of a status line, when it has one.
fn command_of(holder: &Value) -> Option<&str> {
    holder.get("command")?.as_str()
}

/// Take our commands out of every event. A list that this leaves empty is
/// removed, and so is the `hooks` object when that leaves it empty; what was
/// empty before is not ours to tidy up.
pub(super) fn take_hooks(settings: &mut Map<String, Value>) {
    let Some(hooks) = settings.get_mut(HOOKS).and_then(Value::as_object_mut) else {
        return;
    };
    let had = hooks.len();
    hooks.retain(|_, entries| !emptied_of_ours(entries));
    if had > 0 && hooks.is_empty() {
        settings.shift_remove(HOOKS);
    }
}

/// Take our commands out of the list of one event. True when the list held
/// entries and none is left.
fn emptied_of_ours(entries: &mut Value) -> bool {
    let Some(entries) = entries.as_array_mut() else {
        return false;
    };
    let had = entries.len();
    replace_ours(entries, None);
    had > 0 && entries.is_empty()
}

/// The error for a status line whose `type` is not `command`. Ours would
/// take its place, and since it has no command to chain, removing ours could
/// not bring it back. So the file is left alone, and nothing of the entry is
/// quoted.
fn not_a_command(path: &Path) -> Error {
    Error::Config(format!(
        "`{STATUS_LINE}` in {} is not of the type `{COMMAND_TYPE}` and would be lost, so the \
         file is left as it is",
        path.display()
    ))
}

/// Make `command` the status line and keep the other keys of the entry, such
/// as `padding`. The command that was there is not lost: `command` gets it
/// as a chain, and `tokendealer statusline` runs it first. An entry that
/// says it is of another type than `command` is refused; one that names no
/// type becomes a command.
pub(super) fn put_status_line(
    settings: &mut Map<String, Value>,
    command: &str,
    path: &Path,
) -> Result<()> {
    let line = settings
        .entry(STATUS_LINE)
        .or_insert_with(|| Value::Object(Map::new()));
    let chain = command_of(line).and_then(chain_for);
    let Some(line) = line.as_object_mut() else {
        return Err(wrong_shape(path, STATUS_LINE));
    };
    let is_command = |kind: &Value| kind.as_str() == Some(COMMAND_TYPE);
    if !line.get("type").is_none_or(is_command) {
        return Err(not_a_command(path));
    }
    let command = match chain {
        Some(chain) => format!("{command} {CHAIN_FLAG} {chain}"),
        None => command.to_string(),
    };
    line.insert("type".to_string(), Value::from(COMMAND_TYPE));
    line.insert("command".to_string(), Value::from(command));
    Ok(())
}

/// The chain a new status line command carries for the command it replaces:
/// the chain that one has when it is ours, and the command itself, encoded,
/// when it is somebody else's. `None` when there is nothing to carry.
fn chain_for(old: &str) -> Option<String> {
    if install::is_ours(old) {
        return carried_chain(old).map(str::to_string);
    }
    (!old.trim().is_empty()).then(|| install::b64_encode(old))
}

/// The encoded chain in a status line command of ours: the word after
/// [`CHAIN_FLAG`].
fn carried_chain(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    words.find(|word| *word == CHAIN_FLAG)?;
    words.next()
}

/// Give the status line back. The chained command returns when ours carries
/// one that can be decoded. When it carries none, or one that cannot be
/// decoded, there is no command to give back: `command` and `type`, which
/// `install` wrote, go and the other keys of the entry stay; an entry that
/// this leaves empty goes whole. A status line that is not ours stays as it
/// is.
///
/// What the file cannot tell is not brought back: an entry that was `{}`
/// before, and one that had a `type` and no command, come out without them.
pub(super) fn take_status_line(settings: &mut Map<String, Value>) {
    let Some(line) = settings.get_mut(STATUS_LINE).and_then(Value::as_object_mut) else {
        return;
    };
    let Some(command) = line.get("command").and_then(Value::as_str) else {
        return;
    };
    if !install::is_ours(command) {
        return;
    }
    match carried_chain(command).and_then(install::b64_decode) {
        Some(chained) => {
            line.insert("command".to_string(), Value::from(chained));
        }
        None => {
            line.shift_remove("command");
            line.shift_remove("type");
            if line.is_empty() {
                settings.shift_remove(STATUS_LINE);
            }
        }
    }
}
