//! The hooks of Kiro: reading what it sends and writing what it expects back.

use std::path::PathBuf;

use serde::Deserialize;

use crate::clients::answer::spoken;
use crate::clients::payload::{command_or_absent, read_object, text_or_absent, tool_of};
use crate::clients::{ClientKind, Decision, Event, EventKind, HookOutput};
use crate::error::Result;

/// The message of the error for a payload that cannot be read.
const UNREADABLE: &str = "kiro sent a hook payload that is not a JSON object";

/// What a hook payload says that tokendealer uses. Every other member, the
/// prompt first of all, and every member of the tool input but `command`, is
/// skipped by the parser unread.
#[derive(Deserialize)]
struct Payload {
    /// The client's id for the session.
    #[serde(default, deserialize_with = "text_or_absent")]
    session_id: Option<String>,
    /// The directory the session works in.
    #[serde(default, deserialize_with = "text_or_absent")]
    cwd: Option<String>,
    /// The name of the event.
    #[serde(default, deserialize_with = "text_or_absent")]
    hook_event_name: Option<String>,
    /// The tool a `PreToolUse` event is about.
    #[serde(default, deserialize_with = "text_or_absent")]
    tool_name: Option<String>,
    /// The command line of that tool, when its input has one as text.
    #[serde(default, rename = "tool_input", deserialize_with = "command_or_absent")]
    command: Option<String>,
}

/// Turn a hook payload into an event. The event is named by
/// `hook_event_name`; `event_arg` is only used when the payload has none.
pub(super) fn parse_event(event_arg: Option<&str>, payload: &str) -> Result<Event> {
    let payload: Payload = read_object(payload, UNREADABLE)?;
    let name = payload.hook_event_name.as_deref().or(event_arg);
    Ok(Event {
        client: ClientKind::Kiro,
        kind: name.map_or(EventKind::Other, event_kind),
        session_id: payload.session_id,
        cwd: payload.cwd.map(PathBuf::from),
        tool: tool_of(payload.tool_name, payload.command),
        override_asked: false,
        tool_use_id: None,
    })
}

/// What an event name of the client means here. `AgentSpawn` is a session
/// start as well; a name that is not listed is never acted on.
fn event_kind(name: &str) -> EventKind {
    match name {
        "SessionStart" | "AgentSpawn" => EventKind::SessionStart,
        "UserPromptSubmit" => EventKind::PromptSubmit,
        "PreToolUse" => EventKind::PreToolUse,
        "Stop" => EventKind::Stop,
        "SessionEnd" => EventKind::SessionEnd,
        _ => EventKind::Other,
    }
}

/// Write a decision the way the client reads hook results.
///
/// A block on a tool call is exit code 2 with the reason on standard error
/// and nothing on standard output. Anything else is context: the text itself
/// on standard output with exit code 0. A block on any other event cannot be
/// enforced, so it is written as context too, in front of the context given
/// with it, a blank line apart.
pub(super) fn render(event: &Event, decision: &Decision) -> HookOutput {
    match &decision.block {
        Some(reason) if event.kind == EventKind::PreToolUse => HookOutput {
            stdout: String::new(),
            stderr: reason.clone(),
            exit: 2,
        },
        _ => HookOutput {
            stdout: spoken(decision, "\n\n").unwrap_or_default(),
            ..HookOutput::default()
        },
    }
}
