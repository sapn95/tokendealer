//! The hooks of Copilot CLI: reading what it sends and writing what it expects
//! back.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::json;

use crate::clients::answer::{json_output, spoken};
use crate::clients::payload::{command_or_absent, read_object, text_or_absent, tool_of};
use crate::clients::{ClientKind, Decision, Event, EventKind, HookOutput};
use crate::error::Result;

/// The client's name for a prompt the user sent.
pub(super) const PROMPT_SUBMITTED: &str = "userPromptSubmitted";

/// The client's name for a tool call that is about to happen.
pub(super) const PRE_TOOL_USE: &str = "preToolUse";

/// The client's event names and what each one means here. The hook file names
/// the event on the command line, and [`parse_event`] reads it back through
/// this table.
const EVENTS: [(&str, EventKind); 5] = [
    ("sessionStart", EventKind::SessionStart),
    (PROMPT_SUBMITTED, EventKind::PromptSubmit),
    (PRE_TOOL_USE, EventKind::PreToolUse),
    ("agentStop", EventKind::Stop),
    ("sessionEnd", EventKind::SessionEnd),
];

/// The message of the error for a payload that cannot be read. It says nothing
/// about the payload itself, which holds the user's prompt.
const UNREADABLE: &str = "the hook payload of copilot is not a JSON object";

/// What is read of a hook payload: the session and its directory, and of a
/// tool call the tool's name and the `command` among its arguments. The
/// prompt and the first prompt of a session are not declared, so they are
/// skipped without ever becoming a value.
#[derive(Deserialize)]
struct Payload {
    /// The client's id for the session.
    #[serde(default, rename = "sessionId", deserialize_with = "text_or_absent")]
    session_id: Option<String>,
    /// The directory the session works in.
    #[serde(default, deserialize_with = "text_or_absent")]
    cwd: Option<String>,
    /// The tool a `preToolUse` event is about.
    #[serde(default, rename = "toolName", deserialize_with = "text_or_absent")]
    tool_name: Option<String>,
    /// The command line of that tool, when its arguments have one as text.
    #[serde(default, rename = "toolArgs", deserialize_with = "command_in_args")]
    command: Option<String>,
}

/// Read `toolArgs`. The client documents them as a string that holds a JSON
/// object, and that is read as a tool input; an object is read the same way,
/// in case a version sends one. Anything else, and text that is no JSON
/// object, gives none.
fn command_in_args<'de, D>(deserializer: D) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    /// The arguments as a payload carries them.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Args {
        /// Text: the JSON of the arguments.
        Text(String),
        /// An object, or anything else.
        Input(#[serde(deserialize_with = "command_or_absent")] Option<String>),
    }
    Ok(match Args::deserialize(deserializer)? {
        Args::Text(text) => {
            let mut inner = serde_json::Deserializer::from_str(&text);
            let command = command_or_absent(&mut inner).ok().flatten();
            // Text that goes on after the object is not what the client
            // would run.
            command.filter(|_| inner.end().is_ok())
        }
        Args::Input(command) => command,
    })
}

/// Turn a hook payload into an event. The payload does not name its event,
/// so `event_arg`, which the hook command line carries, does.
pub(super) fn parse_event(event_arg: Option<&str>, payload: &str) -> Result<Event> {
    let payload: Payload = read_object(payload, UNREADABLE)?;
    Ok(Event {
        client: ClientKind::Copilot,
        kind: event_kind(event_arg),
        session_id: payload.session_id,
        cwd: payload.cwd.map(PathBuf::from),
        tool: tool_of(payload.tool_name, payload.command),
    })
}

/// The kind of event a hook command line names. A name the table does not
/// have, and no name at all, is an event nothing acts on.
fn event_kind(event_arg: Option<&str>) -> EventKind {
    let named = |name: &str| {
        let known = EVENTS
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name));
        known.map(|(_, kind)| *kind)
    };
    event_arg.and_then(named).unwrap_or(EventKind::Other)
}

/// Write a decision the way the client reads hook results: always exit code
/// 0 and, when there is something to say, one JSON object on standard output.
pub(super) fn render(event: &Event, decision: &Decision) -> HookOutput {
    let answer = match (event.kind, &decision.block) {
        (EventKind::PreToolUse, Some(reason)) => Some(json!({
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        })),
        (EventKind::PreToolUse, None) => None,
        _ => spoken(decision, "\n").map(|text| json!({ "additionalContext": text })),
    };
    json_output(answer)
}
