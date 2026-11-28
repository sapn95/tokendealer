//! The period a reading is about.

use super::*;

#[test]
fn one_calendar_month_before_a_january_reset_is_the_first_of_december() {
    let before = month_before(at("2027-01-01T00:00:00Z"));
    assert_eq!(before, at("2026-12-01T00:00:00Z"));
}

#[test]
fn a_reset_inside_a_month_keeps_its_day_and_hour_a_month_earlier() {
    let before = month_before(at("2026-12-15T12:00:00Z"));
    assert_eq!(before, at("2026-11-15T12:00:00Z"));
}

#[test]
fn a_passed_reset_on_a_month_start_gives_the_calendar_month_of_now() {
    let around = period_around(at("2026-09-01T00:00:00Z"), now());
    assert_eq!(
        around,
        (time::month_start(now()), time::next_month_start(now()))
    );
}

#[test]
fn a_passed_reset_is_advanced_to_the_latest_one_that_is_not_after_now() {
    let reset = at("2026-09-15T00:00:00Z");
    let (november, december) = (at("2026-11-15T00:00:00Z"), at("2026-12-15T00:00:00Z"));
    assert_eq!(
        period_around(reset, november - 1).0,
        at("2026-10-15T00:00:00Z")
    );
    assert_eq!(period_around(reset, november), (november, december));
    assert_eq!(period_around(reset, december - 1), (november, december));
}

#[test]
fn periods_of_a_reset_late_in_a_month_follow_each_other_without_a_gap() {
    let reset = at("2026-01-31T00:00:00Z");
    let mut start = reset;
    for _ in 0..24 {
        let (found, end) = period_around(reset, start);
        assert_eq!(found, start, "{}", time::format_date(start));
        assert_eq!(period_around(reset, end - 1), (start, end));
        start = end;
    }
    // Two years of periods end two years after the first reset.
    assert_eq!(start, at("2028-01-31T00:00:00Z"));
}
