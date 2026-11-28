//! The hook payloads the adapter reads and the answers it writes.

use super::*;

#[test]
fn a_prompt_payload_becomes_a_prompt_event_with_session_and_directory() {
    let parsed = Kiro.parse_event(None, &prompt_payload()).unwrap();
    assert_eq!(parsed, event(EventKind::PromptSubmit));
}

#[test]
fn a_session_start_payload_is_a_session_start() {
    let parsed = Kiro
        .parse_event(None, &payload("SessionStart", json!({})))
        .unwrap();
    assert_eq!(parsed.kind, EventKind::SessionStart);
}

#[test]
fn an_agent_spawn_is_a_session_start() {
    let parsed = Kiro
        .parse_event(None, &payload("AgentSpawn", json!({})))
        .unwrap();
    assert_eq!(parsed.kind, EventKind::SessionStart);
}

#[test]
fn a_tool_payload_is_a_tool_use() {
    let parsed = Kiro.parse_event(None, &tool_payload()).unwrap();
    let tool = Tool {
        name: "read_file".to_string(),
        command: None,
    };
    let expected = Event {
        tool: Some(tool),
        ..event(EventKind::PreToolUse)
    };
    assert_eq!(parsed, expected);
}

#[test]
fn a_stop_payload_is_a_stop() {
    let parsed = Kiro.parse_event(None, &payload("Stop", json!({}))).unwrap();
    assert_eq!(parsed.kind, EventKind::Stop);
}

#[test]
fn a_session_end_payload_is_a_session_end() {
    let ended = payload("SessionEnd", json!({"reason": "client_disconnect"}));
    let parsed = Kiro.parse_event(None, &ended).unwrap();
    assert_eq!(parsed, event(EventKind::SessionEnd));
}

#[test]
fn an_event_name_that_is_not_listed_is_another_event() {
    let parsed = Kiro
        .parse_event(None, &payload("PostToolUse", json!({})))
        .unwrap();
    assert_eq!(parsed.kind, EventKind::Other);
}

#[test]
fn the_event_name_of_the_payload_wins_over_the_command_line() {
    let parsed = Kiro.parse_event(Some("Stop"), &prompt_payload()).unwrap();
    assert_eq!(parsed.kind, EventKind::PromptSubmit);
}

#[test]
fn the_command_line_names_the_event_when_the_payload_does_not() {
    let unnamed = json!({"session_id": SESSION, "cwd": CWD}).to_string();
    let parsed = Kiro.parse_event(Some("PreToolUse"), &unnamed).unwrap();
    assert_eq!(parsed, event(EventKind::PreToolUse));
}

#[test]
fn an_event_nobody_names_is_another_event() {
    let unnamed = json!({"session_id": SESSION, "cwd": CWD}).to_string();
    let parsed = Kiro.parse_event(None, &unnamed).unwrap();
    assert_eq!(parsed.kind, EventKind::Other);
}

#[test]
fn a_member_of_the_wrong_type_counts_as_absent() {
    let odd = json!({
        "session_id": 42,
        "cwd": {"path": CWD},
        "hook_event_name": ["UserPromptSubmit"],
    });
    let parsed = Kiro.parse_event(None, &odd.to_string()).unwrap();
    assert_eq!(
        (parsed.session_id, parsed.cwd, parsed.kind),
        (None, None, EventKind::Other)
    );
}

#[test]
fn an_empty_member_counts_as_absent() {
    let empty = json!({"session_id": "", "cwd": "", "hook_event_name": "Stop"});
    let parsed = Kiro.parse_event(None, &empty.to_string()).unwrap();
    assert_eq!((parsed.session_id, parsed.cwd), (None, None));
}

#[test]
fn a_payload_that_is_a_json_array_is_refused() {
    // Three texts in the order of the members: only the shape is wrong.
    let array = json!([SESSION, CWD, "UserPromptSubmit"]).to_string();
    let refused = Kiro.parse_event(None, &array);
    assert!(matches!(refused, Err(Error::Client(_))));
}

#[test]
fn a_payload_that_is_not_json_is_a_client_error() {
    for text in ["", "null", PROMPT, "{\"session_id\":"] {
        let refused = Kiro.parse_event(Some("Stop"), text);
        assert!(matches!(refused, Err(Error::Client(_))), "{text:?}");
    }
}

#[test]
fn the_debug_form_of_an_event_does_not_hold_the_prompt() {
    let parsed = Kiro.parse_event(None, &prompt_payload()).unwrap();
    assert!(!format!("{parsed:?}").contains(PROMPT));
}

#[test]
fn no_error_about_a_payload_quotes_the_prompt() {
    let whole = prompt_payload();
    let broken = [
        PROMPT.to_string(),
        json!([PROMPT]).to_string(),
        whole[..whole.len() - 1].to_string(),
        whole.replace("\"prompt\":", "\"prompt\" "),
        format!("{{\"session_id\":\"{PROMPT}\",\"session_id\":\"{PROMPT}\"}}"),
    ];
    for text in broken {
        let error = Kiro.parse_event(None, &text).unwrap_err();
        assert!(!error.to_string().contains(PROMPT), "{error}");
        assert!(!format!("{error:?}").contains(PROMPT), "{error:?}");
    }
}

#[test]
fn only_a_tool_call_can_be_refused() {
    let kinds = [
        EventKind::SessionStart,
        EventKind::PromptSubmit,
        EventKind::PreToolUse,
        EventKind::Stop,
        EventKind::SessionEnd,
        EventKind::Other,
    ];
    let refusable: Vec<_> = kinds
        .into_iter()
        .filter(|&kind| Kiro.can_block(kind))
        .collect();
    assert_eq!(refusable, [EventKind::PreToolUse]);
}

#[test]
fn a_decision_that_changes_nothing_is_no_output_and_exit_code_zero() {
    for kind in [EventKind::PromptSubmit, EventKind::PreToolUse] {
        let output = Kiro.render(&event(kind), &Decision::nothing());
        assert_eq!(output, HookOutput::default());
    }
}

#[test]
fn context_is_the_text_itself_on_standard_output() {
    let said = decision(None, Some("Example context"));
    let output = Kiro.render(&event(EventKind::SessionStart), &said);
    let expected = HookOutput {
        stdout: "Example context".to_string(),
        stderr: String::new(),
        exit: 0,
    };
    assert_eq!(output, expected);
}

#[test]
fn a_block_on_a_tool_call_is_exit_code_two_with_the_reason_on_standard_error() {
    let refused = decision(Some("Example reason"), None);
    let output = Kiro.render(&event(EventKind::PreToolUse), &refused);
    assert_eq!((output.exit, output.stderr.as_str()), (2, "Example reason"));
}

#[test]
fn a_block_on_a_tool_call_writes_nothing_to_standard_output() {
    let refused = decision(Some("Example reason"), Some("Example context"));
    let output = Kiro.render(&event(EventKind::PreToolUse), &refused);
    assert_eq!(output.stdout, "");
}

#[test]
fn a_block_on_a_prompt_is_written_as_context() {
    let refused = decision(Some("Example reason"), None);
    let output = Kiro.render(&event(EventKind::PromptSubmit), &refused);
    let expected = HookOutput {
        stdout: "Example reason".to_string(),
        stderr: String::new(),
        exit: 0,
    };
    assert_eq!(output, expected);
}

#[test]
fn a_block_that_cannot_be_enforced_comes_before_the_context() {
    let both = decision(Some("Example reason"), Some("Example context"));
    let output = Kiro.render(&event(EventKind::PromptSubmit), &both);
    assert_eq!(output.stdout, "Example reason\n\nExample context");
}
