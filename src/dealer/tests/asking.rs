//! `settings.override_by_asking`: a refused tool call is put to the user,
//! and a yes lifts the guard of the session.

use super::*;
use crate::store::OVERRIDES_LOG;

/// Handover mode with asking on, and the brief out of the way.
const ASKING: &str = "on_mismatch = \"handover\"\nbrief = false\noverride_by_asking = true";

/// What the user is asked in the permission prompt.
const QUESTION: &str = "tokendealer: this session runs on claude-private, which the profile \
    work (directory matches ~/work/*) may not use. Yes runs this call and lifts the guard for \
    the rest of the session, and every tool call is logged. No refuses it.";

/// A file tool call of the Claude session in `~/work/repo`, with the
/// client's id `call` for it.
fn write_call(machine: &Machine, call: Option<&str>) -> Event {
    let tool = Tool {
        name: "Write".to_string(),
        command: None,
    };
    Event {
        tool: Some(tool),
        tool_use_id: call.map(str::to_string),
        ..claude_in_work(machine, EventKind::PreToolUse)
    }
}

/// The end of the file tool call `call` of that session.
fn call_ended(machine: &Machine, call: &str) -> Event {
    let tool = Tool {
        name: "Write".to_string(),
        command: None,
    };
    Event {
        tool: Some(tool),
        tool_use_id: Some(call.to_string()),
        ..claude_in_work(machine, EventKind::PostToolUse)
    }
}

/// The lines of the override log, without their time stamps.
fn logged(machine: &Machine) -> Vec<String> {
    let path = machine.store.root().join(OVERRIDES_LOG);
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .map(|line| line.split_once(' ').unwrap().1.to_string())
        .collect()
}

/// The time of the override in the record of the session, if any.
fn lifted_since(machine: &Machine) -> Option<crate::time::Unix> {
    machine
        .store
        .session(ClientKind::ClaudeCode, SESSION)
        .unwrap()
        .and_then(|record| record.override_since)
}

#[test]
fn a_refused_call_is_put_to_the_user_instead() {
    let machine = machine_with(ASKING);
    let asked = answer(&machine, &write_call(&machine, Some("toolu_1")));
    assert_eq!(
        asked,
        Decision {
            block: Some(QUESTION.to_string()),
            context: None,
            ask: true,
        }
    );
    assert_eq!(
        record(&machine, ClientKind::ClaudeCode).override_asked_for,
        ["toolu_1"]
    );
    assert_eq!(lifted_since(&machine), None);
}

#[test]
fn without_override_by_asking_the_call_is_refused() {
    let machine = machine_with("on_mismatch = \"handover\"\nbrief = false");
    let refused = answer(&machine, &write_call(&machine, Some("toolu_1")));
    assert!(refused.block.is_some());
    assert!(!refused.ask);
}

#[test]
fn the_end_of_the_asked_call_lifts_the_guard_and_is_logged() {
    let machine = machine_with(ASKING);
    answer(&machine, &write_call(&machine, Some("toolu_1")));
    assert_eq!(
        answer(&machine, &call_ended(&machine, "toolu_1")),
        Decision::nothing()
    );
    assert_eq!(lifted_since(&machine), Some(NOW));
    assert!(
        record(&machine, ClientKind::ClaudeCode)
            .override_asked_for
            .is_empty()
    );
    assert_eq!(
        answer(&machine, &write_call(&machine, Some("toolu_2"))),
        Decision::nothing()
    );
    let session = "session=example-session-1 profile=work pot=claude-private";
    assert_eq!(
        logged(&machine),
        [
            format!("override client=claude-code {session} by=dialog"),
            format!("tool client=claude-code {session} tool=Write"),
            format!("tool client=claude-code {session} tool=Write"),
        ]
    );
}

#[test]
fn two_calls_asked_about_at_once_are_both_logged_and_the_override_once() {
    let machine = machine_with(ASKING);
    answer(&machine, &write_call(&machine, Some("toolu_1")));
    answer(&machine, &write_call(&machine, Some("toolu_2")));
    answer(&machine, &call_ended(&machine, "toolu_1"));
    assert_eq!(
        record(&machine, ClientKind::ClaudeCode).override_asked_for,
        ["toolu_2"]
    );
    answer(&machine, &call_ended(&machine, "toolu_2"));
    assert!(
        record(&machine, ClientKind::ClaudeCode)
            .override_asked_for
            .is_empty()
    );
    let session = "session=example-session-1 profile=work pot=claude-private";
    assert_eq!(
        logged(&machine),
        [
            format!("override client=claude-code {session} by=dialog"),
            format!("tool client=claude-code {session} tool=Write"),
            format!("tool client=claude-code {session} tool=Write"),
        ]
    );
}

#[test]
fn the_next_prompt_hears_that_the_guard_is_lifted() {
    let machine = machine_with(ASKING);
    answer(&machine, &write_call(&machine, Some("toolu_1")));
    answer(&machine, &call_ended(&machine, "toolu_1"));
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    let told = answer(&machine, &prompt).context.unwrap();
    assert!(told.contains("overridden the guard"), "{told}");
}

#[test]
fn the_end_of_a_call_nobody_was_asked_about_lifts_nothing() {
    let machine = machine_with(ASKING);
    answer(&machine, &write_call(&machine, Some("toolu_1")));
    answer(&machine, &call_ended(&machine, "toolu_9"));
    assert_eq!(lifted_since(&machine), None);
    assert_eq!(logged(&machine), [] as [String; 0]);
    assert!(
        answer(&machine, &write_call(&machine, Some("toolu_2")))
            .block
            .is_some()
    );
}

#[test]
fn a_call_without_an_id_is_refused_and_not_asked() {
    let machine = machine_with(ASKING);
    let refused = answer(&machine, &write_call(&machine, None));
    assert!(refused.block.is_some());
    assert!(!refused.ask);
}

#[test]
fn a_session_without_an_id_is_refused_and_not_asked() {
    let machine = machine_with(ASKING);
    let refused = answer(&machine, &without_id(write_call(&machine, Some("toolu_1"))));
    assert!(refused.block.is_some());
    assert!(!refused.ask);
}

#[test]
fn a_call_that_cannot_be_remembered_is_refused_and_not_asked() {
    let machine = machine_with(ASKING);
    // A directory where the record should be makes every write fail.
    let sessions = machine.store.root().join("sessions").join("claude-code");
    fs::create_dir_all(sessions.join(format!("{SESSION}.json"))).unwrap();
    let refused = answer(&machine, &write_call(&machine, Some("toolu_1")));
    assert!(refused.block.is_some());
    assert!(!refused.ask);
}

#[test]
fn a_yes_that_cannot_be_logged_lifts_nothing() {
    let machine = machine_with(ASKING);
    fs::create_dir_all(machine.store.root().join(OVERRIDES_LOG)).unwrap();
    answer(&machine, &write_call(&machine, Some("toolu_1")));
    answer(&machine, &call_ended(&machine, "toolu_1"));
    assert_eq!(lifted_since(&machine), None);
    assert!(answer(&machine, &write_call(&machine, Some("toolu_2"))).ask);
}

#[test]
fn a_record_remembers_the_newest_eight_calls_asked_about() {
    let machine = machine_with(ASKING);
    for n in 0..10 {
        answer(&machine, &write_call(&machine, Some(&format!("toolu_{n}"))));
    }
    let asked = record(&machine, ClientKind::ClaudeCode).override_asked_for;
    let expected: Vec<String> = (2..10).map(|n| format!("toolu_{n}")).collect();
    assert_eq!(asked, expected);
}

#[test]
fn a_call_the_handover_allows_is_neither_refused_nor_asked() {
    let machine = machine_with(ASKING);
    let tool = Tool {
        name: "TodoWrite".to_string(),
        command: None,
    };
    let call = Event {
        tool: Some(tool),
        tool_use_id: Some("toolu_1".to_string()),
        ..claude_in_work(&machine, EventKind::PreToolUse)
    };
    assert_eq!(answer(&machine, &call), Decision::nothing());
}

#[test]
fn a_block_puts_its_tool_calls_to_the_user_as_well() {
    let machine = machine_with("on_mismatch = \"block\"\nbrief = false\noverride_by_asking = true");
    let asked = answer(&machine, &write_call(&machine, Some("toolu_1")));
    assert!(asked.ask);
    answer(&machine, &call_ended(&machine, "toolu_1"));
    assert_eq!(lifted_since(&machine), Some(NOW));
}

#[test]
fn with_the_guard_switched_off_nothing_is_asked() {
    let machine =
        machine_with("on_mismatch = \"ignore\"\nbrief = false\noverride_by_asking = true");
    assert_eq!(
        answer(&machine, &write_call(&machine, Some("toolu_1"))),
        Decision::nothing()
    );
}

#[test]
fn a_session_on_its_own_pot_is_not_asked() {
    let mut machine = machine_with(ASKING);
    machine.set(BACKEND, "1");
    assert_eq!(
        answer(&machine, &write_call(&machine, Some("toolu_1"))),
        Decision::nothing()
    );
    assert_eq!(
        answer(&machine, &call_ended(&machine, "toolu_1")),
        Decision::nothing()
    );
    assert_eq!(lifted_since(&machine), None);
}

#[test]
fn a_subagent_hand_back_is_refused_and_not_asked() {
    let machine = machine_with(ASKING);
    let tool = Tool {
        name: "SubagentHandback".to_string(),
        command: None,
    };
    let call = Event {
        tool: Some(tool),
        tool_use_id: Some("toolu_1".to_string()),
        ..claude_in_work(&machine, EventKind::PreToolUse)
    };
    let refused = answer(&machine, &call);
    assert!(refused.block.is_some());
    assert!(!refused.ask);
}

#[test]
fn a_call_without_a_tool_name_is_refused_and_not_asked() {
    let machine = machine_with(ASKING);
    let call = Event {
        tool_use_id: Some("toolu_1".to_string()),
        ..claude_in_work(&machine, EventKind::PreToolUse)
    };
    let refused = answer(&machine, &call);
    assert!(refused.block.is_some());
    assert!(!refused.ask);
}

#[test]
fn a_refused_question_does_not_keep_the_next_one_from_being_asked() {
    let machine = machine_with(ASKING);
    for n in 0..9 {
        answer(&machine, &write_call(&machine, Some(&format!("toolu_{n}"))));
    }
    assert!(answer(&machine, &write_call(&machine, Some("toolu_9"))).ask);
    answer(&machine, &call_ended(&machine, "toolu_9"));
    assert!(lifted_since(&machine).is_some());
}
