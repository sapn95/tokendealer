//! The tool of a tool-use event.

use super::*;

/// A command no fixture holds.
const COMMAND: &str = "example-command --secret";

/// The tool of a `PreToolUse` payload with this input.
fn tool_with_input(input: serde_json::Value) -> Option<Tool> {
    let call = json!({"tool_name": "execute_bash", "tool_input": input});
    Kiro.parse_event(None, &payload("PreToolUse", call))
        .unwrap()
        .tool
}

#[test]
fn a_shell_call_carries_the_tool_and_its_command() {
    let tool = tool_with_input(json!({"command": "ls -la"}));
    let expected = Tool {
        name: "execute_bash".to_string(),
        command: Some("ls -la".to_string()),
    };
    assert_eq!(tool, Some(expected));
}

#[test]
fn a_command_or_input_of_another_type_counts_as_absent() {
    let inputs = [
        json!({"command": 7}),
        json!({"path": "/a"}),
        json!("ls"),
        json!(["ls"]),
        json!(null),
    ];
    for input in inputs {
        let tool = tool_with_input(input.clone()).unwrap();
        assert_eq!(tool.command, None, "{input}");
    }
}

#[test]
fn an_event_without_tool_members_has_no_tool() {
    let parsed = Kiro.parse_event(None, &prompt_payload()).unwrap();
    assert_eq!(parsed.tool, None);
}

#[test]
fn a_debug_print_of_an_event_shows_no_command() {
    let tool = tool_with_input(json!({"command": COMMAND}));
    assert!(!format!("{tool:?}").contains(COMMAND));
}
