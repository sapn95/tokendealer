//! Sessions on a pot outside their profile.

use super::*;

#[test]
fn a_session_on_a_pot_outside_its_profile_is_warned_on_session_start() {
    let machine = machine_with("brief = false");
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = format!("[tokendealer] {MISMATCH}");
    assert_eq!(answer(&machine, &start), says(&expected));
}

#[test]
fn a_session_on_a_pot_outside_its_profile_is_warned_on_a_prompt() {
    let machine = machine_with("brief = false");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    let expected = format!("[tokendealer] {MISMATCH}");
    assert_eq!(answer(&machine, &prompt), says(&expected));
}

#[test]
fn a_mismatch_warning_is_given_once_per_session() {
    let machine = machine_with("brief = false");
    answer(&machine, &claude_in_work(&machine, EventKind::SessionStart));
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn a_mismatch_warning_is_remembered_by_profile_and_pot() {
    let machine = machine_with("brief = false");
    answer(&machine, &claude_in_work(&machine, EventKind::SessionStart));
    let notified = record(&machine, ClientKind::ClaudeCode).notified;
    assert_eq!(notified, ["mismatch/work/claude-private"]);
}

#[test]
fn a_session_that_comes_to_draw_from_another_wrong_pot_is_warned_again() {
    let mut machine = machine_with("brief = false");
    answer(&machine, &claude_in_work(&machine, EventKind::PromptSubmit));
    machine.set(BACKEND, "2");
    let again = answer(&machine, &claude_in_work(&machine, EventKind::PromptSubmit));
    assert!(again.context.is_some());
    let notified = record(&machine, ClientKind::ClaudeCode).notified;
    assert_eq!(
        notified,
        ["mismatch/work/claude-private", "mismatch/work/none"]
    );
}

#[test]
fn a_mismatch_warning_does_not_touch_tool_calls() {
    let machine = machine_with("brief = false");
    let tool = claude_in_work(&machine, EventKind::PreToolUse);
    assert_eq!(answer(&machine, &tool), Decision::nothing());
}

#[test]
fn a_session_whose_pot_cannot_be_told_is_warned_with_its_own_text() {
    let mut machine = machine_with("brief = false");
    machine.set(BACKEND, "2");
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = "[tokendealer] No configured pot matches this claude-code session, so it \
                        cannot be checked against the profile work (directory matches \
                        ~/work/*). Pots for work: kiro-work, claude-work. Tell the user before \
                        you go on.";
    assert_eq!(answer(&machine, &start), says(expected));
}

#[test]
fn a_changed_mismatch_text_is_used() {
    let settings = "brief = false\n\
                        texts = { mismatch = \"{pot} is not for {profile} ({because}); use \
                        {allowed}\" }";
    let machine = machine_with(settings);
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = "[tokendealer] claude-private is not for work (directory matches \
                        ~/work/*); use kiro-work, claude-work";
    assert_eq!(answer(&machine, &start), says(expected));
}

#[test]
fn a_mismatch_warning_lists_the_pots_of_the_profile_best_first() {
    // The metered pot written first still goes after the flat one.
    let pots = POTS.replace(
        "[[pot]]\nid = \"kiro-work\"",
        "[[pot]]\nid = \"claude-work-first\"\nclient = \"claude-code\"\n\
             profiles = [\"work\"]\ncost = \"metered\"\n\
             when_env = { EXAMPLE_BACKEND = \"2\" }\n\n[[pot]]\nid = \"kiro-work\"",
    );
    let settings = "brief = false\ntexts = { mismatch = \"{allowed}\" }";
    let machine = Machine::new(settings, &pots);
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = "[tokendealer] kiro-work, claude-work-first, claude-work";
    assert_eq!(answer(&machine, &start), says(expected));
}

#[test]
fn a_changed_unknown_pot_text_is_used() {
    let settings = "brief = false\n\
                        texts = { unknown_pot = \"{client}: no pot; {profile} ({because}) has \
                        {allowed}\" }";
    let mut machine = machine_with(settings);
    machine.set(BACKEND, "2");
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = "[tokendealer] claude-code: no pot; work (directory matches ~/work/*) \
                        has kiro-work, claude-work";
    assert_eq!(answer(&machine, &start), says(expected));
}

#[test]
fn with_block_a_prompt_on_a_pot_outside_the_profile_is_refused() {
    let machine = machine_with("on_mismatch = \"block\"");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    let expected = format!("tokendealer: {MISMATCH}");
    assert_eq!(answer(&machine, &prompt), refuses(&expected));
}

#[test]
fn with_block_a_tool_call_on_a_pot_outside_the_profile_is_refused() {
    let machine = machine_with("on_mismatch = \"block\"");
    let tool = claude_in_work(&machine, EventKind::PreToolUse);
    let expected = format!("tokendealer: {MISMATCH}");
    assert_eq!(answer(&machine, &tool), refuses(&expected));
}

#[test]
fn with_block_a_session_start_on_a_pot_outside_the_profile_is_not_refused() {
    let machine = machine_with("on_mismatch = \"block\"\nbrief = false");
    let start = claude_in_work(&machine, EventKind::SessionStart);
    assert_eq!(answer(&machine, &start), Decision::nothing());
}

#[test]
fn a_block_for_a_pot_outside_the_profile_reads_no_usage() {
    let machine = machine_with("on_mismatch = \"block\"");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert!(answer(&machine, &prompt).block.is_some());
    assert!(!usage_was_read(&machine));
}

#[test]
fn with_ignore_a_pot_outside_the_profile_is_not_mentioned() {
    let machine = machine_with("on_mismatch = \"ignore\"\nbrief = false");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

/// Whether a session of `client` on `machine` runs outside the profile
/// `work`, as [`is_outside`] judges it.
fn outside_work(machine: &Machine, client: ClientKind) -> bool {
    let work = Resolved {
        profile: "work".to_string(),
        source: Source::Default,
    };
    machine.with(|world| is_outside(&work, session_pot(world, client)))
}

#[test]
fn a_session_is_outside_its_profile_on_a_pot_the_profile_may_not_use() {
    assert!(outside_work(&machine_with(""), ClientKind::ClaudeCode));
}

#[test]
fn a_session_is_inside_its_profile_on_a_pot_the_profile_may_use() {
    let mut machine = machine_with("");
    machine.set(BACKEND, "1");
    assert!(!outside_work(&machine, ClientKind::ClaudeCode));
}

#[test]
fn a_session_whose_pot_cannot_be_told_is_outside_its_profile() {
    let mut machine = machine_with("");
    machine.set(BACKEND, "another backend");
    let unidentified =
        |world: &World| session_pot(world, ClientKind::ClaudeCode) == SessionPot::Unidentified;
    assert!(machine.with(unidentified));
    assert!(outside_work(&machine, ClientKind::ClaudeCode));
}

#[test]
fn a_session_of_a_client_without_pots_is_never_outside_its_profile() {
    assert!(!outside_work(&machine_with(""), ClientKind::Copilot));
}

#[test]
fn a_client_without_pots_is_never_a_mismatch() {
    let machine = machine_with("on_mismatch = \"block\"\nbrief = false");
    let repo = machine.dir("work/repo");
    let prompt = event(ClientKind::Copilot, EventKind::PromptSubmit, &repo);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn a_pot_inside_the_profile_is_no_mismatch() {
    let mut machine = machine_with("on_mismatch = \"block\"\nbrief = false");
    machine.set(BACKEND, "1");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn without_a_session_id_a_mismatch_is_warned_about_on_session_start_only() {
    let machine = machine_with("brief = false");
    let start = without_id(claude_in_work(&machine, EventKind::SessionStart));
    let prompt = without_id(claude_in_work(&machine, EventKind::PromptSubmit));
    assert!(answer(&machine, &start).context.is_some());
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}
