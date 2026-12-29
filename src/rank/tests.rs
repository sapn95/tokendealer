use super::*;
use crate::clients::ClientKind;
use crate::quota::Window;

/// The instant the tests call "now"; any value far from zero will do.
const NOW: Unix = 1_800_000_000;

/// A day in seconds.
const DAY: i64 = 86_400;

/// A week, the length of every timed window in the fixtures.
const WEEK: i64 = 7 * DAY;

/// A flat pot of priority zero without a reserve. Every field is spelled
/// out because `Config::parse` is not what these tests are about.
fn pot(id: &str) -> Pot {
    Pot {
        id: id.to_string(),
        client: ClientKind::Kiro,
        profiles: vec!["work".to_string()],
        label: None,
        cost: Cost::Flat,
        priority: 0,
        reserve_percent: 0,
        limit: None,
        budget: None,
        home: None,
        when_env: BTreeMap::new(),
        env: BTreeMap::new(),
        env_pass: Vec::new(),
        args: Vec::new(),
        read_tools: Vec::new(),
        executor: true,
        require: Vec::new(),
    }
}

/// A week-long window that has used `used` and resets `resets_in` seconds
/// after [`NOW`].
fn window(used: f64, resets_in: i64) -> Window {
    Window {
        name: "7d".to_string(),
        used,
        resets_at: Some(NOW + resets_in),
        length_secs: Some(WEEK),
        detail: None,
    }
}

/// A window that has used `used` and says nothing about time, as a client
/// reports it that knows a count but not the reset.
fn untimed(used: f64) -> Window {
    Window {
        name: "month".to_string(),
        used,
        resets_at: None,
        length_secs: None,
        detail: None,
    }
}

/// A reading for `pot_id` with these windows.
fn reading(pot_id: &str, windows: Vec<Window>) -> Reading {
    Reading {
        pot: pot_id.to_string(),
        observed_at: NOW,
        source: "example-source".to_string(),
        estimate: false,
        windows,
        note: None,
    }
}

/// Readings by pot id, the shape [`rank`] takes.
fn by_pot(readings: Vec<Reading>) -> BTreeMap<String, Reading> {
    readings
        .into_iter()
        .map(|reading| (reading.pot.clone(), reading))
        .collect()
}

/// The ids of `ranked`, in order.
fn ids(ranked: &[Ranked]) -> Vec<String> {
    ranked.iter().map(|entry| entry.pot.id.clone()).collect()
}

/// Rank a single pot against one optional reading and return its entry.
fn rank_one<'a>(pot: &'a Pot, reading: Option<Reading>) -> Ranked<'a> {
    let readings = by_pot(reading.into_iter().collect());
    rank(&[pot], &readings, NOW).remove(0)
}

#[test]
fn a_pot_without_a_reading_is_unknown() {
    let pot = pot("kiro-work");
    assert_eq!(rank_one(&pot, None).state, State::Unknown);
}

#[test]
fn a_pot_whose_reading_has_no_windows_is_unknown() {
    let pot = pot("kiro-work");
    let bare = reading("kiro-work", Vec::new());
    assert_eq!(rank_one(&pot, Some(bare)).state, State::Unknown);
}

#[test]
fn a_pot_with_nothing_left_is_exhausted() {
    let pot = pot("kiro-work");
    let empty = reading("kiro-work", vec![window(1.0, DAY)]);
    assert_eq!(rank_one(&pot, Some(empty)).state, State::Exhausted);
}

#[test]
fn a_pot_with_nothing_left_is_exhausted_even_with_a_reserve() {
    let pot = Pot {
        reserve_percent: 10,
        ..pot("kiro-work")
    };
    let empty = reading("kiro-work", vec![window(1.2, DAY)]);
    assert_eq!(rank_one(&pot, Some(empty)).state, State::Exhausted);
}

#[test]
fn a_pot_exactly_at_its_reserve_is_reserved() {
    let pot = Pot {
        reserve_percent: 5,
        ..pot("kiro-work")
    };
    // 95% used leaves exactly the 5% reserve.
    let used = 1.0 - f64::from(pot.reserve_percent) / 100.0;
    let at_reserve = reading("kiro-work", vec![window(used, DAY)]);
    assert_eq!(rank_one(&pot, Some(at_reserve)).state, State::Reserved);
}

#[test]
fn a_pot_below_its_reserve_is_reserved() {
    let pot = Pot {
        reserve_percent: 5,
        ..pot("kiro-work")
    };
    let below = reading("kiro-work", vec![window(0.98, DAY)]);
    assert_eq!(rank_one(&pot, Some(below)).state, State::Reserved);
}

#[test]
fn a_pot_just_above_its_reserve_is_ready() {
    let pot = Pot {
        reserve_percent: 5,
        ..pot("kiro-work")
    };
    let above = reading("kiro-work", vec![window(0.94, DAY)]);
    assert_eq!(rank_one(&pot, Some(above)).state, State::Ready);
}

#[test]
fn a_pot_without_a_reserve_is_ready_down_to_the_last_percent() {
    let pot = pot("kiro-work");
    let nearly_empty = reading("kiro-work", vec![window(0.99, DAY)]);
    assert_eq!(rank_one(&pot, Some(nearly_empty)).state, State::Ready);
}

#[test]
fn only_ready_and_unknown_pots_may_take_work() {
    let usable: Vec<State> = [
        State::Ready,
        State::Unknown,
        State::Reserved,
        State::Exhausted,
    ]
    .into_iter()
    .filter(|state| state.usable())
    .collect();
    assert_eq!(usable, [State::Ready, State::Unknown]);
}

#[test]
fn an_entry_carries_the_numbers_of_its_reading() {
    let pot = pot("kiro-work");
    let reading = reading("kiro-work", vec![window(0.4, WEEK / 2)]);
    let entry = rank_one(&pot, Some(reading.clone()));
    assert_eq!(entry.left, reading.left(NOW));
    assert_eq!(entry.pressure, reading.pressure(NOW));
    assert_eq!(entry.resets_at, Some(NOW + WEEK / 2));
}

#[test]
fn an_unknown_pot_carries_no_numbers() {
    let pot = pot("kiro-work");
    let entry = rank_one(&pot, None);
    assert_eq!(
        (entry.left, entry.pressure, entry.resets_at),
        (None, None, None)
    );
}

#[test]
fn a_reading_is_matched_to_its_pot_by_id() {
    let (first, second) = (pot("kiro-work"), pot("copilot-work"));
    let readings = by_pot(vec![reading("copilot-work", vec![window(1.0, DAY)])]);
    let ranked = rank(&[&first, &second], &readings, NOW);
    let states: Vec<(String, State)> = ranked
        .iter()
        .map(|entry| (entry.pot.id.clone(), entry.state))
        .collect();
    assert_eq!(
        states,
        [
            ("kiro-work".to_string(), State::Unknown),
            ("copilot-work".to_string(), State::Exhausted),
        ]
    );
}

#[test]
fn a_usable_pot_goes_before_one_that_is_not() {
    let (empty, ready) = (pot("empty"), pot("ready"));
    let readings = by_pot(vec![
        reading("empty", vec![window(1.0, DAY)]),
        reading("ready", vec![window(0.5, DAY)]),
    ]);
    let ranked = rank(&[&empty, &ready], &readings, NOW);
    assert_eq!(ids(&ranked), ["ready", "empty"]);
}

#[test]
fn usable_goes_before_priority() {
    let empty = Pot {
        priority: 9,
        ..pot("empty")
    };
    let ready = pot("ready");
    let readings = by_pot(vec![
        reading("empty", vec![window(1.0, DAY)]),
        reading("ready", vec![window(0.5, DAY)]),
    ]);
    let ranked = rank(&[&empty, &ready], &readings, NOW);
    assert_eq!(ids(&ranked), ["ready", "empty"]);
}

#[test]
fn a_higher_priority_goes_first() {
    let low = pot("low");
    let high = Pot {
        priority: 1,
        ..pot("high")
    };
    let ranked = rank(&[&low, &high], &BTreeMap::new(), NOW);
    assert_eq!(ids(&ranked), ["high", "low"]);
}

#[test]
fn a_flat_pot_goes_before_a_metered_one() {
    let metered = Pot {
        cost: Cost::Metered,
        ..pot("metered")
    };
    let flat = pot("flat");
    let ranked = rank(&[&metered, &flat], &BTreeMap::new(), NOW);
    assert_eq!(ids(&ranked), ["flat", "metered"]);
}

#[test]
fn priority_goes_before_cost() {
    let flat = pot("flat");
    let favourite = Pot {
        priority: 1,
        cost: Cost::Metered,
        ..pot("favourite")
    };
    let ranked = rank(&[&flat, &favourite], &BTreeMap::new(), NOW);
    assert_eq!(ids(&ranked), ["favourite", "flat"]);
}

#[test]
fn a_higher_pressure_goes_first() {
    let (calm, urgent) = (pot("calm"), pot("urgent"));
    // The same time is left in both; the fuller pot loses more at the reset.
    let readings = by_pot(vec![
        reading("calm", vec![window(0.7, DAY)]),
        reading("urgent", vec![window(0.1, DAY)]),
    ]);
    let ranked = rank(&[&calm, &urgent], &readings, NOW);
    assert_eq!(ids(&ranked), ["urgent", "calm"]);
}

#[test]
fn a_week_about_to_expire_unused_goes_before_a_month_with_weeks_to_go() {
    let (monthly, weekly) = (pot("kiro-private"), pot("claude-private"));
    let hour = 3_600;
    // claude-private, as Claude Code reports it at the start of work:
    //   5h window, 1% used, 4.5 of 5 hours left:
    //     0.99 / (4.5 / 5) = 0.99 / 0.9 = 1.1, not running hot.
    //   7d window, 20% used, 10 of 168 hours left:
    //     0.80 / (10 / 168) = 0.80 / 0.0595 = 13.44.
    //   Nothing runs hot, so the longest window counts: 13.44.
    // kiro-private: a month of 30 days, 10% used, 21 days left:
    //     0.90 / (21 / 30) = 0.90 / 0.7 = 1.29.
    // 13.44 is above 1.29, so most of a paid week is used before a month
    // that has three weeks to go.
    let five_hours = Window {
        name: "5h".to_string(),
        length_secs: Some(5 * hour),
        ..window(0.01, 5 * hour * 9 / 10)
    };
    let week = window(0.2, 10 * hour);
    let month = Window {
        name: "month".to_string(),
        length_secs: Some(30 * DAY),
        ..window(0.1, 21 * DAY)
    };
    let expected = week.pressure(NOW);
    let readings = by_pot(vec![
        reading("kiro-private", vec![month]),
        reading("claude-private", vec![five_hours, week]),
    ]);
    let ranked = rank(&[&monthly, &weekly], &readings, NOW);
    assert_eq!(ids(&ranked), ["claude-private", "kiro-private"]);
    assert_eq!(ranked.first().and_then(|entry| entry.pressure), expected);
}

#[test]
fn a_pot_whose_only_window_has_passed_its_reset_counts_as_on_pace() {
    let (behind, renewed, ahead) = (pot("behind"), pot("renewed"), pot("ahead"));
    let readings = by_pot(vec![
        // Half the time left: pressure 0.4 and 1.6.
        reading("behind", vec![window(0.8, WEEK / 2)]),
        reading("renewed", vec![window(0.8, -DAY)]),
        reading("ahead", vec![window(0.2, WEEK / 2)]),
    ]);
    let ranked = rank(&[&behind, &renewed, &ahead], &readings, NOW);
    assert_eq!(ids(&ranked), ["ahead", "renewed", "behind"]);
    let renewed = ranked.iter().find(|entry| entry.pot.id == "renewed");
    assert_eq!(renewed.map(|entry| entry.pressure), Some(None));
}

#[test]
fn cost_goes_before_pressure() {
    let urgent = Pot {
        cost: Cost::Metered,
        ..pot("urgent")
    };
    let calm = pot("calm");
    // Half the week is left in both: pressure 1.6 against 0.4.
    let readings = by_pot(vec![
        reading("urgent", vec![window(0.2, WEEK / 2)]),
        reading("calm", vec![window(0.8, WEEK / 2)]),
    ]);
    let ranked = rank(&[&urgent, &calm], &readings, NOW);
    assert_eq!(ids(&ranked), ["calm", "urgent"]);
}

#[test]
fn an_unknown_pressure_counts_as_one() {
    let (behind, untimed_pot, ahead) = (pot("behind"), pot("untimed"), pot("ahead"));
    let readings = by_pot(vec![
        // Half the time left: pressure 0.4 and 1.6.
        reading("behind", vec![window(0.8, WEEK / 2)]),
        reading("untimed", vec![untimed(0.5)]),
        reading("ahead", vec![window(0.2, WEEK / 2)]),
    ]);
    let ranked = rank(&[&behind, &untimed_pot, &ahead], &readings, NOW);
    assert_eq!(ids(&ranked), ["ahead", "untimed", "behind"]);
}

#[test]
fn an_unknown_pot_goes_before_a_ready_one_that_is_running_hot() {
    let (hot, unknown) = (pot("hot"), pot("unknown"));
    // Half the week is left but only a fifth of the quota: pressure 0.4,
    // below the 1.0 a pot without a reading is given.
    let readings = by_pot(vec![reading("hot", vec![window(0.8, WEEK / 2)])]);
    let ranked = rank(&[&hot, &unknown], &readings, NOW);
    assert_eq!(ids(&ranked), ["unknown", "hot"]);
}

#[test]
fn a_ready_pot_that_would_let_quota_expire_goes_before_an_unknown_one() {
    let (unknown, ahead) = (pot("unknown"), pot("ahead"));
    // Half the week is left and four fifths of the quota: pressure 1.6.
    let readings = by_pot(vec![reading("ahead", vec![window(0.2, WEEK / 2)])]);
    let ranked = rank(&[&unknown, &ahead], &readings, NOW);
    assert_eq!(ids(&ranked), ["ahead", "unknown"]);
}

#[test]
fn a_ready_pot_goes_before_an_unknown_one_of_equal_pressure() {
    let (unknown, ready) = (pot("unknown"), pot("ready"));
    // Half the week and half the quota are left: pressure exactly 1.0,
    // the same as the unknown pot is given, so only the state can decide.
    let on_pace = reading("ready", vec![window(0.5, WEEK / 2)]);
    assert_eq!(on_pace.pressure(NOW), Some(NEUTRAL_PRESSURE));
    let ranked = rank(&[&unknown, &ready], &by_pot(vec![on_pace]), NOW);
    assert_eq!(ids(&ranked), ["ready", "unknown"]);
}

#[test]
fn pots_that_tie_keep_their_position() {
    let (first, second, third) = (pot("zulu"), pot("alpha"), pot("mike"));
    let ranked = rank(&[&first, &second, &third], &BTreeMap::new(), NOW);
    assert_eq!(ids(&ranked), ["zulu", "alpha", "mike"]);
    let reversed = rank(&[&third, &second, &first], &BTreeMap::new(), NOW);
    assert_eq!(ids(&reversed), ["mike", "alpha", "zulu"]);
}

#[test]
fn unusable_pots_are_ordered_by_reset_soonest_first() {
    let (late, soon) = (pot("late"), pot("soon"));
    let readings = by_pot(vec![
        reading("late", vec![window(1.0, 3 * DAY)]),
        reading("soon", vec![window(1.0, DAY)]),
    ]);
    let ranked = rank(&[&late, &soon], &readings, NOW);
    assert_eq!(ids(&ranked), ["soon", "late"]);
}

#[test]
fn an_unusable_pot_of_unknown_reset_goes_last() {
    let (open_ended, timed) = (pot("open-ended"), pot("timed"));
    let readings = by_pot(vec![
        reading("open-ended", vec![untimed(1.0)]),
        reading("timed", vec![window(1.0, 6 * DAY)]),
    ]);
    let ranked = rank(&[&open_ended, &timed], &readings, NOW);
    assert_eq!(ids(&ranked), ["timed", "open-ended"]);
}

#[test]
fn the_reset_does_not_order_usable_pots() {
    let (late, soon) = (pot("late"), pot("soon"));
    // The same share of time and quota is left in both, so the pressure is
    // equal and only the position can decide.
    let late_window = Window {
        length_secs: Some(2 * WEEK),
        ..window(0.5, WEEK)
    };
    let readings = by_pot(vec![
        reading("late", vec![late_window]),
        reading("soon", vec![window(0.5, WEEK / 2)]),
    ]);
    let ranked = rank(&[&late, &soon], &readings, NOW);
    assert_eq!(ids(&ranked), ["late", "soon"]);
}

#[test]
fn many_pots_come_out_in_the_documented_order() {
    // Every timed window is a week long, and those of the usable pots
    // have half their time left, so a pressure is twice the share left.
    // The pots, in the order expected:
    //
    //  1. favourite        priority 5, metered, unknown: priority is
    //                      looked at before cost, pressure and state.
    //  2. urgent           flat, ready; 10% used: pressure 0.9 / 0.5 =
    //                      1.8, the highest among the flat pots.
    //  3. untimed          flat, ready; no reset known, so its pressure
    //                      counts as 1.0. It ties with `fresh` on
    //                      pressure, and ready goes before unknown.
    //  4. fresh            flat, unknown: pressure counts as 1.0. It
    //                      stands before `untimed` in the input, so the
    //                      position cannot be what puts it behind.
    //  5. calm             flat, ready; 60% used: pressure 0.4 / 0.5 =
    //                      0.8. Known to be running hot, so it follows
    //                      the pot nothing is known about.
    //  6. metered-ready    metered, ready, pressure 1.8: cost is looked at
    //                      before pressure, so it follows all flat pots.
    //  7. metered-fresh    metered, unknown: pressure counts as 1.0.
    //  8. metered-hot      metered, ready; 70% used: pressure 0.3 / 0.5 =
    //                      0.6, behind the unknown metered pot.
    //  9. reserved         10% reserve, 95% used, resets in 2 days: not
    //                      usable, the soonest reset of those.
    // 10. empty-late       exhausted, resets in 5 days.
    // 11. empty-open       exhausted, reset unknown: last.
    let favourite = Pot {
        priority: 5,
        cost: Cost::Metered,
        ..pot("favourite")
    };
    let urgent = pot("urgent");
    let untimed_pot = pot("untimed");
    let calm = pot("calm");
    let fresh = pot("fresh");
    let metered = |id: &str| Pot {
        cost: Cost::Metered,
        ..pot(id)
    };
    let metered_ready = metered("metered-ready");
    let metered_fresh = metered("metered-fresh");
    let metered_hot = metered("metered-hot");
    let reserved = Pot {
        reserve_percent: 10,
        ..pot("reserved")
    };
    let empty_late = pot("empty-late");
    let empty_open = pot("empty-open");
    let readings = by_pot(vec![
        reading("urgent", vec![window(0.1, WEEK / 2)]),
        reading("untimed", vec![untimed(0.3)]),
        reading("calm", vec![window(0.6, WEEK / 2)]),
        reading("metered-ready", vec![window(0.1, WEEK / 2)]),
        reading("metered-hot", vec![window(0.7, WEEK / 2)]),
        reading("reserved", vec![window(0.95, 2 * DAY)]),
        reading("empty-late", vec![window(1.0, 5 * DAY)]),
        reading("empty-open", vec![untimed(1.0)]),
    ]);
    let shuffled = [
        &empty_open,
        &metered_hot,
        &metered_fresh,
        &calm,
        &empty_late,
        &favourite,
        &fresh,
        &reserved,
        &urgent,
        &metered_ready,
        &untimed_pot,
    ];
    let ranked = rank(&shuffled, &readings, NOW);
    assert_eq!(
        ids(&ranked),
        [
            "favourite",
            "urgent",
            "untimed",
            "fresh",
            "calm",
            "metered-ready",
            "metered-fresh",
            "metered-hot",
            "reserved",
            "empty-late",
            "empty-open",
        ]
    );
}

#[test]
fn the_best_pot_is_the_first_usable_one() {
    let (empty, ready) = (pot("empty"), pot("ready"));
    let readings = by_pot(vec![reading("empty", vec![window(1.0, DAY)])]);
    let ranked = rank(&[&empty, &ready], &readings, NOW);
    assert_eq!(
        best(&ranked).map(|entry| entry.pot.id.as_str()),
        Some("ready")
    );
}

#[test]
fn there_is_no_best_pot_when_none_is_usable() {
    let empty = pot("empty");
    let readings = by_pot(vec![reading("empty", vec![window(1.0, DAY)])]);
    assert_eq!(best(&rank(&[&empty], &readings, NOW)), None);
}

#[test]
fn a_ready_pot_says_what_is_left_and_when_it_resets() {
    let pot = pot("kiro-work");
    let resets_in = 3 * DAY + 2 * 3_600;
    let nearly_full = reading("kiro-work", vec![window(0.02, resets_in)]);
    assert_eq!(
        rank_one(&pot, Some(nearly_full)).reason,
        format!("98% left, resets in {}", time::human_duration(resets_in))
    );
}

#[test]
fn a_ready_pot_of_unknown_reset_says_only_what_is_left() {
    let pot = pot("kiro-work");
    let open_ended = reading("kiro-work", vec![untimed(0.25)]);
    assert_eq!(rank_one(&pot, Some(open_ended)).reason, "75% left");
}

#[test]
fn an_unknown_pot_says_that_nothing_is_known() {
    let pot = pot("kiro-work");
    assert_eq!(rank_one(&pot, None).reason, "nothing known yet");
}

#[test]
fn a_reserved_pot_names_its_reserve() {
    let pot = Pot {
        reserve_percent: 5,
        ..pot("kiro-work")
    };
    let low = reading("kiro-work", vec![window(0.97, DAY)]);
    assert_eq!(
        rank_one(&pot, Some(low)).reason,
        "only the 5% reserve is left"
    );
}

#[test]
fn an_exhausted_pot_says_when_it_comes_back() {
    let pot = pot("kiro-work");
    let resets_in = 2 * 3_600 + 10 * 60;
    let empty = reading("kiro-work", vec![window(1.0, resets_in)]);
    assert_eq!(
        rank_one(&pot, Some(empty)).reason,
        format!(
            "empty until the reset in {}",
            time::human_duration(resets_in)
        )
    );
}

#[test]
fn an_exhausted_pot_of_unknown_reset_says_so() {
    let pot = pot("kiro-work");
    let empty = reading("kiro-work", vec![untimed(1.0)]);
    assert_eq!(rank_one(&pot, Some(empty)).reason, "empty, reset unknown");
}

#[test]
fn a_metered_pot_says_so_first() {
    let pot = Pot {
        cost: Cost::Metered,
        ..pot("claude-work")
    };
    assert_eq!(rank_one(&pot, None).reason, "metered, nothing known yet");
    let half = reading("claude-work", vec![untimed(0.5)]);
    assert_eq!(rank_one(&pot, Some(half)).reason, "metered, 50% left");
}

#[test]
fn the_share_left_is_rounded_half_up_to_a_whole_percent() {
    let pot = pot("kiro-work");
    // An eighth left is 12.5%, which binary floating point holds exactly.
    let reasons: Vec<String> = [0.016, 0.875, 0.0]
        .into_iter()
        .map(|used| rank_one(&pot, Some(reading("kiro-work", vec![untimed(used)]))).reason)
        .collect();
    // 98.4% rounds down, 12.5% rounds up, and nothing used is all of it.
    assert_eq!(reasons, ["98% left", "13% left", "100% left"]);
}

#[test]
fn the_same_input_gives_the_same_reasons() {
    let (first, second) = (pot("kiro-work"), pot("copilot-work"));
    let readings = by_pot(vec![reading("kiro-work", vec![window(0.3, DAY)])]);
    let once = rank(&[&first, &second], &readings, NOW);
    let again = rank(&[&first, &second], &readings, NOW);
    assert_eq!(once, again);
}
