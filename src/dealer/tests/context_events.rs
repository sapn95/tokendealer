//! Events that take no context, and texts that change.

use super::*;

/// An event of the Copilot stand-in in `~/work/repo`. What its hooks say
/// on session start reaches nobody.
fn copilot_in_work(machine: &Machine, kind: EventKind) -> Event {
    event(ClientKind::Copilot, kind, &machine.dir("work/repo"))
}

#[test]
fn the_brief_is_not_given_on_an_event_that_takes_no_context() {
    let machine = Machine::new("", COPILOT_POTS);
    let start = copilot_in_work(&machine, EventKind::SessionStart);
    assert_eq!(answer(&machine, &start), Decision::nothing());
}

#[test]
fn a_brief_that_was_not_given_is_not_remembered_as_given() {
    let machine = Machine::new("", COPILOT_POTS);
    answer(
        &machine,
        &copilot_in_work(&machine, EventKind::SessionStart),
    );
    assert!(!has_record(&machine, ClientKind::Copilot, SESSION));
}

#[test]
fn a_brief_that_waited_goes_out_with_the_next_prompt() {
    let machine = Machine::new("", COPILOT_POTS);
    answer(
        &machine,
        &copilot_in_work(&machine, EventKind::SessionStart),
    );
    let prompt = copilot_in_work(&machine, EventKind::PromptSubmit);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] Profile work (directory matches ~/work/*)."));
}

#[test]
fn a_mismatch_warning_waits_for_an_event_that_takes_context() {
    let pots = COPILOT_POTS.replace("work", "private");
    let machine = Machine::new("brief = false", &pots);
    let start = copilot_in_work(&machine, EventKind::SessionStart);
    assert_eq!(answer(&machine, &start), Decision::nothing());
    assert!(!has_record(&machine, ClientKind::Copilot, SESSION));
    let prompt = copilot_in_work(&machine, EventKind::PromptSubmit);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] This session draws from copilot-private"));
}

#[test]
fn with_block_a_client_that_cannot_refuse_a_prompt_is_told_what_will_be_refused() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let dir = shown(&elsewhere);
    let command = format!("tokendealer profile set <name> --dir {dir}");
    let values = [
        ("cwd", dir.as_str()),
        ("profiles", "work, private"),
        ("command", command.as_str()),
    ];
    let notice = config::fill(config::TEXT_BLOCK_NOTICE, &values);
    assert_eq!(
        answer(&machine, &prompt),
        says(&format!("[tokendealer] {notice}"))
    );
}

#[test]
fn a_changed_block_notice_is_used() {
    let settings = "unknown_profile = \"block\"\n\
                        texts = { block_notice = \"Not yet in {cwd}: {profiles}; {command}\" }";
    let machine = machine_with(settings);
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let dir = shown(&elsewhere);
    let expected = format!(
        "[tokendealer] Not yet in {dir}: work, private; tokendealer profile set <name> \
             --dir {dir}"
    );
    assert_eq!(answer(&machine, &prompt), says(&expected));
}

#[test]
fn a_pot_whose_usage_cannot_be_read_keeps_its_stored_reading() {
    let machine = machine();
    // The stored reading says the pot is empty; a failed read must not
    // make it usable again.
    let empty = kiro_reading(STALE, 1.0);
    machine.store.put_reading(&empty).unwrap();
    machine.client_fails("kiro-work");
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&empty));
}

#[test]
fn a_control_character_in_a_filled_in_value_is_said_as_a_space() {
    let values = [("because", "remote git.example.com/a\nb\u{1b}[2J matches *")];
    assert_eq!(
        said("Profile work ({because}).", &values),
        "Profile work (remote git.example.com/a b [2J matches *)."
    );
}

#[test]
fn a_control_character_in_the_reason_of_a_refusal_is_a_space() {
    assert_eq!(
        block("first\nsecond\u{1b}[2J"),
        refuses("tokendealer: first second [2J")
    );
}

#[test]
fn a_prompt_uses_a_stored_reading_younger_than_the_limit_unread() {
    let machine = machine_with("brief = false");
    machine
        .store
        .put_reading(&kiro_reading(PROMPT_MAX_AGE_SECS / 2, 0.25))
        .unwrap();
    kiro_prompt(&machine);
    assert_eq!(machine.asked("kiro-work"), None);
}

#[test]
fn a_session_start_mentions_no_threshold() {
    let machine = machine();
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    let expected = KIRO_BRIEF
        .replace("kiro-work.", "kiro-work: month 17% left.")
        .replace("nothing known yet", "17% left, resets in 3d 2h");
    assert_eq!(answer(&machine, &start), says(&expected));
}
