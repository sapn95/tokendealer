//! `settings.override_words`: the user lifts the guard of one session.

use super::*;
use crate::store::OVERRIDES_LOG;
use crate::time::{self, Unix};

/// Handover mode with an override word, and the brief out of the way.
const HANDOVER: &str =
    "on_mismatch = \"handover\"\nbrief = false\noverride_words = [\"überstüre\"]";

/// What the session is told once the guard is lifted.
const NOTICE: &str = "[tokendealer] The user has overridden the guard for this session: it may \
    work on claude-private although the profile work may not use it, until the session ends. \
    Every tool call is logged.";

/// A prompt of the Claude session in `~/work/repo`, with or without an
/// override word in it.
fn prompt(machine: &Machine, asked: bool) -> Event {
    Event {
        override_asked: asked,
        ..claude_in_work(machine, EventKind::PromptSubmit)
    }
}

/// A file tool call of the Claude session in `~/work/repo`.
fn write_call(machine: &Machine) -> Event {
    let tool = Tool {
        name: "Write".to_string(),
        command: None,
    };
    Event {
        tool: Some(tool),
        ..claude_in_work(machine, EventKind::PreToolUse)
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

#[test]
fn an_override_word_lifts_the_handover_guard_for_the_session() {
    let machine = machine_with(HANDOVER);
    assert!(answer(&machine, &write_call(&machine)).block.is_some());
    assert_eq!(answer(&machine, &prompt(&machine, true)), says(NOTICE));
    assert_eq!(answer(&machine, &write_call(&machine)), Decision::nothing());
    assert_eq!(answer(&machine, &write_call(&machine)), Decision::nothing());
}

#[test]
fn a_prompt_without_the_word_lifts_nothing() {
    let machine = machine_with(HANDOVER);
    let told = answer(&machine, &prompt(&machine, false));
    assert!(told.context.unwrap().contains("may not use"));
    assert!(answer(&machine, &write_call(&machine)).block.is_some());
    assert_eq!(logged(&machine), [] as [String; 0]);
    assert_eq!(
        record(&machine, ClientKind::ClaudeCode).override_since,
        None
    );
}

#[test]
fn the_override_holds_for_the_later_prompts_and_is_told_once() {
    let machine = machine_with(HANDOVER);
    answer(&machine, &prompt(&machine, true));
    assert_eq!(
        answer(&machine, &prompt(&machine, false)),
        Decision::nothing()
    );
    assert_eq!(answer(&machine, &write_call(&machine)), Decision::nothing());
}

#[test]
fn the_override_and_each_call_it_lets_through_are_logged() {
    let machine = machine_with(HANDOVER);
    answer(&machine, &write_call(&machine));
    answer(&machine, &prompt(&machine, true));
    answer(&machine, &prompt(&machine, true));
    answer(&machine, &write_call(&machine));
    let session = "session=example-session-1 profile=work pot=claude-private";
    assert_eq!(
        logged(&machine),
        [
            format!("override client=claude-code {session} by=word"),
            format!("tool client=claude-code {session} tool=Write"),
        ]
    );
    let path = machine.store.root().join(OVERRIDES_LOG);
    let first = fs::read_to_string(path).unwrap();
    assert!(first.starts_with(&time::format_rfc3339(NOW)), "{first}");
    assert_eq!(
        record(&machine, ClientKind::ClaudeCode).override_since,
        Some(NOW)
    );
}

#[test]
fn an_override_word_lifts_a_block_as_well() {
    let machine =
        machine_with("on_mismatch = \"block\"\nbrief = false\noverride_words = [\"überstüre\"]");
    assert!(answer(&machine, &prompt(&machine, false)).block.is_some());
    let lifted = answer(&machine, &prompt(&machine, true));
    assert_eq!(lifted.block, None);
    assert!(lifted.context.unwrap().contains("overridden the guard"));
    assert_eq!(answer(&machine, &write_call(&machine)), Decision::nothing());
}

#[test]
fn a_session_without_an_id_cannot_be_overridden() {
    let machine = machine_with(HANDOVER);
    answer(&machine, &without_id(prompt(&machine, true)));
    assert!(
        answer(&machine, &without_id(write_call(&machine)))
            .block
            .is_some()
    );
    assert_eq!(logged(&machine), [] as [String; 0]);
}

#[test]
fn a_session_on_its_own_pot_needs_no_override_and_logs_none() {
    let mut machine = machine_with(HANDOVER);
    machine.set(BACKEND, "1");
    answer(&machine, &prompt(&machine, true));
    assert_eq!(logged(&machine), [] as [String; 0]);
    assert_eq!(
        record(&machine, ClientKind::ClaudeCode).override_since,
        None
    );
}

#[test]
fn with_the_guard_switched_off_nothing_is_overridden() {
    let machine =
        machine_with("on_mismatch = \"ignore\"\nbrief = false\noverride_words = [\"überstüre\"]");
    assert_eq!(
        answer(&machine, &prompt(&machine, true)),
        Decision::nothing()
    );
    assert_eq!(logged(&machine), [] as [String; 0]);
}

#[test]
fn an_override_that_cannot_be_logged_is_not_given() {
    let machine = machine_with(HANDOVER);
    // A directory where the log should be makes every append fail.
    fs::create_dir_all(machine.store.root().join(OVERRIDES_LOG)).unwrap();
    answer(&machine, &prompt(&machine, true));
    assert!(answer(&machine, &write_call(&machine)).block.is_some());
}

#[test]
fn a_blocked_prompt_stays_blocked_when_its_override_cannot_be_logged() {
    let machine =
        machine_with("on_mismatch = \"block\"\nbrief = false\noverride_words = [\"überstüre\"]");
    fs::create_dir_all(machine.store.root().join(OVERRIDES_LOG)).unwrap();
    assert!(answer(&machine, &prompt(&machine, true)).block.is_some());
    assert!(answer(&machine, &write_call(&machine)).block.is_some());
    assert_eq!(record_or_none(&machine), None);
}

/// The time of the override in the record of the session, when it has one.
fn record_or_none(machine: &Machine) -> Option<Unix> {
    machine
        .store
        .session(ClientKind::ClaudeCode, SESSION)
        .unwrap()
        .and_then(|record| record.override_since)
}
