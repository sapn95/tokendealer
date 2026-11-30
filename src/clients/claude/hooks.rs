//! The hooks of Claude Code: reading what it sends and writing what it expects
//! back.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::clients::answer::{json_output, spoken};
use crate::clients::payload::{command_or_absent, read_object, text_or_absent, tool_of};
use crate::clients::{ClientKind, Decision, Event, EventKind, HookOutput};
use crate::error::Result;

/// The client's name for the start of a session.
pub(super) const SESSION_START: &str = "SessionStart";

/// The client's name for a prompt the user sent.
pub(super) const PROMPT_SUBMIT: &str = "UserPromptSubmit";

/// The client's name for a tool call that is about to happen.
pub(super) const PRE_TOOL_USE: &str = "PreToolUse";

/// The client's name for a tool call that ran and succeeded.
pub(super) const POST_TOOL_USE: &str = "PostToolUse";

/// The client's name for a tool call that ran and failed.
pub(super) const POST_TOOL_USE_FAILURE: &str = "PostToolUseFailure";

/// The message of the error for a payload that cannot be read.
const UNREADABLE: &str = "the hook payload of Claude Code is not a JSON object";

/// What a hook payload says that tokendealer uses. Only these members are
/// read. The parser steps over every other one, the prompt first of all,
/// without keeping it.
#[derive(Deserialize)]
struct HookPayload {
    /// The client's id for the session.
    #[serde(default, deserialize_with = "text_or_absent")]
    session_id: Option<String>,
    /// The directory the session works in.
    #[serde(default, deserialize_with = "text_or_absent")]
    cwd: Option<String>,
    /// The client's name for what happened.
    #[serde(default, deserialize_with = "text_or_absent")]
    hook_event_name: Option<String>,
    /// The tool a `PreToolUse` event is about.
    #[serde(default, deserialize_with = "text_or_absent")]
    tool_name: Option<String>,
    /// The command line of that tool, when its input has one as text.
    #[serde(default, rename = "tool_input", deserialize_with = "command_or_absent")]
    command: Option<String>,
    /// The client's id for the tool call of a tool event.
    #[serde(default, deserialize_with = "text_or_absent")]
    tool_use_id: Option<String>,
}

/// Turn a hook payload into an event. The event is named by
/// `hook_event_name` in the payload; `event_arg` is only used when the payload
/// has none.
pub(super) fn parse_event(event_arg: Option<&str>, payload: &str) -> Result<Event> {
    let payload: HookPayload = read_object(payload, UNREADABLE)?;
    let name = payload.hook_event_name.as_deref().or(event_arg);
    Ok(Event {
        client: ClientKind::ClaudeCode,
        kind: name.map_or(EventKind::Other, event_kind),
        session_id: payload.session_id,
        cwd: payload.cwd.map(PathBuf::from),
        tool: tool_of(payload.tool_name, payload.command),
        override_asked: false,
        tool_use_id: payload.tool_use_id,
    })
}

/// What the client's name for an event means to tokendealer.
fn event_kind(name: &str) -> EventKind {
    match name {
        SESSION_START => EventKind::SessionStart,
        PROMPT_SUBMIT => EventKind::PromptSubmit,
        PRE_TOOL_USE => EventKind::PreToolUse,
        POST_TOOL_USE | POST_TOOL_USE_FAILURE => EventKind::PostToolUse,
        "Stop" => EventKind::Stop,
        "SessionEnd" => EventKind::SessionEnd,
        _ => EventKind::Other,
    }
}

/// Write a decision the way the client reads hook results: always exit code
/// 0, and either nothing or one JSON object on standard output.
pub(super) fn render(event: &Event, decision: &Decision) -> HookOutput {
    let answer = match event.kind {
        EventKind::SessionStart => start_answer(decision),
        EventKind::PromptSubmit => prompt_answer(decision),
        EventKind::PreToolUse => tool_answer(decision),
        EventKind::PostToolUse | EventKind::Stop | EventKind::SessionEnd | EventKind::Other => None,
    };
    json_output(answer)
}

/// The answer that adds `text` to what the assistant knows, for the events
/// that take context.
fn context_answer(event_name: &str, text: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": event_name,
            "additionalContext": text,
        }
    })
}

/// The answer to a prompt. A refusal wins over context given with it: a
/// prompt that does not go through has no use for context.
fn prompt_answer(decision: &Decision) -> Option<Value> {
    match (&decision.block, &decision.context) {
        (Some(reason), _) => Some(json!({ "decision": "block", "reason": reason })),
        (None, Some(text)) => Some(context_answer(PROMPT_SUBMIT, text)),
        (None, None) => None,
    }
}

/// The answer to a tool call: a refusal, a question to the user, or
/// nothing. Context is dropped here, because a tool hook of this client is
/// only asked for a permission. A question is shown to the user in the
/// client's permission prompt, in every permission mode that prompts; where
/// nobody can answer, as in `claude -p`, the client refuses the call.
fn tool_answer(decision: &Decision) -> Option<Value> {
    let reason = decision.block.as_ref()?;
    let verdict = if decision.ask { "ask" } else { "deny" };
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": PRE_TOOL_USE,
            "permissionDecision": verdict,
            "permissionDecisionReason": reason,
        }
    }))
}

/// The answer to a session start, which cannot be refused: the reason of a
/// block is said as context, in front of any context given with it.
fn start_answer(decision: &Decision) -> Option<Value> {
    let text = spoken(decision, "\n")?;
    Some(context_answer(SESSION_START, &text))
}
