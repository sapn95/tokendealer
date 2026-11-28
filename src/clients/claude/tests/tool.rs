//! The tool of a tool-use event.

use super::*;

/// A `PreToolUse` payload for a tool with this input.
fn tool_payload(name: Value, input: Value) -> String {
    let mut payload: Value = serde_json::from_str(&payload_named("PreToolUse")).unwrap();
    payload["tool_name"] = name;
    payload["tool_input"] = input;
    payload.to_string()
}

#[test]
fn a_shell_call_carries_the_tool_and_its_command() {
    let payload = tool_payload(json!("Bash"), json!({"command": "ls -la", "timeout": 5}));
    let tool = Claude.parse_event(None, &payload).unwrap().tool;
    let expected = Tool {
        name: "Bash".to_string(),
        command: Some("ls -la".to_string()),
    };
    assert_eq!(tool, Some(expected));
}

#[test]
fn a_call_whose_input_has_no_command_carries_the_name_alone() {
    let payload = tool_payload(json!("Read"), json!({"file_path": "/home/example-user/a"}));
    let tool = Claude.parse_event(None, &payload).unwrap().tool.unwrap();
    assert_eq!((tool.name.as_str(), tool.command), ("Read", None));
}

#[test]
fn a_command_or_input_of_another_type_counts_as_absent() {
    let inputs = [
        json!({"command": 7}),
        json!({"command": ["ls"]}),
        json!({"command": null}),
        json!({"command": ""}),
        json!("ls"),
        json!(["ls"]),
        json!(null),
        json!(7),
    ];
    for input in inputs {
        let payload = tool_payload(json!("Bash"), input.clone());
        let tool = Claude.parse_event(None, &payload).unwrap().tool.unwrap();
        assert_eq!(tool.command, None, "{input}");
    }
}

#[test]
fn a_command_without_a_tool_name_still_makes_a_tool() {
    let payload = tool_payload(json!(null), json!({"command": "ls"}));
    let tool = Claude.parse_event(None, &payload).unwrap().tool.unwrap();
    let seen = (tool.name.as_str(), tool.command.as_deref());
    assert_eq!(seen, ("", Some("ls")));
}

#[test]
fn an_event_without_tool_members_has_no_tool() {
    let parsed = Claude.parse_event(None, &prompt_payload().to_string());
    assert_eq!(parsed.unwrap().tool, None);
}

#[test]
fn the_other_members_of_a_tool_input_are_skipped() {
    let input = json!({"file_path": "/a", "content": PROMPT, "nested": {"command": "ls"}});
    let payload = tool_payload(json!("Write"), input);
    let tool = Claude.parse_event(None, &payload).unwrap().tool.unwrap();
    assert_eq!(tool.command, None);
}

#[test]
fn a_debug_print_of_an_event_shows_no_command() {
    let payload = tool_payload(json!("Bash"), json!({"command": PROMPT}));
    let event = Claude.parse_event(None, &payload).unwrap();
    let shown = format!("{event:?}");
    assert!(!shown.contains(PROMPT), "{shown}");
    assert!(shown.contains("has_command: true"), "{shown}");
}
