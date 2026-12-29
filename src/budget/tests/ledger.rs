//! What the runs of a pot add up to.

use super::*;

#[test]
fn a_run_counts_with_its_estimate_until_its_cost_is_known() {
    let unknown = Run {
        used: None,
        ..done("example-a", 60, 0.0)
    };
    let runs = ledger([
        done("example-a", 60, 4.0),
        unknown,
        active("a", "example-a"),
    ]);
    assert_eq!(runs.ended_since(NOW - HOUR), 14.0);
    assert_eq!(runs.reserved(), 10.0);
}

#[test]
fn a_run_that_ended_before_the_hour_is_not_in_it() {
    let runs = ledger([
        done("example-a", HOUR + 1, 4.0),
        done("example-a", HOUR, 3.0),
    ]);
    assert_eq!(runs.ended_since(NOW - HOUR), 3.0);
}

#[test]
fn the_expensive_runs_are_counted_apart() {
    let expensive = |run: Run| Run {
        expensive: true,
        ..run
    };
    let runs = ledger([
        done("example-a", 60, 4.0),
        expensive(done("example-b", 60, 20.0)),
        expensive(done("example-b", 86_400, 30.0)),
        expensive(active("b", "example-b")),
    ]);
    assert_eq!(runs.expensive_today(NOW), 20.0);
    assert_eq!(runs.expensive_reserved(), 10.0);
}

#[test]
fn the_end_of_a_run_is_noted_once() {
    let mut runs = ledger([active("a", "example-a")]);
    runs.settle("a", NOW, Some(3.0));
    // Whoever finds the process gone a moment later changes nothing.
    runs.settle("a", NOW + 5, None);
    let run = &runs.runs[0];
    assert_eq!((run.ended, run.used), (Some(NOW), Some(3.0)));
}

#[test]
fn old_runs_are_forgotten_and_a_run_under_way_never_is() {
    let old = done("example-a", 40 * 86_400, 1.0);
    let started_long_ago = Run {
        started: 0,
        ..active("a", "example-a")
    };
    let mut runs = ledger([old, started_long_ago.clone(), done("example-a", 60, 2.0)]);
    runs.forget(NOW);
    assert_eq!(runs.runs, [started_long_ago, done("example-a", 60, 2.0)]);
}

#[test]
fn a_ledger_holds_a_thousand_runs_and_drops_the_oldest_ended_ones() {
    let first = active("first", "example-a");
    let many = (0..1_005).map(|n| done("example-a", 105_000 - n, 1.0));
    let mut runs = ledger(std::iter::once(first.clone()).chain(many));
    runs.forget(NOW);
    assert_eq!(runs.runs.len(), 1_000);
    assert_eq!(runs.runs[0], first);
    assert_eq!(runs.runs.last(), Some(&done("example-a", 103_996, 1.0)));
}

#[test]
fn every_pot_has_a_ledger_of_its_own() {
    assert_eq!(ledger_key("copilot-work"), "spend/copilot-work.json");
    assert_ne!(ledger_key("copilot-work"), ledger_key("kiro-work"));
}

#[test]
fn the_runs_of_a_whole_month_are_kept() {
    let mut runs = ledger([done("example-a", 34 * 86_400, 1.0)]);
    runs.forget(NOW);
    assert_eq!(runs.runs.len(), 1);
}

#[test]
fn a_session_belongs_to_the_run_that_claimed_it_first() {
    let mut runs = ledger([active("a", "example-a"), active("b", "example-a")]);
    assert!(runs.claim("a", "session-1"));
    assert!(!runs.claim("b", "session-1"));
    assert!(runs.claim("b", "session-2"));
    assert!(runs.claim("a", "session-1"));
    assert_eq!(runs.claimed_beside("a"), ["session-2"]);
}

#[test]
fn a_run_of_today_is_never_dropped_for_want_of_room() {
    let mut runs = ledger((0..1_005).map(|_| done("example-a", 60, 1.0)));
    runs.forget(NOW);
    assert_eq!(runs.ended_since(time::day_start(NOW)), 1_005.0);
}
