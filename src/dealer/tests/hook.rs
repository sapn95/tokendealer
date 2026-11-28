//! Which events a hook answers at all.

use super::*;

#[test]
fn a_handed_over_session_is_answered_with_nothing() {
    let mut machine = machine_with("unknown_profile = \"block\"");
    machine.set(DEPTH_ENV, "1");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn an_event_without_a_directory_is_answered_with_nothing() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = Event {
        cwd: None,
        ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
    };
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn only_session_start_prompt_and_tool_use_are_answered() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    for kind in [EventKind::Stop, EventKind::SessionEnd, EventKind::Other] {
        let other = event(ClientKind::Kiro, kind, &elsewhere);
        assert_eq!(answer(&machine, &other), Decision::nothing());
    }
}

#[test]
fn without_any_profile_in_the_configuration_nothing_is_refused() {
    let mut machine = machine();
    machine.config =
        Config::parse("version = 1\n[settings]\nunknown_profile = \"block\"\n").unwrap();
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}
