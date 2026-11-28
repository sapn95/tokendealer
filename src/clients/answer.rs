//! Writing what a hook says back to the client.

use serde_json::Value;

use crate::clients::{Decision, HookOutput};

/// What a decision has to say to the assistant in words: the reason of a
/// block first, because it is the instruction, then the context, `separator`
/// apart. `None` when it has neither.
pub(super) fn spoken(decision: &Decision, separator: &str) -> Option<String> {
    let parts = [decision.block.as_deref(), decision.context.as_deref()];
    let parts: Vec<&str> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(separator))
}

/// The output of a hook that answers with one JSON object, or with nothing:
/// exit code 0 either way.
pub(super) fn json_output(answer: Option<Value>) -> HookOutput {
    HookOutput {
        stdout: answer.map(|answer| answer.to_string()).unwrap_or_default(),
        stderr: String::new(),
        exit: 0,
    }
}
