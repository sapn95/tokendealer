//! A state directory that cannot be used.

use super::*;

/// Put a file where the state directory of `machine` should be, so that
/// nothing below it can be read or written.
fn state_is_a_file(machine: &Machine) {
    fs::remove_dir_all(&machine.dirs.state_dir).ok();
    fs::write(&machine.dirs.state_dir, "not a directory").unwrap();
}

#[test]
fn a_rule_and_the_environment_still_refuse_while_the_state_cannot_be_used() {
    let machine = machine_with("on_mismatch = \"block\"");
    state_is_a_file(&machine);
    for kind in [EventKind::PromptSubmit, EventKind::PreToolUse] {
        let expected = format!("tokendealer: {MISMATCH}");
        let event = claude_in_work(&machine, kind);
        assert_eq!(answer(&machine, &event), refuses(&expected), "{kind:?}");
    }
}

#[test]
fn a_state_directory_that_cannot_be_used_counts_as_no_profile_and_never_as_the_default() {
    let machine = machine_with("default_profile = \"private\"");
    state_is_a_file(&machine);
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] No profile is set for this session."));
}

#[test]
fn while_the_state_cannot_be_used_a_session_is_told_on_session_start_only() {
    let machine = machine();
    state_is_a_file(&machine);
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
    // Nothing can be remembered, so a prompt must not repeat the brief.
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}
