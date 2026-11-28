//! The reading that follows from the logs and the calibration.

use super::*;

#[test]
fn a_pot_without_sessions_and_without_a_calibration_has_no_reading() {
    let machine = Machine::new();
    assert_eq!(machine.read_at(&pot(), now(), None), None);
}

#[test]
fn without_a_calibration_the_credits_of_the_utc_month_count_against_the_limit_of_the_pot() {
    let machine = Machine::new();
    let lines = [
        usage_line("2026-11-01T00:00:00.000Z", 0.25),
        other_line("2026-11-02T08:00:00.000Z"),
        usage_line("2026-11-27T22:49:22.345Z", 0.5),
    ];
    machine.write_log("workspace-a", "sess_1", &lines.concat());
    assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
}

#[test]
fn without_a_calibration_an_entry_of_the_month_before_is_not_counted() {
    let machine = Machine::new();
    let lines = [
        usage_line("2026-10-31T23:59:59.999Z", 0.25),
        usage_line("2026-11-01T00:00:00.000Z", 0.5),
    ];
    machine.write_log("workspace-a", "sess_1", &lines.concat());
    assert_eq!(machine.used(), 0.5 / POT_LIMIT);
}

#[test]
fn without_a_calibration_the_window_is_the_calendar_month_and_an_estimate() {
    let machine = Machine::new();
    machine.write_log("workspace-a", "sess_1", "");
    let reading = machine.read(&pot());
    let (start, reset) = (at("2026-11-01T00:00:00Z"), at("2026-12-01T00:00:00Z"));
    assert_eq!(month(&reading).resets_at, Some(reset));
    assert_eq!(month(&reading).length_secs, Some(reset - start));
    assert!(reading.estimate);
}

#[test]
fn a_reading_names_its_pot_its_source_its_time_and_the_month_window() {
    let machine = Machine::new();
    machine.write_log("workspace-a", "sess_1", "");
    let reading = machine.read(&pot());
    let named = (
        reading.pot.as_str(),
        reading.source.as_str(),
        reading.observed_at,
    );
    assert_eq!(named, (POT, "kiro-sessions", now()));
    assert_eq!(
        (month(&reading).name.as_str(), &reading.note),
        ("month", &None)
    );
}

#[test]
fn the_detail_states_the_count_with_one_decimal_and_a_whole_limit_without() {
    let machine = Machine::new();
    machine.write_log(
        "workspace-a",
        "sess_1",
        &usage_line("2026-11-27T22:49:22.345Z", 199.37),
    );
    let reading = machine.read(&pot());
    assert_eq!(
        month(&reading).detail.as_deref(),
        Some("199.4 of 1000 credits")
    );
}

#[test]
fn without_any_limit_the_reading_is_a_note_and_no_window() {
    let machine = Machine::new();
    machine.write_log(
        "workspace-a",
        "sess_1",
        &usage_line("2026-11-27T22:49:22.345Z", 199.37),
    );
    let reading = machine.read(&pot_with(""));
    let note = "199.4 credits used since 2026-11-01, limit unknown";
    assert_eq!(
        (reading.windows.len(), reading.note.as_deref()),
        (0, Some(note))
    );
    assert!(reading.estimate);
}

#[test]
fn entries_written_after_a_calibration_are_added_to_its_count() {
    let machine = Machine::new();
    machine.calibrate(&calibration());
    machine.write_log(
        "workspace-a",
        "sess_1",
        &usage_line("2026-11-27T23:00:01.000Z", 2.0),
    );
    assert_eq!(machine.used(), (199.37 + 2.0) / 10_000.0);
}

#[test]
fn entries_written_before_or_at_the_observation_are_in_the_calibration_already() {
    let machine = Machine::new();
    machine.calibrate(&calibration());
    let lines = [
        usage_line("2026-11-27T22:49:22.345Z", 0.25),
        usage_line("2026-11-27T23:00:00.999Z", 0.5),
    ];
    machine.write_log("workspace-a", "sess_1", &lines.concat());
    assert_eq!(machine.used(), 199.37 / 10_000.0);
}

#[test]
fn a_calibration_that_still_holds_gives_its_own_limit_reset_and_month() {
    let machine = Machine::new();
    machine.calibrate(&calibration());
    machine.write_log("workspace-a", "sess_1", "");
    let reading = machine.read(&pot());
    let (start, reset) = (at("2026-11-01T00:00:00Z"), at("2026-12-01T00:00:00Z"));
    let window = month(&reading);
    assert_eq!(
        (window.resets_at, window.length_secs),
        (Some(reset), Some(reset - start))
    );
    assert_eq!(window.detail.as_deref(), Some("199.4 of 10000 credits"));
    assert!(!reading.estimate);
}

#[test]
fn after_the_reset_of_a_calibration_the_logs_count_from_the_new_period_on() {
    let machine = Machine::new();
    machine.calibrate(&Calibration {
        resets_at: at("2026-10-01T00:00:00Z"),
        observed_at: at("2026-09-27T23:00:00Z"),
        ..calibration()
    });
    let lines = [
        usage_line("2026-10-31T23:59:59.000Z", 0.25),
        usage_line("2026-11-01T00:00:00.000Z", 0.5),
    ];
    machine.write_log("workspace-a", "sess_1", &lines.concat());
    // Neither the old count nor the limit of the pot: the plan's limit.
    assert_eq!(machine.used(), 0.5 / 10_000.0);
}

#[test]
fn after_the_reset_of_a_calibration_the_period_is_the_one_around_now_and_an_estimate() {
    let machine = Machine::new();
    machine.calibrate(&Calibration {
        resets_at: at("2026-10-01T00:00:00Z"),
        observed_at: at("2026-09-27T23:00:00Z"),
        ..calibration()
    });
    machine.write_log("workspace-a", "sess_1", "");
    let reading = machine.read(&pot());
    let (start, reset) = (at("2026-11-01T00:00:00Z"), at("2026-12-01T00:00:00Z"));
    let window = month(&reading);
    assert_eq!(
        (window.resets_at, window.length_secs),
        (Some(reset), Some(reset - start))
    );
    assert!(reading.estimate);
}

#[test]
fn a_stored_calibration_without_a_limit_is_not_used() {
    let machine = Machine::new();
    machine.calibrate(&Calibration {
        limit: 0.0,
        ..calibration()
    });
    machine.write_log(
        "workspace-a",
        "sess_1",
        &usage_line("2026-11-27T23:00:01.000Z", 2.0),
    );
    assert_eq!(machine.used(), 2.0 / POT_LIMIT);
}

#[test]
fn a_stored_calibration_with_a_time_outside_the_calendar_is_not_used() {
    let machine = Machine::new();
    machine.calibrate(&Calibration {
        resets_at: i64::MAX,
        ..calibration()
    });
    machine.write_log("workspace-a", "sess_1", "");
    assert!(machine.read(&pot()).estimate);
}

#[test]
fn absorbing_usage_stores_the_calibration_for_the_pot() {
    let machine = Machine::new();
    Kiro.absorb_usage(&pot(), USAGE_OUTPUT, &machine.ctx(now(), None))
        .unwrap();
    let stored: Option<Calibration> = machine.store.read(&calibration_key(POT)).unwrap();
    assert_eq!(stored, parse_usage(USAGE_OUTPUT, now()));
}

#[test]
fn absorbing_usage_returns_the_reading_that_follows_from_it() {
    let machine = Machine::new();
    machine.write_log("workspace-a", "sess_1", "");
    let ctx = machine.ctx(now(), None);
    let absorbed = Kiro.absorb_usage(&pot(), USAGE_OUTPUT, &ctx).unwrap();
    assert_eq!(absorbed, Kiro.read_usage(&pot(), &ctx).unwrap());
    let reading = absorbed.unwrap();
    assert_eq!(month(&reading).used, 199.37 / 10_000.0);
    assert!(!reading.estimate);
}

#[test]
fn a_calibration_gives_a_reading_where_the_client_has_no_sessions_yet() {
    let machine = Machine::new();
    let ctx = machine.ctx(now(), None);
    let reading = Kiro
        .absorb_usage(&pot(), USAGE_OUTPUT, &ctx)
        .unwrap()
        .unwrap();
    assert_eq!(month(&reading).used, 199.37 / 10_000.0);
}

#[test]
fn absorbing_text_without_usage_gives_nothing_and_stores_nothing() {
    let machine = Machine::new();
    machine.write_log("workspace-a", "sess_1", "");
    let ctx = machine.ctx(now(), None);
    let absorbed = Kiro
        .absorb_usage(&pot(), "error: not logged in\n", &ctx)
        .unwrap();
    assert_eq!(absorbed, None);
    let stored: Option<Calibration> = machine.store.read(&calibration_key(POT)).unwrap();
    assert_eq!(stored, None);
}
