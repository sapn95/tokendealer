//! The pot a task goes to.

use super::*;

/// A request from `cwd` that names a pot.
fn request_for_pot(cwd: &Path, pot: &str) -> RunRequest {
    RunRequest {
        pot: Some(pot.to_string()),
        ..request(cwd)
    }
}

#[test]
fn a_named_pot_must_exist() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let result = chosen(&machine, &request_for_pot(&repo, "kiro-hobby"));
    assert!(matches!(result, Err(Error::Usage(_))));
}

#[test]
fn a_named_pot_must_allow_the_profile() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request_for_pot(&repo, "claude-private")));
    let expected = "the pot claude-private is not for the profile work; the pots of work \
                        are: kiro-work, claude-work";
    assert_eq!(reason, expected);
}

/// The [`POTS`] with `kiro-work` closed to tasks.
fn pots_without_kiro_executor() -> String {
    POTS.replacen("reserve_percent = 10", "executor = false", 1)
}

#[test]
fn a_named_pot_must_be_an_executor() {
    let machine = Machine::new("", &pots_without_kiro_executor());
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request_for_pot(&repo, "kiro-work")));
    assert!(reason.starts_with("the pot kiro-work takes no tasks"));
}

#[test]
fn a_named_pot_may_be_metered() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let decision = chosen(&machine, &request_for_pot(&repo, "claude-work")).unwrap();
    assert_eq!(decision, goes_to("claude-work", "work"));
}

#[test]
fn a_named_pot_is_taken_whatever_it_has_left() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    kiro_has_used(&machine, 1.0);
    let decision = chosen(&machine, &request_for_pot(&repo, "kiro-work")).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_flat_pot_at_its_reserve_is_not_passed_over_for_a_metered_one() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    // 90% used leaves exactly the 10% reserve.
    kiro_has_used(&machine, 0.9);
    let reason = refusal(chosen(&machine, &request(&repo)));
    let expected = "no pot of the profile work can take a task now; the next one, kiro-work, \
                        resets in 3d 2h. Left out: claude-work (metered, and \
                        settings.run_metered is off); kiro-work (only the 10% reserve is left). \
                        Wait for the reset, or name a pot with --pot";
    assert_eq!(reason, expected);
}

#[test]
fn with_run_metered_a_metered_pot_takes_over_from_a_flat_one_at_its_reserve() {
    let machine = Machine::new("run_metered = true", POTS);
    let repo = machine.dir("work/repo");
    kiro_has_used(&machine, 0.9);
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("claude-work", "work"));
}

#[test]
fn a_flat_pot_goes_before_a_metered_one_even_with_run_metered() {
    let machine = Machine::new("run_metered = true", POTS);
    let repo = machine.dir("work/repo");
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_pot_whose_program_is_not_on_path_is_left_out() {
    let machine = Machine::new("run_metered = true", POTS);
    let repo = machine.dir("work/repo");
    let decision = chosen_with(&machine, &request(&repo), kiro_missing).unwrap();
    assert_eq!(decision, goes_to("claude-work", "work"));
}

#[test]
fn a_named_pot_whose_program_is_not_on_path_cannot_be_started() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let named = RunRequest {
        pot: Some("kiro-work".to_string()),
        ..request(&repo)
    };
    let checked = |find: ProgramFinder| {
        machine.with(|world| {
            let chosen = choose_with(world, &named, find)?;
            check_installed_with(world, &chosen, find)
        })
    };
    assert!(checked(all_installed).is_ok());
    match checked(kiro_missing) {
        Err(error @ Error::Client(_)) => {
            assert_eq!(error.to_string(), "client: example-kiro is not on PATH");
            assert_eq!(error.exit_code(), 5);
        }
        other => panic!("expected a client error, got {other:?}"),
    }
}

#[test]
fn a_pot_left_out_for_its_program_is_named_when_nothing_else_is_left() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen_with(&machine, &request(&repo), kiro_missing));
    let expected = "no pot of the profile work can take a task now; no reset is known. Left \
                        out: kiro-work (example-kiro is not on PATH); claude-work (metered, and \
                        settings.run_metered is off). Wait for the reset, or name a pot with \
                        --pot";
    assert_eq!(reason, expected);
}

#[test]
fn a_pot_that_takes_no_tasks_is_left_out_when_none_is_named() {
    let machine = Machine::new("", &pots_without_kiro_executor());
    let repo = machine.dir("work/repo");
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("Left out: kiro-work (takes no tasks);"));
}

#[test]
fn candidates_are_ranked_on_what_the_clients_say_now() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    // A second old, and still too old to decide where a task goes.
    let stored = reading("kiro-work", 1, vec![window("month", 0.5, IN_3D_2H)]);
    machine.store.put_reading(&stored).unwrap();
    kiro_has_used(&machine, 1.0);
    let reason = refusal(chosen(&machine, &request(&repo)));
    assert!(reason.contains("kiro-work (empty until the reset in 3d 2h)"));
}
