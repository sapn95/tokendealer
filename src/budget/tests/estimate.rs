//! What a run is expected to use.

use super::*;

/// The estimate of a run on `model`, with these runs before it, on a pot
/// that counts `unit` and whose calls cost two.
fn estimated(runs: &Ledger, model: Option<&str>, unit: Unit, models: &[Model]) -> Estimate {
    let budget = Budget::default();
    let scale = Scale {
        budget: &budget,
        unit,
        per_call: 2.0,
        models,
    };
    super::super::estimate::estimate(runs, &scale, model, NOW)
}

/// The estimate without history, in credits.
fn by_size(model: Option<&str>) -> f64 {
    estimated(&Ledger::default(), model, Unit::Credits, &[]).amount
}

#[test]
fn without_history_the_size_of_the_model_decides() {
    assert_eq!(by_size(None), 40.0);
    assert_eq!(by_size(Some("example-sonnet-1")), 40.0);
    assert_eq!(by_size(Some("example-haiku-1")), 40.0 * 0.33);
    assert_eq!(by_size(Some("example-opus-1")), 200.0);
}

#[test]
fn a_run_counted_in_requests_is_one_request_times_the_multiplier() {
    let requests = |model| estimated(&Ledger::default(), Some(model), Unit::Requests, &[]).amount;
    assert_eq!(requests("example-sonnet-1"), 1.0);
    assert_eq!(requests("example-haiku-1"), 0.33);
    assert_eq!(requests("example-opus-1"), 15.0);
}

#[test]
fn a_multiplier_the_client_states_wins_over_the_size() {
    let model = |id: &str, note: Option<&str>| Model {
        id: id.to_string(),
        note: note.map(str::to_string),
    };
    let models = [
        model("example-opus-1", Some("2.5x credits")),
        model("example-a", Some("default, 0.5x credits")),
        model("example-b", Some("new, no multiplier")),
        model("example-c", None),
        model("example-d", Some("0x credits")),
    ];
    let estimate = |id| estimated(&Ledger::default(), Some(id), Unit::Credits, &models).amount;
    assert_eq!(estimate("example-opus-1"), 100.0);
    assert_eq!(estimate("example-a"), 20.0);
    for id in ["example-b", "example-c", "example-d"] {
        assert_eq!(estimate(id), 40.0, "{id}");
    }
}

#[test]
fn the_last_five_measured_runs_on_the_model_decide_when_there_are_any() {
    let mut runs = vec![done("example-a", 900, 49.0)];
    runs.extend([4.0, 6.0, 5.0, 5.0, 5.0].map(|used| done("example-a", 60, used)));
    runs.push(done("example-b", 60, 40.0));
    let expected = Estimate {
        amount: 5.0,
        runs: 5,
    };
    let estimate = estimated(&ledger(runs), Some("example-a"), Unit::Credits, &[]);
    assert_eq!(estimate, expected);
}

#[test]
fn a_run_says_nothing_about_the_next_when_it_is_old_unmeasured_or_used_nothing() {
    let week = 7 * 86_400;
    let unmeasured = Run {
        used: None,
        ..done("example-a", 60, 0.0)
    };
    let runs = ledger([
        done("example-a", week + 1, 3.0),
        unmeasured,
        done("example-a", 60, 0.0),
        active("a", "example-a"),
    ]);
    assert_eq!(
        estimated(&runs, Some("example-a"), Unit::Credits, &[]).runs,
        0
    );
}

#[test]
fn a_run_that_was_ended_at_its_limit_counts_with_that_limit() {
    let runs = ledger([done("example-a", 60, 80.0)]);
    let estimate = estimated(&runs, Some("example-a"), Unit::Credits, &[]);
    assert_eq!(estimate.amount, 50.0);
}

#[test]
fn a_run_of_six_days_ago_still_says_something_about_the_next() {
    let runs = ledger([done("example-a", 6 * 86_400, 3.0)]);
    let estimate = estimated(&runs, Some("example-a"), Unit::Credits, &[]);
    assert_eq!((estimate.amount, estimate.runs), (3.0, 1));
}
