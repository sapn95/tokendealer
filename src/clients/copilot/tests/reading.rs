//! The reading that follows from the logs of a month.

use super::*;

#[test]
fn without_a_session_state_directory_there_is_no_reading() {
    let machine = Machine::new();
    fs::create_dir_all(machine.home().join(DEFAULT_HOME)).unwrap();
    assert_eq!(machine.usage(&credit_pot(), None), None);
}

#[test]
fn a_session_state_without_sessions_reads_as_nothing_used() {
    let machine = Machine::new();
    fs::create_dir_all(machine.sessions()).unwrap();
    assert_eq!(machine.share(), 0.0);
}

#[test]
fn a_session_state_that_cannot_be_listed_is_an_io_error_naming_it() {
    let machine = Machine::new();
    fs::create_dir_all(machine.home().join(DEFAULT_HOME)).unwrap();
    // A file where the directory should be: it is there, and has no listing.
    fs::write(machine.sessions(), "").unwrap();
    let ctx = SourceCtx {
        store: &machine.store,
        home: &machine.home(),
        now: now(),
        max_bytes: None,
    };
    let error = Copilot.read_usage(&credit_pot(), &ctx).unwrap_err();
    assert!(matches!(error, Error::Io { path, .. } if path == machine.sessions()));
}

#[test]
fn a_session_counts_with_the_highest_totals_any_of_its_lines_state() {
    let machine = Machine::new();
    let lines = [
        checkpoint(THIS_MONTH, CREDIT, 1),
        checkpoint(THIS_MONTH, 3 * CREDIT, 2),
        checkpoint(THIS_MONTH, 2 * CREDIT, 2),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(3.0));
}

#[test]
fn the_usage_of_the_month_is_the_sum_over_its_sessions() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[shutdown(THIS_MONTH, 4 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(3.0 + 4.0));
}

#[test]
fn a_session_of_an_earlier_month_does_not_count() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(LAST_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(4.0));
}

#[test]
fn a_session_that_goes_on_in_a_later_month_counts_there_with_what_it_added_only() {
    let machine = Machine::new();
    let lines = [
        checkpoint(LAST_MONTH, 3 * CREDIT, 1),
        checkpoint(THIS_MONTH, 5 * CREDIT, 2),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(5.0 - 3.0));
}

#[test]
fn a_session_resumed_in_a_later_month_leaves_its_premium_requests_in_the_earlier_one() {
    let machine = Machine::new();
    // A long session of last month, closed, and one more request today.
    let lines = [
        checkpoint(LAST_MONTH, 40 * CREDIT, 200),
        shutdown(LAST_MONTH, 40 * CREDIT, 200),
        checkpoint(THIS_MONTH, 41 * CREDIT, 201),
    ];
    machine.write_log(SESSION, &lines);
    let reading = machine.usage(&request_pot(), None).unwrap();
    assert_eq!(reading.windows[0].used, (201.0 - 200.0) / REQUEST_LIMIT);
}

#[test]
fn what_a_session_adds_in_a_month_is_measured_from_what_it_had_reached_before_it() {
    let machine = Machine::new();
    let lines = [
        checkpoint("2026-09-30T08:00:00.000Z", CREDIT, 1),
        checkpoint(LAST_MONTH, 3 * CREDIT, 2),
        checkpoint(THIS_MONTH, 4 * CREDIT, 3),
        checkpoint(THIS_MONTH, 6 * CREDIT, 4),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(6.0 - 3.0));
}

#[test]
fn a_session_killed_in_the_middle_of_a_turn_counts_with_the_records_of_its_calls() {
    let machine = Machine::new();
    // No checkpoint follows: the turn never reached its end.
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        agent_call(THIS_MONTH, 2 * CREDIT),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(1.0 + 2.0));
}

#[test]
fn the_checkpoint_of_a_turn_does_not_count_the_records_of_that_turn_again() {
    let machine = Machine::new();
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        agent_call(THIS_MONTH, 2 * CREDIT),
        checkpoint(THIS_MONTH, 3 * CREDIT, 1),
        shutdown(THIS_MONTH, 3 * CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(3.0));
}

#[test]
fn the_records_of_an_open_turn_count_on_top_of_the_turns_before_it() {
    let machine = Machine::new();
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        checkpoint(THIS_MONTH, CREDIT, 1),
        user_call(THIS_MONTH, 2 * CREDIT),
        agent_call(THIS_MONTH, 4 * CREDIT),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(1.0 + 2.0 + 4.0));
}

#[test]
fn a_checkpoint_that_states_more_than_the_records_add_up_to_is_believed() {
    let machine = Machine::new();
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        checkpoint(THIS_MONTH, 5 * CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(5.0));
}

#[test]
fn only_a_call_the_user_started_is_a_premium_request() {
    let machine = Machine::new();
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        agent_call(THIS_MONTH, CREDIT),
        agent_call(THIS_MONTH, CREDIT),
        user_call(THIS_MONTH, CREDIT),
    ];
    machine.write_log(SESSION, &lines);
    let reading = machine.usage(&request_pot(), None).unwrap();
    assert_eq!(reading.windows[0].used, (1.0 + 1.0) / REQUEST_LIMIT);
}

#[test]
fn the_premium_requests_of_a_call_are_its_cost() {
    let machine = Machine::new();
    // A model that is billed at a third of a request.
    let line = usage_record(THIS_MONTH, CREDIT, 0.33, "user");
    machine.write_log(SESSION, &[line]);
    let reading = machine.usage(&request_pot(), None).unwrap();
    assert_eq!(reading.windows[0].used, 0.33 / REQUEST_LIMIT);
}

#[test]
fn the_records_of_a_session_of_last_month_do_not_count() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[user_call(LAST_MONTH, 3 * CREDIT)]);
    machine.write_log(OTHER_SESSION, &[user_call(THIS_MONTH, 4 * CREDIT)]);
    assert_eq!(machine.share(), of_limit(4.0));
}

#[test]
fn totals_stated_again_stay_with_the_line_that_stated_them_first() {
    let machine = Machine::new();
    // The session used everything last month and was only closed in this one.
    let lines = [
        checkpoint(LAST_MONTH, 3 * CREDIT, 1),
        shutdown(THIS_MONTH, 3 * CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), 0.0);
}

#[test]
fn the_window_counts_premium_requests_when_the_limit_names_them() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 7 * CREDIT, 12)]);
    let reading = machine.usage(&request_pot(), None).unwrap();
    assert_eq!(reading.windows[0].used, 12.0 / REQUEST_LIMIT);
    assert_eq!(
        reading.windows[0].detail.as_deref(),
        Some("12.0 of 300 requests")
    );
}

#[test]
fn the_window_counts_credits_when_the_limit_names_them() {
    let machine = Machine::new();
    let nano = 80_388_000;
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, nano, 12)]);
    let reading = machine.usage(&credit_pot(), None).unwrap();
    assert_eq!(
        reading.windows[0].used,
        nano as f64 / NANO_PER_CREDIT / CREDIT_LIMIT
    );
    assert_eq!(
        reading.windows[0].detail.as_deref(),
        Some("0.1 of 1000 credits")
    );
}

#[test]
fn the_one_window_is_the_utc_month_and_resets_at_the_start_of_the_next() {
    let machine = Machine::new();
    fs::create_dir_all(machine.sessions()).unwrap();
    let reading = machine.usage(&request_pot(), None).unwrap();
    let (start, end) = (
        instant("2026-11-01T00:00:00Z"),
        instant("2026-12-01T00:00:00Z"),
    );
    assert_eq!(reading.windows.len(), 1);
    let window = &reading.windows[0];
    assert_eq!(window.name, "month");
    assert_eq!(window.resets_at, Some(end));
    assert_eq!(window.length_secs, Some(end - start));
    assert_eq!(reading.note, None);
}

#[test]
fn without_a_limit_the_reading_has_no_window_and_a_note_with_both_counts() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 80_388_000, 1)]);
    let reading = machine.usage(&pot(""), None).unwrap();
    assert_eq!(reading.windows, []);
    assert_eq!(
        reading.note.as_deref(),
        Some("0.1 credits and 1 premium requests used since 2026-11-01, limit unknown")
    );
}

#[test]
fn a_reading_is_an_estimate_from_the_session_logs_as_of_now() {
    let machine = Machine::new();
    fs::create_dir_all(machine.sessions()).unwrap();
    let reading = machine.usage(&credit_pot(), None).unwrap();
    assert_eq!(
        (reading.pot.as_str(), reading.source.as_str()),
        ("copilot-work", "copilot-sessions")
    );
    assert!(reading.estimate);
    assert_eq!(reading.observed_at, now());
}

#[test]
fn the_logs_are_those_of_the_pots_own_directory() {
    let machine = Machine::new();
    // The default directory holds a session of another account.
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    let own = machine.home().join(".copilot-work").join(SESSION_STATE);
    fs::create_dir_all(own.join(SESSION)).unwrap();
    let line = checkpoint(THIS_MONTH, 9 * CREDIT, 12);
    fs::write(own.join(SESSION).join(EVENT_LOG), text(&[line])).unwrap();
    let pot = pot("home = \"~/.copilot-work\"");
    assert_eq!(
        machine.usage(&pot, None).unwrap().note.as_deref(),
        Some("9.0 credits and 12 premium requests used since 2026-11-01, limit unknown")
    );
}

/// The last second of the day before [`now`].
fn before_midnight() -> String {
    time::format_rfc3339(time::day_start(now()) - 1)
}

/// What the tally of `pot` says on `machine`.
fn tally_of(machine: &Machine, pot: &Pot) -> crate::clients::Tally {
    let ctx = SourceCtx {
        store: &machine.store,
        home: &machine.home(),
        now: now(),
        max_bytes: None,
    };
    Copilot.tally(pot, &ctx).unwrap().unwrap()
}

#[test]
fn the_day_counts_only_what_a_session_added_since_midnight() {
    let machine = Machine::new();
    let lines = [
        checkpoint(&before_midnight(), 30 * CREDIT, 2),
        checkpoint(&time::format_rfc3339(now()), 42 * CREDIT, 5),
    ];
    machine.write_log(SESSION, &lines);
    let yesterday = [checkpoint(&before_midnight(), 7 * CREDIT, 1)];
    machine.write_log(OTHER_SESSION, &yesterday);
    let tally = tally_of(&machine, &credit_pot());
    assert_eq!((tally.used, tally.today), (49.0, 12.0));
    assert_eq!(tally.limit, Some(CREDIT_LIMIT));
    assert_eq!(tally.runs_missing_from, None);
    assert_eq!(tally_of(&machine, &request_pot()).today, 3.0);
}

#[test]
fn a_cache_from_before_the_day_was_kept_is_filled_from_the_logs_again() {
    let machine = Machine::new();
    let lines = [
        checkpoint(&before_midnight(), 30 * CREDIT, 2),
        checkpoint(&time::format_rfc3339(now()), 42 * CREDIT, 5),
    ];
    machine.write_log(SESSION, &lines);
    let pot = credit_pot();
    tally_of(&machine, &pot);
    let mut old = machine.cache(&pot);
    old.version = 0;
    for log in old.logs.values_mut() {
        log.before_day_credits = 0.0;
    }
    machine.store.write(&scan_key(&pot.id), &old).unwrap();
    assert_eq!(tally_of(&machine, &pot).today, 12.0);
}

/// What a run that was given the session `session` has used.
fn run_usage(machine: &Machine, pot: &Pot, session: &str) -> Option<crate::clients::RunUsage> {
    let run = crate::clients::RunKey {
        session,
        started: now(),
        cwd: home(),
        own: None,
        claimed: &[],
    };
    Copilot.run_usage(pot, &machine.home(), &run)
}

#[test]
fn a_run_has_used_what_its_own_session_states() {
    let machine = Machine::new();
    machine.write_log(
        SESSION,
        &[
            user_call(THIS_MONTH, 3 * CREDIT),
            agent_call(THIS_MONTH, 2 * CREDIT),
        ],
    );
    machine.write_log(OTHER_SESSION, &[user_call(THIS_MONTH, 90 * CREDIT)]);
    let usage = run_usage(&machine, &credit_pot(), SESSION).unwrap();
    assert_eq!((usage.amount, usage.session.as_str()), (Some(5.0), SESSION));
    let usage = run_usage(&machine, &request_pot(), SESSION).unwrap();
    assert_eq!(usage.amount, Some(1.0));
}

#[test]
fn a_run_without_a_log_has_no_usage() {
    assert_eq!(run_usage(&Machine::new(), &credit_pot(), SESSION), None);
}

#[test]
fn an_old_cache_keeps_a_deleted_log_for_the_month_and_for_no_day() {
    for noted_as_gone in [true, false] {
        let machine = Machine::new();
        let line = checkpoint(&time::format_rfc3339(now()), 42 * CREDIT, 5);
        machine.write_log(SESSION, &[line]);
        let pot = credit_pot();
        tally_of(&machine, &pot);
        fs::remove_file(machine.log(SESSION)).unwrap();
        let mut old = machine.cache(&pot);
        old.version = 0;
        for log in old.logs.values_mut() {
            log.gone = noted_as_gone;
        }
        machine.store.write(&scan_key(&pot.id), &old).unwrap();
        let tally = tally_of(&machine, &pot);
        assert_eq!((tally.used, tally.today), (42.0, 0.0), "{noted_as_gone}");
    }
}

#[test]
fn a_run_whose_log_cannot_be_read_has_a_session_and_no_amount() {
    let machine = Machine::new();
    // A directory where the log should be.
    fs::create_dir_all(machine.log(SESSION)).unwrap();
    let usage = run_usage(&machine, &credit_pot(), SESSION).unwrap();
    assert_eq!(usage.amount, None);
}
