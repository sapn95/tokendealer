//! The limits of a pot and the decision about a run.

use super::*;

/// Limits nothing in these tests reaches.
const WIDE: Limits = Limits {
    per_run: 1_000.0,
    per_hour: Some(1_000.0),
    per_day: Some(1_000.0),
    expensive_per_day: 1_000.0,
    period: Some(1_000.0),
};

/// A run on `example-a` that is expected to use ten, on a pot of two slots.
const ASKED: Asked<'static> = Asked {
    model: Some("example-a"),
    expensive: false,
    estimate: 10.0,
    slots: 2,
};

/// Nothing used yet.
const NOTHING: Settled = Settled {
    today: 0.0,
    period: 0.0,
};

/// The limits of `pot` when its client counts `tally`.
fn limits_of(pot: &Pot, tally: Option<&Tally>) -> Limits {
    let budget = pot.guarded_by().unwrap();
    let used = settled(tally, &Ledger::default(), NOW);
    super::super::limits::limits(pot, &budget, tally, used, NOW)
}

/// The reason in a refusal.
fn refused(verdict: Verdict) -> String {
    match verdict {
        Verdict::Refuse(why) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The reason in a wait.
fn waiting(verdict: Verdict) -> String {
    match verdict {
        Verdict::Wait(why) => why,
        other => panic!("expected a wait, got {other:?}"),
    }
}

#[test]
fn the_day_gets_what_the_month_had_left_this_morning_per_working_day() {
    let limits = limits_of(&pot(COPILOT), Some(&tally(120.0, 40.0)));
    assert_eq!(limits.per_day, Some(920.0 / 23.0));
    assert_eq!(limits.per_run, 50.0);
    // A quarter of the day would not hold a single run.
    assert_eq!(limits.per_hour, Some(50.0));
    assert_eq!(limits.expensive_per_day, 100.0);
    assert_eq!(limits.period, Some(1000.0));
}

#[test]
fn a_reserve_is_taken_off_the_quota_first() {
    let text = COPILOT.replace("limit =", "reserve_percent = 10\nlimit =");
    let limits = limits_of(&pot(&text), Some(&tally(0.0, 0.0)));
    assert_eq!(limits.period, Some(900.0));
    assert_eq!(limits.per_day, Some(900.0 / 23.0));
}

#[test]
fn an_amount_in_the_budget_wins_over_what_follows_from_the_quota() {
    let budget = "[pot.budget]\nmax_per_run = 5\nmax_per_hour = 6\nmax_per_day = 7\n\
                  max_expensive_per_day = 8";
    let limits = limits_of(&pot(&format!("{COPILOT}{budget}")), Some(&tally(0.0, 0.0)));
    let expected = Limits {
        per_run: 5.0,
        per_hour: Some(6.0),
        per_day: Some(7.0),
        expensive_per_day: 8.0,
        period: Some(1000.0),
    };
    assert_eq!(limits, expected);
}

#[test]
fn without_a_known_quota_only_a_run_and_the_expensive_models_are_limited() {
    let text = COPILOT.replace("limit = { amount = 1000 }", "");
    let limits = limits_of(&pot(&text), None);
    let expected = Limits {
        per_run: 100.0,
        per_hour: None,
        per_day: None,
        expensive_per_day: 100.0,
        period: None,
    };
    assert_eq!(limits, expected);
}

#[test]
fn a_small_quota_still_holds_an_ordinary_run() {
    let credits = COPILOT.replace("1000", "100");
    assert_eq!(limits_of(&pot(&credits), None).per_run, 30.0);
    let requests = COPILOT.replace("1000", "10, unit = \"requests\"");
    assert_eq!(limits_of(&pot(&requests), None).per_run, 1.0);
}

#[test]
fn the_slots_are_one_on_copilot_four_on_kiro_or_what_the_budget_says() {
    let slots = |pot: &Pot| super::super::limits::slots(pot, &pot.guarded_by().unwrap());
    assert_eq!(slots(&pot(COPILOT)), 1);
    assert_eq!(slots(&pot(&COPILOT.replace("\"copilot\"", "\"kiro\""))), 4);
    let two = format!("{COPILOT}[pot.budget]\nmax_parallel = 2");
    assert_eq!(slots(&pot(&two)), 2);
}

#[test]
fn runs_the_client_counts_itself_are_not_counted_twice() {
    let runs = ledger([done("example-a", 60, 30.0)]);
    let used = settled(Some(&tally(100.0, 40.0)), &runs, NOW);
    assert_eq!((used.today, used.period), (40.0, 100.0));
    // The client's log of the run is gone: the ledger still knows of it.
    let used = settled(Some(&tally(100.0, 5.0)), &runs, NOW);
    assert_eq!(used.today, 30.0);
}

#[test]
fn runs_that_are_missing_from_the_clients_count_are_added() {
    let missing = Tally {
        runs_missing_from: Some(NOW - 100),
        ..tally(100.0, 40.0)
    };
    let runs = ledger([done("example-a", 200, 7.0), done("example-a", 60, 30.0)]);
    let used = settled(Some(&missing), &runs, NOW);
    assert_eq!((used.today, used.period), (77.0, 130.0));
}

#[test]
fn without_a_count_of_the_client_the_ledger_is_all_there_is() {
    let yesterday = done("example-a", 86_400, 5.0);
    let used = settled(None, &ledger([yesterday, done("example-a", 60, 3.0)]), NOW);
    // The day before 1 December is in another month.
    assert_eq!((used.today, used.period), (3.0, 3.0));
}

#[test]
fn a_run_that_fits_may_use_what_the_tightest_limit_has_left() {
    let decided = |limits: &Limits| decide(&ASKED, limits, NOTHING, &Ledger::default(), NOW);
    let per_run = Limits {
        per_run: 50.0,
        ..WIDE
    };
    assert_eq!(decided(&per_run), Verdict::Admit(50.0));
    let per_day = Limits {
        per_day: Some(20.0),
        ..per_run
    };
    assert_eq!(decided(&per_day), Verdict::Admit(20.0));
}

#[test]
fn an_estimate_on_the_limit_fits_and_one_above_it_does_not() {
    let limits = |per_run| Limits { per_run, ..WIDE };
    let decided = |per_run| decide(&ASKED, &limits(per_run), NOTHING, &Ledger::default(), NOW);
    assert_eq!(decided(10.0), Verdict::Admit(10.0));
    let why = refused(decided(9.9));
    assert_eq!(why, "it would use about 10, and one run may use 9.9");
}

#[test]
fn each_limit_refuses_a_run_it_has_no_room_for() {
    let expensive = Run {
        expensive: true,
        ..done("example-a", 60, 95.0)
    };
    let used = ledger([expensive]);
    let settled = Settled {
        today: 95.0,
        period: 95.0,
    };
    let asked = Asked {
        expensive: true,
        ..ASKED
    };
    let tight = Some(100.0);
    let cases = [
        (
            "the period",
            Limits {
                period: tight,
                ..WIDE
            },
        ),
        (
            "today",
            Limits {
                per_day: tight,
                ..WIDE
            },
        ),
        (
            "sixty minutes",
            Limits {
                per_hour: tight,
                ..WIDE
            },
        ),
        (
            "expensive models today",
            Limits {
                expensive_per_day: 100.0,
                ..WIDE
            },
        ),
    ];
    for (what, limits) in cases {
        let why = refused(decide(&asked, &limits, settled, &used, NOW));
        let expected = format!("it would use about 10, and 5 of the 100 for {what} are left");
        assert_eq!(why, expected);
    }
}

#[test]
fn the_allowance_of_the_expensive_models_does_not_hold_a_cheap_run() {
    let limits = Limits {
        expensive_per_day: 1.0,
        ..WIDE
    };
    let verdict = decide(&ASKED, &limits, NOTHING, &Ledger::default(), NOW);
    assert_eq!(verdict, Verdict::Admit(1_000.0));
}

#[test]
fn a_run_waits_while_every_slot_is_taken() {
    let runs = ledger([
        done("example-a", 60, 5.0),
        active("a", "example-a"),
        active("b", "example-a"),
    ]);
    let why = waiting(decide(&ASKED, &WIDE, NOTHING, &runs, NOW));
    assert_eq!(why, "2 of 2 runs at a time are under way");
}

#[test]
fn a_run_waits_until_the_first_one_on_its_model_is_measured() {
    let verdict = |runs: Ledger| decide(&ASKED, &WIDE, NOTHING, &runs, NOW);
    let why = waiting(verdict(ledger([active("a", "example-a")])));
    assert!(why.starts_with("the first run on this model"), "{why}");
    // One on another model, one that is an hour old and one that used
    // nothing say nothing about it.
    let useless = [
        done("example-b", 60, 5.0),
        done("example-a", HOUR + 1, 5.0),
        done("example-a", 60, 0.0),
    ];
    for run in useless {
        waiting(verdict(ledger([run, active("a", "example-a")])));
    }
    let measured = ledger([done("example-a", 60, 5.0), active("a", "example-a")]);
    assert_eq!(verdict(measured), Verdict::Admit(945.0));
}

#[test]
fn a_run_waits_when_only_the_runs_under_way_stand_in_its_way() {
    let runs = ledger([done("example-a", 60, 5.0), active("a", "example-a")]);
    let limits = Limits {
        per_hour: Some(20.0),
        ..WIDE
    };
    let why = waiting(decide(&ASKED, &limits, NOTHING, &runs, NOW));
    assert!(why.ends_with("what is left for sixty minutes"), "{why}");
}

#[test]
fn a_run_that_ended_more_than_an_hour_ago_leaves_the_hour_alone() {
    let limits = Limits {
        per_hour: Some(20.0),
        ..WIDE
    };
    let runs = ledger([done("example-a", HOUR + 1, 15.0)]);
    let verdict = decide(&ASKED, &limits, NOTHING, &runs, NOW);
    assert_eq!(verdict, Verdict::Admit(20.0));
}

#[test]
fn the_day_is_spread_over_what_is_left_after_the_days_before() {
    // 300 used before today, none today: 700 for 23 working days.
    let limits = limits_of(&pot(COPILOT), Some(&tally(300.0, 0.0)));
    assert_eq!(limits.per_day, Some(700.0 / 23.0));
    let wide = COPILOT.replace("1000", "100000");
    let quota = Tally {
        limit: Some(100_000.0),
        ..tally(0.0, 0.0)
    };
    let limits = limits_of(&pot(&wide), Some(&quota));
    assert_eq!(limits.per_run, 5_000.0);
    assert_eq!(limits.per_hour, Some(5_000.0));
}

#[test]
fn an_hour_gets_a_quarter_of_the_day_when_that_holds_a_run() {
    let text = format!("{COPILOT}[pot.budget]\nmax_per_run = 5\nmax_per_day = 80");
    let limits = limits_of(&pot(&text), Some(&tally(0.0, 0.0)));
    assert_eq!(limits.per_hour, Some(20.0));
}

#[test]
fn a_run_beside_another_gets_what_that_one_may_not_use() {
    let limits = Limits {
        per_day: Some(100.0),
        ..WIDE
    };
    let cap_beside = |cap: f64| {
        let running = Run {
            cap,
            ..active("a", "example-a")
        };
        let runs = ledger([done("example-a", 60, 5.0), running]);
        decide(&ASKED, &limits, NOTHING, &runs, NOW)
    };
    assert_eq!(cap_beside(60.0), Verdict::Admit(40.0));
    // Never less than it is expected to use.
    assert_eq!(cap_beside(100.0), Verdict::Admit(10.0));
}

#[test]
fn a_cheap_run_does_not_take_from_the_allowance_of_an_expensive_one() {
    let limits = Limits {
        expensive_per_day: 50.0,
        ..WIDE
    };
    let asked = Asked {
        expensive: true,
        ..ASKED
    };
    let runs = ledger([done("example-a", 60, 5.0), active("a", "example-b")]);
    let verdict = decide(&asked, &limits, NOTHING, &runs, NOW);
    assert_eq!(verdict, Verdict::Admit(50.0));
}

#[test]
fn a_run_the_client_does_not_know_of_counts_for_the_period_too() {
    let runs = ledger([done("example-a", 60, 30.0)]);
    let used = settled(Some(&tally(10.0, 0.0)), &runs, NOW);
    assert_eq!((used.today, used.period), (30.0, 30.0));
}
