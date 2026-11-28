//! The brief and the thresholds as notices, and what a record remembers.

use super::*;

#[test]
fn a_tool_call_in_order_is_answered_with_nothing_and_reads_no_usage() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &repo);
    assert_eq!(answer(&machine, &tool), Decision::nothing());
    assert!(!usage_was_read(&machine));
}

#[test]
fn a_session_start_gives_the_brief() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
}

#[test]
fn the_brief_is_given_once_per_session() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn a_given_brief_is_remembered_under_its_key_and_nothing_else_is_written() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    let expected = Session {
        notified: vec!["brief".to_string()],
        ..Session::default()
    };
    assert_eq!(record(&machine, ClientKind::Kiro), expected);
}

#[test]
fn the_first_prompt_after_the_profile_became_known_gives_the_brief() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &elsewhere);
    assert_eq!(answer(&machine, &start), Decision::nothing());
    machine
        .with(|world| pin_session(world, ClientKind::Kiro, SESSION, "work"))
        .unwrap();
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let expected = KIRO_BRIEF.replace("directory matches ~/work/*", "pinned to this session");
    assert_eq!(answer(&machine, &prompt), says(&expected));
}

#[test]
fn without_the_setting_no_brief_is_given() {
    let machine = machine_with("brief = false");
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    assert_eq!(answer(&machine, &start), Decision::nothing());
}

#[test]
fn without_a_session_id_the_brief_is_given_on_session_start_only() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let start = without_id(event(ClientKind::Kiro, EventKind::SessionStart, &repo));
    let prompt = without_id(event(ClientKind::Kiro, EventKind::PromptSubmit, &repo));
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn the_brief_rests_on_what_the_clients_say_now() {
    let machine = machine();
    kiro_has_used(&machine, 0.02, IN_3D_2H);
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    let expected = KIRO_BRIEF
        .replace("kiro-work.", "kiro-work: month 98% left.")
        .replace("nothing known yet", "98% left, resets in 3d 2h");
    assert_eq!(answer(&machine, &start), says(&expected));
}

#[test]
fn the_brief_of_a_session_on_a_wrong_pot_still_shows_that_pot() {
    let machine = machine_with("on_mismatch = \"ignore\"");
    let week = window("7d", 0.61, IN_3D_2H);
    machine.client_says("claude-private", &reading("claude-private", 0, vec![week]));
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let context = answer(&machine, &start).context.unwrap();
    let own = "[tokendealer] This session draws from claude-private: 7d 39% left.";
    assert_eq!(context.lines().nth(1), Some(own));
}

#[test]
fn a_prompt_writes_pot_directory_and_time_into_the_session_record() {
    let mut machine = machine_with("brief = false");
    machine.now = NOW + 5;
    kiro_prompt(&machine);
    let expected = Session {
        pot: Some("kiro-work".to_string()),
        cwd: Some(shown(&machine.dir("work/repo"))),
        last_seen: NOW + 5,
        ..Session::default()
    };
    assert_eq!(record(&machine, ClientKind::Kiro), expected);
}

#[test]
fn a_plain_prompt_asks_for_the_usage_of_the_sessions_own_pot_only() {
    let machine = machine_with("brief = false");
    kiro_prompt(&machine);
    assert!(machine.asked("kiro-work").is_some());
    assert_eq!(machine.asked("claude-work"), None);
}

#[test]
fn a_pot_that_crossed_a_threshold_is_mentioned_with_the_next_best_pot() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let expected = "[tokendealer] Pot kiro-work has used 83% of its month window, which \
                        resets in 3d 2h. Next best: claude-work (metered).";
    assert_eq!(kiro_prompt(&machine), says(expected));
}

#[test]
fn a_pot_below_every_threshold_is_not_mentioned() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.79, IN_3D_2H);
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn a_pot_exactly_on_a_threshold_has_crossed_it() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.8, IN_3D_2H);
    assert!(kiro_prompt(&machine).context.is_some());
}

#[test]
fn a_threshold_notice_is_not_repeated_on_the_next_prompt() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn a_threshold_notice_is_remembered_by_pot_window_reset_and_threshold() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    let expected = format!("warn/kiro-work/month/{}/80", NOW + IN_3D_2H);
    assert_eq!(record(&machine, ClientKind::Kiro).notified, [expected]);
}

#[test]
fn the_next_threshold_is_mentioned_when_it_is_crossed() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    kiro_has_used(&machine, 0.96, IN_3D_2H);
    let expected = "[tokendealer] Pot kiro-work has used 96% of its month window, which \
                        resets in 3d 2h. Next best: claude-work (metered).";
    assert_eq!(kiro_prompt(&machine), says(expected));
}

#[test]
fn of_two_crossed_thresholds_only_the_higher_one_is_mentioned() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.96, IN_3D_2H);
    assert!(kiro_prompt(&machine).context.is_some());
    let expected = format!("warn/kiro-work/month/{}/95", NOW + IN_3D_2H);
    assert_eq!(record(&machine, ClientKind::Kiro).notified, [expected]);
    // The lower threshold was crossed too, and must not follow now.
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn the_same_threshold_is_mentioned_again_in_the_next_window() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    kiro_has_used(&machine, 0.83, IN_3D_2H + 30 * 86_400);
    assert!(kiro_prompt(&machine).context.is_some());
}

#[test]
fn a_window_whose_reset_has_passed_is_not_mentioned() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, -60);
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn the_next_best_pot_is_judged_on_stored_readings_without_asking_its_client() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let half = reading("claude-work", 86_400, vec![window("month", 0.5, IN_3D_2H)]);
    machine.store.put_reading(&half).unwrap();
    let context = kiro_prompt(&machine).context.unwrap();
    assert!(context.ends_with("Next best: claude-work (50% left, resets in 3d 2h)."));
    assert_eq!(machine.asked("claude-work"), None);
}

#[test]
fn a_changed_threshold_text_is_used() {
    let settings = "brief = false\n\
                        texts = { threshold = \"{pot}: {percent} of {window}, {reset}, then \
                        {next}\" }";
    let machine = machine_with(settings);
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let expected = "[tokendealer] kiro-work: 83 of month, 3d 2h, then claude-work (metered)";
    assert_eq!(kiro_prompt(&machine), says(expected));
}

#[test]
fn without_a_session_id_no_threshold_is_mentioned() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let repo = machine.dir("work/repo");
    let prompt = without_id(event(ClientKind::Kiro, EventKind::PromptSubmit, &repo));
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn a_session_record_remembers_the_newest_notices_up_to_the_cap() {
    let machine = machine_with("brief = false");
    let old: Vec<String> = (0..MAX_NOTIFIED).map(|n| format!("example/{n}")).collect();
    machine
        .store
        .update_session(ClientKind::Kiro, SESSION, |record| {
            record.notified = old.clone()
        })
        .unwrap();
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    let notified = record(&machine, ClientKind::Kiro).notified;
    let newest = format!("warn/kiro-work/month/{}/80", NOW + IN_3D_2H);
    assert_eq!(notified.len(), MAX_NOTIFIED);
    assert_eq!(notified.first(), old.get(1));
    assert_eq!(notified.last(), Some(&newest));
}

#[test]
fn a_window_name_cannot_grow_the_key_a_notice_is_remembered_by() {
    let machine = machine_with("brief = false");
    let name = "example/".repeat(100);
    let long = window(&name, 0.83, IN_3D_2H);
    machine.client_says("kiro-work", &reading("kiro-work", STALE, vec![long]));
    kiro_prompt(&machine);
    let expected = format!(
        "warn/kiro-work/{}/{}/80",
        store::safe_name(&name),
        NOW + IN_3D_2H
    );
    assert_eq!(record(&machine, ClientKind::Kiro).notified, [expected]);
}

#[test]
fn a_record_that_cannot_be_written_does_not_change_the_decision() {
    let machine = machine();
    // A directory where the lock file belongs makes every update fail
    // and leaves reading alone.
    fs::create_dir_all(machine.dirs.state_dir.join(".lock")).unwrap();
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
}
