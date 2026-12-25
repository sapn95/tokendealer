//! The hook payloads the adapter reads and the answers it writes.

use super::*;

// parse_event

#[test]
fn a_prompt_payload_becomes_a_prompt_event_with_its_session_and_directory() {
    let parsed = Claude.parse_event(None, &prompt_payload().to_string());
    assert_eq!(parsed.unwrap(), event(EventKind::PromptSubmit));
}

#[test]
fn a_session_start_payload_becomes_a_session_start_event() {
    let mut payload: Value = serde_json::from_str(&payload_named("SessionStart")).unwrap();
    payload["source"] = Value::from("startup");
    let parsed = Claude.parse_event(None, &payload.to_string());
    assert_eq!(parsed.unwrap(), event(EventKind::SessionStart));
}

#[test]
fn every_event_name_the_client_documents_has_its_own_kind() {
    let kinds = [
        ("SessionStart", EventKind::SessionStart),
        ("UserPromptSubmit", EventKind::PromptSubmit),
        ("PreToolUse", EventKind::PreToolUse),
        ("PostToolUse", EventKind::PostToolUse),
        ("PostToolUseFailure", EventKind::PostToolUse),
        ("Stop", EventKind::Stop),
        ("SessionEnd", EventKind::SessionEnd),
    ];
    for (name, kind) in kinds {
        let parsed = Claude.parse_event(None, &payload_named(name)).unwrap();
        assert_eq!(parsed.kind, kind, "{name}");
    }
}

#[test]
fn an_event_name_that_is_not_acted_on_is_other() {
    for name in ["PermissionRequest", "Notification", "sessionstart"] {
        let parsed = Claude.parse_event(None, &payload_named(name)).unwrap();
        assert_eq!(parsed.kind, EventKind::Other, "{name}");
    }
}

#[test]
fn the_event_name_in_the_payload_wins_over_the_argument() {
    let parsed = Claude.parse_event(Some("Stop"), &payload_named("SessionStart"));
    assert_eq!(parsed.unwrap().kind, EventKind::SessionStart);
}

#[test]
fn the_argument_names_the_event_when_the_payload_does_not() {
    let payload = json!({"session_id": SESSION, "cwd": PROJECT}).to_string();
    let parsed = Claude.parse_event(Some("SessionEnd"), &payload);
    assert_eq!(parsed.unwrap().kind, EventKind::SessionEnd);
}

#[test]
fn an_event_that_nothing_names_is_other() {
    let payload = json!({"session_id": SESSION, "cwd": PROJECT}).to_string();
    let parsed = Claude.parse_event(None, &payload);
    assert_eq!(parsed.unwrap().kind, EventKind::Other);
}

#[test]
fn a_member_of_the_wrong_type_counts_as_absent() {
    let payload = json!({
        "session_id": 7,
        "cwd": ["/home/example-user"],
        "hook_event_name": {"name": "Stop"},
    });
    let parsed = Claude.parse_event(Some("PreToolUse"), &payload.to_string());
    let expected = Event {
        session_id: None,
        cwd: None,
        ..event(EventKind::PreToolUse)
    };
    assert_eq!(parsed.unwrap(), expected);
}

#[test]
fn a_member_that_is_null_counts_as_absent() {
    let payload = json!({"session_id": null, "cwd": null, "hook_event_name": null});
    let parsed = Claude.parse_event(Some("Stop"), &payload.to_string());
    let expected = Event {
        session_id: None,
        cwd: None,
        ..event(EventKind::Stop)
    };
    assert_eq!(parsed.unwrap(), expected);
}

#[test]
fn a_member_that_is_empty_text_counts_as_absent() {
    let payload = json!({"session_id": "", "cwd": "", "hook_event_name": ""});
    let parsed = Claude.parse_event(Some("Stop"), &payload.to_string());
    let expected = Event {
        session_id: None,
        cwd: None,
        ..event(EventKind::Stop)
    };
    assert_eq!(parsed.unwrap(), expected);
}

#[test]
fn an_empty_object_is_an_event_about_which_nothing_is_known() {
    let expected = Event {
        session_id: None,
        cwd: None,
        ..event(EventKind::Other)
    };
    assert_eq!(Claude.parse_event(None, " {} ").unwrap(), expected);
}

#[test]
fn a_json_array_is_not_a_hook_payload() {
    // Three texts in a row are what a struct of three texts is made of,
    // so only the rule about the object can refuse this.
    let payload = json!([SESSION, PROJECT, "Stop"]).to_string();
    let error = Claude.parse_event(None, &payload).unwrap_err();
    assert_eq!(error.exit_code(), 5);
}

#[test]
fn text_that_does_not_start_an_object_is_a_client_error() {
    for payload in ["", "not json", "42", "\"Stop\"", "null"] {
        client_error(Claude.parse_event(Some("Stop"), payload));
    }
}

#[test]
fn an_object_that_is_not_valid_json_is_a_client_error() {
    for payload in ["{", "{\"session_id\":", "{} trailing", "{session_id}"] {
        client_error(Claude.parse_event(Some("Stop"), payload));
    }
}

#[test]
fn the_debug_form_of_an_event_does_not_hold_the_prompt() {
    let parsed = Claude.parse_event(None, &prompt_payload().to_string());
    assert!(!format!("{:?}", parsed.unwrap()).contains(PROMPT));
}

#[test]
fn no_error_holds_the_text_of_the_prompt() {
    let whole = prompt_payload().to_string();
    let cut_off = whole.trim_end_matches('}');
    let payloads = [
        json!(PROMPT).to_string(),
        json!([PROMPT]).to_string(),
        cut_off.to_string(),
        format!("{whole}{PROMPT}"),
        format!("{{\"prompt\":{PROMPT}}}"),
    ];
    for payload in payloads {
        let error = Claude.parse_event(None, &payload).unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(PROMPT), "{shown}");
    }
}

// can_block and render

#[test]
fn prompts_and_tool_calls_can_be_refused_and_nothing_else() {
    let refusable: Vec<EventKind> = KINDS
        .into_iter()
        .filter(|kind| Claude.can_block(*kind))
        .collect();
    assert_eq!(refusable, [EventKind::PromptSubmit, EventKind::PreToolUse]);
}

#[test]
fn a_decision_that_changes_nothing_is_empty_output_and_exit_code_zero() {
    for kind in KINDS {
        let output = Claude.render(&event(kind), &Decision::nothing());
        assert_eq!(output, HookOutput::default(), "{kind:?}");
    }
}

#[test]
fn context_on_session_start_is_additional_context() {
    let said = decision(None, Some("Example context"));
    assert_eq!(
        stdout(EventKind::SessionStart, &said),
        r#"{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"Example context"}}"#
    );
}

#[test]
fn context_on_a_prompt_is_additional_context() {
    let said = decision(None, Some("Example context"));
    assert_eq!(
        stdout(EventKind::PromptSubmit, &said),
        r#"{"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":"Example context"}}"#
    );
}

#[test]
fn a_block_on_a_prompt_is_a_block_decision_with_its_reason() {
    let refused = decision(Some("Example reason"), None);
    assert_eq!(
        stdout(EventKind::PromptSubmit, &refused),
        r#"{"decision":"block","reason":"Example reason"}"#
    );
}

#[test]
fn a_block_on_a_prompt_wins_over_context_given_with_it() {
    let both = decision(Some("Example reason"), Some("Example context"));
    let refused = decision(Some("Example reason"), None);
    assert_eq!(
        stdout(EventKind::PromptSubmit, &both),
        stdout(EventKind::PromptSubmit, &refused)
    );
}

#[test]
fn a_block_on_a_tool_call_is_a_denied_permission() {
    let refused = decision(Some("Example reason"), None);
    assert_eq!(
        stdout(EventKind::PreToolUse, &refused),
        r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"Example reason"}}"#
    );
}

#[test]
fn context_for_a_tool_call_is_dropped() {
    let said = decision(None, Some("Example context"));
    assert_eq!(stdout(EventKind::PreToolUse, &said), "");
}

#[test]
fn a_block_on_a_tool_call_drops_context_given_with_it() {
    let both = decision(Some("Example reason"), Some("Example context"));
    let refused = decision(Some("Example reason"), None);
    assert_eq!(
        stdout(EventKind::PreToolUse, &both),
        stdout(EventKind::PreToolUse, &refused)
    );
}

#[test]
fn a_block_on_session_start_is_said_as_context() {
    let refused = decision(Some("Example reason"), None);
    let said = decision(None, Some("Example reason"));
    assert_eq!(
        stdout(EventKind::SessionStart, &refused),
        stdout(EventKind::SessionStart, &said)
    );
}

#[test]
fn a_block_on_session_start_stands_on_a_line_before_context_given_with_it() {
    let both = decision(Some("Example reason"), Some("Example context"));
    let said = decision(None, Some("Example reason\nExample context"));
    assert_eq!(
        stdout(EventKind::SessionStart, &both),
        stdout(EventKind::SessionStart, &said)
    );
}

#[test]
fn an_event_that_takes_no_answer_gets_none_whatever_the_decision() {
    let both = decision(Some("Example reason"), Some("Example context"));
    for kind in [EventKind::Stop, EventKind::SessionEnd, EventKind::Other] {
        let output = Claude.render(&event(kind), &both);
        assert_eq!(output, HookOutput::default(), "{kind:?}");
    }
}

#[test]
fn every_answer_exits_with_code_zero_and_writes_no_error() {
    let both = decision(Some("Example reason"), Some("Example context"));
    for kind in KINDS {
        let output = Claude.render(&event(kind), &both);
        assert_eq!((output.exit, output.stderr.as_str()), (0, ""), "{kind:?}");
    }
}

#[test]
fn an_answer_is_valid_json_whatever_the_text_holds() {
    let text = "a \"quoted\" word, a back\\slash,\na new line and a tab\t</script>";
    let both = decision(Some(text), Some(text));
    let pointers = [
        (
            EventKind::SessionStart,
            "/hookSpecificOutput/additionalContext",
            format!("{text}\n{text}"),
        ),
        (EventKind::PromptSubmit, "/reason", text.to_string()),
        (
            EventKind::PreToolUse,
            "/hookSpecificOutput/permissionDecisionReason",
            text.to_string(),
        ),
    ];
    for (kind, pointer, expected) in pointers {
        let answer: Value = serde_json::from_str(&stdout(kind, &both)).unwrap();
        assert_eq!(answer.pointer(pointer), Some(&Value::from(expected)));
    }
}

#[test]
fn a_question_on_a_tool_call_asks_for_permission() {
    let asked = Decision {
        ask: true,
        ..decision(Some("Example question"), None)
    };
    assert_eq!(
        stdout(EventKind::PreToolUse, &asked),
        r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"ask","permissionDecisionReason":"Example question"}}"#
    );
}

#[test]
fn the_end_of_a_tool_call_is_answered_with_nothing() {
    let refused = decision(Some("Example reason"), Some("Example context"));
    assert_eq!(stdout(EventKind::PostToolUse, &refused), "");
}

#[test]
fn a_tool_event_carries_the_id_of_its_call() {
    for name in ["PreToolUse", "PostToolUse", "PostToolUseFailure"] {
        let mut payload: Value = serde_json::from_str(&payload_named(name)).unwrap();
        payload["tool_use_id"] = Value::from("toolu_example");
        let parsed = Claude.parse_event(None, &payload.to_string()).unwrap();
        assert_eq!(
            parsed.tool_use_id.as_deref(),
            Some("toolu_example"),
            "{name}"
        );
    }
}

#[test]
fn a_tool_use_id_that_is_not_text_is_none() {
    let mut payload: Value = serde_json::from_str(&payload_named("PreToolUse")).unwrap();
    payload["tool_use_id"] = json!({"id": "toolu_example"});
    let parsed = Claude.parse_event(None, &payload.to_string()).unwrap();
    assert_eq!(parsed.tool_use_id, None);
}

#[test]
fn only_a_tool_call_can_be_asked_about() {
    let kinds = [
        (EventKind::SessionStart, false),
        (EventKind::PromptSubmit, false),
        (EventKind::PreToolUse, true),
        (EventKind::PostToolUse, false),
    ];
    for (kind, asks) in kinds {
        assert_eq!(Claude.can_ask(kind), asks, "{kind:?}");
    }
}
