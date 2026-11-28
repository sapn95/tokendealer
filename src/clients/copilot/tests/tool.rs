//! The tool of a tool-use event.

use super::*;

/// A `preToolUse` payload with these arguments, as JSON text of its own.
fn tool_payload(args: &str) -> String {
    format!(
        r#"{{"sessionId":"{SESSION}","cwd":"/home/example-user/src/example","toolName":"bash","toolArgs":{args}}}"#
    )
}

/// The tool of a `preToolUse` payload with these arguments.
fn tool_of(args: &str) -> Tool {
    let payload = tool_payload(args);
    Copilot
        .parse_event(Some("preToolUse"), &payload)
        .unwrap()
        .tool
        .unwrap()
}

#[test]
fn arguments_as_a_json_string_carry_the_command() {
    // How the client documents them: a string that holds a JSON object.
    let tool = tool_of(r#""{\"command\":\"ls -la\",\"description\":\"List\"}""#);
    let expected = Tool {
        name: "bash".to_string(),
        command: Some("ls -la".to_string()),
    };
    assert_eq!(tool, expected);
}

#[test]
fn arguments_as_an_object_carry_the_command_too() {
    let tool = tool_of(r#"{"command":"ls -la"}"#);
    assert_eq!(tool.command.as_deref(), Some("ls -la"));
}

#[test]
fn arguments_that_hold_no_command_carry_the_name_alone() {
    for args in [
        r#""{\"path\":\"/a\"}""#,
        r#"{"path":"/a"}"#,
        r#""not json""#,
        r#""[1]""#,
        r#""""#,
        r#""{\"command\":7}""#,
        r#""{\"command\":\"ls\"} and more""#,
        r#"[1,{"command":"ls"}]"#,
        "null",
        "7",
    ] {
        assert_eq!(tool_of(args).command, None, "{args}");
    }
}

#[test]
fn an_event_without_tool_members_has_no_tool() {
    let event = Copilot.parse_event(Some("sessionStart"), &prompt_payload());
    assert_eq!(event.unwrap().tool, None);
}

#[test]
fn a_debug_print_of_an_event_shows_no_command() {
    let payload = tool_payload(r#"{"command":"example-command --secret"}"#);
    let event = Copilot.parse_event(Some("preToolUse"), &payload).unwrap();
    assert!(!format!("{event:?}").contains("example-command"));
}

#[test]
fn members_that_are_not_needed_do_not_change_what_is_read() {
    // Arguments of an edit tool carry file contents next to anything else;
    // only the command is looked at, whichever way they arrive.
    let big = r#""content":{"lines":["a","b",{"c":[1,2,3]}],"n":null},"flag":true"#;
    let object = format!("{{{big},\"command\":\"ls\",\"last\":[[]]}}");
    let as_text = serde_json::to_string(&object).unwrap();
    for args in [object.as_str(), as_text.as_str()] {
        assert_eq!(tool_of(args).command.as_deref(), Some("ls"), "{args}");
    }
}
