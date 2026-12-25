//! The hook payloads the adapter reads and the answers it writes.

use super::*;

#[test]
fn a_payload_gives_its_session_and_its_directory() {
    let event = Copilot
        .parse_event(Some("sessionStart"), &session_start_payload())
        .unwrap();
    assert_eq!(event, self::event(EventKind::SessionStart));
}

#[test]
fn the_event_is_the_one_the_command_line_names() {
    let named = [
        ("sessionStart", EventKind::SessionStart),
        ("userPromptSubmitted", EventKind::PromptSubmit),
        ("preToolUse", EventKind::PreToolUse),
        ("agentStop", EventKind::Stop),
        ("sessionEnd", EventKind::SessionEnd),
    ];
    for (name, kind) in named {
        let event = Copilot.parse_event(Some(name), &prompt_payload()).unwrap();
        assert_eq!(event.kind, kind, "{name}");
    }
}

#[test]
fn an_event_name_is_matched_without_regard_to_ascii_case() {
    let event = Copilot
        .parse_event(Some("USERpromptSUBMITTED"), &prompt_payload())
        .unwrap();
    assert_eq!(event.kind, EventKind::PromptSubmit);
}

#[test]
fn an_event_name_the_client_does_not_have_is_another_event() {
    let event = Copilot
        .parse_event(Some("postToolUse"), &prompt_payload())
        .unwrap();
    assert_eq!(event.kind, EventKind::Other);
}

#[test]
fn a_missing_event_name_is_another_event() {
    let event = Copilot.parse_event(None, &prompt_payload()).unwrap();
    assert_eq!(event.kind, EventKind::Other);
}

#[test]
fn the_event_holds_nothing_of_the_prompt() {
    for payload in [session_start_payload(), prompt_payload()] {
        let event = Copilot.parse_event(Some("sessionStart"), &payload).unwrap();
        assert!(!format!("{event:?}").contains(PROMPT));
    }
}

#[test]
fn a_prompt_and_tool_arguments_of_any_shape_are_skipped() {
    let payload = format!(
        r#"{{"sessionId":"{SESSION}","prompt":{{"parts":["{PROMPT}"]}},"toolName":"shell","toolArgs":[1,{{"command":"ls"}}]}}"#
    );
    let event = Copilot.parse_event(Some("preToolUse"), &payload).unwrap();
    assert_eq!(event.session_id.as_deref(), Some(SESSION));
}

#[test]
fn a_member_of_the_wrong_type_counts_as_absent() {
    let payload = r#"{"sessionId":42,"cwd":["/home/example-user"]}"#;
    let event = Copilot.parse_event(Some("sessionStart"), payload).unwrap();
    assert_eq!((event.session_id, event.cwd), (None, None));
}

#[test]
fn an_empty_session_id_or_directory_counts_as_absent() {
    let payload = r#"{"sessionId":"","cwd":""}"#;
    let event = Copilot.parse_event(Some("sessionStart"), payload).unwrap();
    assert_eq!((event.session_id, event.cwd), (None, None));
}

#[test]
fn a_payload_without_session_and_directory_is_still_an_event() {
    let event = Copilot.parse_event(Some("sessionEnd"), "{}").unwrap();
    assert_eq!(
        (event.kind, event.session_id, event.cwd),
        (EventKind::SessionEnd, None, None)
    );
}

#[test]
fn a_payload_that_is_an_array_is_a_client_error() {
    // Two texts in a row are exactly what the two members would be read
    // from, were an array taken for an object.
    let payload = format!(r#"["{SESSION}","/home/example-user/src/example"]"#);
    let error = Copilot
        .parse_event(Some("sessionStart"), &payload)
        .unwrap_err();
    assert!(matches!(error, Error::Client(_)));
}

#[test]
fn a_payload_that_is_not_json_is_a_client_error() {
    let error = Copilot
        .parse_event(Some("sessionStart"), "{ not json")
        .unwrap_err();
    assert!(matches!(error, Error::Client(_)));
}

#[test]
fn an_error_never_quotes_the_payload() {
    // The first is cut off inside the prompt, the second is not an object,
    // the third has the prompt where serde would name what it found.
    let broken = [
        format!(r#"{{"sessionId":"{SESSION}","prompt":"{PROMPT}"#),
        format!(r#"["{PROMPT}"]"#),
        format!(r#"{{"sessionId":"{SESSION}"}} {PROMPT}"#),
    ];
    for payload in broken {
        let error = Copilot
            .parse_event(Some("userPromptSubmitted"), &payload)
            .unwrap_err();
        let said = format!("{error} {error:?}");
        assert!(!said.contains(PROMPT), "{said}");
        assert!(!said.contains(SESSION), "{said}");
    }
}

#[test]
fn only_a_tool_call_can_be_refused() {
    let all = [
        EventKind::SessionStart,
        EventKind::PromptSubmit,
        EventKind::PreToolUse,
        EventKind::Stop,
        EventKind::SessionEnd,
        EventKind::Other,
    ];
    let refusable: Vec<EventKind> = all
        .into_iter()
        .filter(|kind| Copilot.can_block(*kind))
        .collect();
    assert_eq!(refusable, [EventKind::PreToolUse]);
}

#[test]
fn only_what_is_said_on_a_prompt_reaches_the_assistant() {
    let all = [
        EventKind::SessionStart,
        EventKind::PromptSubmit,
        EventKind::PreToolUse,
        EventKind::Stop,
        EventKind::SessionEnd,
        EventKind::Other,
    ];
    let taking: Vec<EventKind> = all
        .into_iter()
        .filter(|kind| Copilot.takes_context(*kind))
        .collect();
    assert_eq!(taking, [EventKind::PromptSubmit]);
}

#[test]
fn a_decision_that_changes_nothing_is_empty_output_and_exit_code_zero() {
    let output = Copilot.render(&event(EventKind::PromptSubmit), &Decision::nothing());
    assert_eq!(output, HookOutput::default());
}

#[test]
fn context_on_session_start_and_on_a_prompt_is_additional_context() {
    for kind in [EventKind::SessionStart, EventKind::PromptSubmit] {
        let output = Copilot.render(&event(kind), &context("Example context"));
        assert_eq!(output.stdout, r#"{"additionalContext":"Example context"}"#);
    }
}

#[test]
fn a_block_on_a_tool_call_is_a_deny_decision_with_the_reason() {
    let output = Copilot.render(&event(EventKind::PreToolUse), &block("Example reason"));
    assert_eq!(
        output.stdout,
        r#"{"permissionDecision":"deny","permissionDecisionReason":"Example reason"}"#
    );
}

#[test]
fn a_block_on_a_prompt_is_written_as_context() {
    let output = Copilot.render(&event(EventKind::PromptSubmit), &block("Example reason"));
    assert_eq!(
        answer(&output),
        json!({ "additionalContext": "Example reason" })
    );
}

#[test]
fn a_block_written_as_context_comes_before_the_context() {
    let both = Decision {
        block: Some("Example reason".to_string()),
        context: Some("Example context".to_string()),
        ask: false,
    };
    let output = Copilot.render(&event(EventKind::PromptSubmit), &both);
    assert_eq!(
        answer(&output),
        json!({ "additionalContext": "Example reason\nExample context" })
    );
}

#[test]
fn a_tool_call_that_is_not_blocked_gets_no_answer() {
    let output = Copilot.render(&event(EventKind::PreToolUse), &context("Example context"));
    assert_eq!(output, HookOutput::default());
}

#[test]
fn every_answer_is_exit_code_zero_and_nothing_or_one_json_object() {
    let kinds = [
        EventKind::SessionStart,
        EventKind::PromptSubmit,
        EventKind::PreToolUse,
        EventKind::Stop,
        EventKind::SessionEnd,
        EventKind::Other,
    ];
    let both = Decision {
        block: Some("Example reason".to_string()),
        context: Some("Example context".to_string()),
        ask: false,
    };
    let decisions = [
        Decision::nothing(),
        context("Example context"),
        block("Example reason"),
        both,
    ];
    for kind in kinds {
        for decision in &decisions {
            let output = Copilot.render(&event(kind), decision);
            assert_eq!((output.exit, output.stderr.as_str()), (0, ""));
            assert!(output.stdout.is_empty() || answer(&output).is_object());
        }
    }
}

#[test]
fn quotes_and_line_breaks_in_a_text_are_escaped() {
    let reason = "say \"no\"\nand a backslash \\";
    let output = Copilot.render(&event(EventKind::PreToolUse), &block(reason));
    assert_eq!(answer(&output)["permissionDecisionReason"], reason);
}
