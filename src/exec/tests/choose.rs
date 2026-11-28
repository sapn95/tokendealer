//! The profile and the mode of a task.

use super::*;

#[test]
fn without_a_calling_session_the_directory_of_the_task_gives_the_profile() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_handed_over_task_does_not_hand_over_again() {
    let mut machine = machine();
    machine.set(DEPTH_ENV, "1");
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.starts_with("this is a handed-over task"));
}

#[test]
fn a_mode_above_max_mode_is_refused() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let write = RunRequest {
        mode: RunMode::Write,
        ..request(&repo)
    };
    let reason = refusal(chosen(&machine, &write));
    assert!(reason.starts_with("the mode write is above settings.max_mode, which is read"));
}

#[test]
fn a_mode_up_to_max_mode_is_allowed() {
    let machine = Machine::new("max_mode = \"write\"", POTS);
    let repo = machine.dir("work/repo");
    let write = RunRequest {
        mode: RunMode::Write,
        ..request(&repo)
    };
    assert!(chosen(&machine, &write).is_ok());
}

#[test]
fn a_profile_flag_must_name_a_configured_profile() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let hobby = RunRequest {
        profile: Some("hobby".to_string()),
        ..request(&repo)
    };
    assert!(matches!(chosen(&machine, &hobby), Err(Error::Usage(_))));
}

#[test]
fn without_any_profile_the_task_goes_nowhere() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let reason = refusal(chosen(&machine, &request(&elsewhere)));
    assert!(reason.starts_with("no profile applies to the directory of the task"));
}

#[test]
fn a_profile_flag_decides_where_no_session_and_no_directory_does() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let private = RunRequest {
        profile: Some("private".to_string()),
        ..request(&elsewhere)
    };
    let decision = chosen(&machine, &private).unwrap();
    assert_eq!(decision, goes_to("claude-private", "private"));
}

#[test]
fn a_profile_flag_may_confirm_the_profile_of_the_directory() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let work = RunRequest {
        profile: Some("work".to_string()),
        ..request(&repo)
    };
    assert_eq!(
        chosen(&machine, &work).unwrap(),
        goes_to("kiro-work", "work")
    );
}

#[test]
fn a_profile_flag_that_contradicts_the_directory_is_refused() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let private = RunRequest {
        profile: Some("private".to_string()),
        ..request(&repo)
    };
    let reason = refusal(chosen(&machine, &private));
    let expected = "--profile private contradicts the profile work, which the paths rule \
                        \"~/work/*\" gives";
    assert!(reason.starts_with(expected));
}

#[test]
fn a_calling_session_runs_under_the_profile_of_the_directory_in_its_record() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    let elsewhere = machine.dir("elsewhere");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    let decision = chosen(&machine, &request(&elsewhere)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_calling_session_whose_record_has_no_directory_is_judged_by_the_tasks_directory() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    machine.set(KIRO_SESSION_ENV, SESSION);
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_calling_session_runs_under_its_pin_where_the_directory_has_no_profile() {
    let mut machine = machine();
    let elsewhere = machine.dir("elsewhere");
    called_from_session(&mut machine, |record| {
        record.pinned_profile = Some("work".to_string());
        record.cwd = recorded(&elsewhere);
    });
    let decision = chosen(&machine, &request(&elsewhere)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_calling_session_without_a_profile_gets_no_task() {
    let mut machine = machine();
    let elsewhere = machine.dir("elsewhere");
    machine.set(KIRO_SESSION_ENV, SESSION);
    let reason = refusal(chosen(&machine, &request(&elsewhere)));
    let expected = "this kiro session has no profile, so it gets no task; set one with: \
                        tokendealer profile set <name> --client kiro --session example-session-1";
    assert_eq!(reason, expected);
}

#[test]
fn the_command_in_the_refusal_joins_a_session_id_that_starts_with_a_hyphen() {
    let mut machine = machine();
    let elsewhere = machine.dir("elsewhere");
    machine.set(KIRO_SESSION_ENV, "-example");
    let reason = refusal(chosen(&machine, &request(&elsewhere)));
    assert!(
        reason.ends_with("--client kiro --session=-example"),
        "{reason}"
    );
}

#[test]
fn a_profile_flag_does_not_decide_for_a_calling_session() {
    let mut machine = machine();
    let elsewhere = machine.dir("elsewhere");
    machine.set(KIRO_SESSION_ENV, SESSION);
    let private = RunRequest {
        profile: Some("private".to_string()),
        ..request(&elsewhere)
    };
    let reason = refusal(chosen(&machine, &private));
    assert!(reason.starts_with("this kiro session has no profile"));
}

#[test]
fn a_calling_session_cannot_send_a_task_into_a_directory_of_another_profile() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    let notes = machine.dir("src/notes");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    let reason = refusal(chosen(&machine, &request(&notes)));
    let expected = "the directory of the task has the profile private, and the session that \
                        asks works under work";
    assert!(reason.starts_with(expected));
}

#[test]
fn a_session_in_a_work_repository_cannot_run_as_private_from_a_directory_without_rules() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    let elsewhere = machine.dir("elsewhere");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    let private = RunRequest {
        profile: Some("private".to_string()),
        ..request(&elsewhere)
    };
    let reason = refusal(chosen(&machine, &private));
    assert!(reason.starts_with("--profile private contradicts the profile work"));
}

#[test]
fn pins_that_cannot_be_read_are_a_refusal() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    damage(&machine, store::PINS);
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.starts_with("the profile cannot be told for certain"));
}

#[test]
fn a_session_record_that_cannot_be_read_is_a_refusal() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    machine.set(KIRO_SESSION_ENV, SESSION);
    damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.starts_with("the profile cannot be told for certain"));
}

#[test]
fn a_calling_session_without_a_profile_gets_no_task_for_a_directory_that_has_one() {
    let mut machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let repo = machine.dir("work/repo");
    // The session was last seen where no rule and no pin gives a
    // profile; the task is asked for in a directory of `work`.
    called_from_session(&mut machine, |record| record.cwd = recorded(&elsewhere));
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(
        reason.starts_with("this kiro session has no profile, so it gets no task"),
        "{reason}"
    );
}
