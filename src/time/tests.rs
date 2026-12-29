use super::*;

/// One day of the test calendar: year, month, day and its midnight.
type Day = (i64, i64, i64, Unix);

/// Every day from 1970-01-01 to 2100-12-31 with its midnight, found by
/// counting days one at a time. The counting shares nothing with the
/// algorithms under test, so it can serve as their reference.
fn calendar() -> Vec<Day> {
    let mut days = Vec::new();
    let mut midnight: Unix = 0;
    for year in 1970..=2100 {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let lengths = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        for (month, length) in (1..).zip(lengths) {
            for day in 1..=length {
                days.push((year, month, day, midnight));
                midnight += 24 * 60 * 60;
            }
        }
    }
    days
}

/// Times of day, in seconds, that touch every field and both ends of a day.
const TIMES_OF_DAY: [i64; 7] = [0, 1, 59, 60, 3_599, 12 * 3_600 + 34 * 60 + 56, DAY - 1];

#[test]
fn the_test_calendar_ends_on_the_last_day_of_2100() {
    let days = calendar();
    let leap_days = (1970..=2100)
        .filter(|year| year % 4 == 0 && *year != 2100)
        .count();
    assert_eq!(days.len(), 131 * 365 + leap_days);
    assert_eq!(
        days.last().map(|&(year, month, day, _)| (year, month, day)),
        Some((2100, 12, 31))
    );
}

#[test]
fn now_is_the_system_clock_in_whole_seconds() {
    let clock = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let before = i64::try_from(clock()).unwrap();
    let now = now();
    let after = i64::try_from(clock()).unwrap();
    assert!((before..=after).contains(&now));
}

#[test]
fn a_date_is_formatted_as_year_month_and_day_with_leading_zeros() {
    for (year, month, day, midnight) in calendar() {
        assert_eq!(
            format_date(midnight),
            format!("{year:04}-{month:02}-{day:02}")
        );
    }
}

#[test]
fn a_date_has_no_time_of_day() {
    let midnight = parse_date("2026-12-01").unwrap();
    assert_eq!(format_date(midnight + DAY - 1), "2026-12-01");
}

#[test]
fn a_formatted_date_parses_back_to_the_same_instant() {
    for (_, _, _, midnight) in calendar() {
        assert_eq!(parse_date(&format_date(midnight)), Some(midnight));
    }
}

#[test]
fn a_formatted_timestamp_parses_back_to_the_same_instant() {
    for (_, _, _, midnight) in calendar() {
        for time_of_day in TIMES_OF_DAY {
            let instant = midnight + time_of_day;
            assert_eq!(parse_rfc3339(&format_rfc3339(instant)), Some(instant));
        }
    }
}

#[test]
fn a_timestamp_is_formatted_as_date_and_time_in_utc() {
    let midnight = parse_date("2026-12-01").unwrap();
    let instant = midnight + 7 * 3_600 + 8 * 60 + 9;
    assert_eq!(format_rfc3339(midnight), "2026-12-01T00:00:00Z");
    assert_eq!(format_rfc3339(instant), "2026-12-01T07:08:09Z");
}

#[test]
fn the_epoch_is_time_zero() {
    assert_eq!(parse_date("1970-01-01"), Some(0));
    assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(format_rfc3339(0), "1970-01-01T00:00:00Z");
}

#[test]
fn a_timestamp_in_utc_is_its_date_plus_its_time_of_day() {
    let midnight = parse_date("2026-11-27").unwrap();
    assert_eq!(
        parse_rfc3339("2026-11-27T22:49:22Z"),
        Some(midnight + 22 * 3_600 + 49 * 60 + 22)
    );
}

#[test]
fn year_month_names_the_calendar_month() {
    for (year, month, _, midnight) in calendar() {
        let expected = (i32::try_from(year).unwrap(), u32::try_from(month).unwrap());
        assert_eq!(year_month(midnight), expected);
        assert_eq!(year_month(midnight + DAY - 1), expected);
    }
}

#[test]
fn month_start_is_midnight_on_the_first_of_the_same_month() {
    let mut first_of_month = 0;
    for (_, _, day, midnight) in calendar() {
        if day == 1 {
            first_of_month = midnight;
        }
        assert_eq!(month_start(midnight), first_of_month);
        assert_eq!(month_start(midnight + DAY - 1), first_of_month);
    }
}

#[test]
fn next_month_start_is_the_first_month_start_after_the_instant() {
    for (_, _, _, midnight) in calendar() {
        for instant in [midnight, midnight + DAY - 1] {
            let next = next_month_start(instant);
            assert!(instant < next);
            assert_eq!(month_start(next), next);
            assert_eq!(month_start(next - 1), month_start(instant));
        }
    }
}

#[test]
fn the_month_after_december_is_january_of_the_next_year() {
    let new_year = parse_date("2027-01-01").unwrap();
    assert_eq!(next_month_start(new_year - 1), new_year);
    assert_eq!(year_month(new_year - 1), (2026, 12));
    assert_eq!(year_month(new_year), (2027, 1));
}

#[test]
fn february_has_29_days_in_a_leap_year_only() {
    let days_in_february = |year: i32| {
        let february = parse_date(&format!("{year}-02-01")).unwrap();
        (next_month_start(february) - month_start(february)) / DAY
    };
    assert_eq!(days_in_february(2023), 28);
    assert_eq!(days_in_february(2024), 29);
}

#[test]
fn a_century_year_is_a_leap_year_only_every_400_years() {
    assert_eq!(parse_date("2100-02-29"), None);
    assert_eq!(
        parse_date("2000-02-29"),
        parse_date("2000-03-01").map(|march| march - DAY)
    );
}

#[test]
fn a_positive_offset_is_ahead_of_utc() {
    assert_eq!(
        parse_rfc3339("2026-11-27T23:49:22+01:00"),
        parse_rfc3339("2026-11-27T22:49:22Z")
    );
}

#[test]
fn a_negative_offset_is_behind_utc() {
    assert_eq!(
        parse_rfc3339("2026-11-27T14:49:22-08:00"),
        parse_rfc3339("2026-11-27T22:49:22Z")
    );
}

#[test]
fn an_offset_counts_its_minutes() {
    assert_eq!(
        parse_rfc3339("2026-11-28T04:34:22+05:45"),
        parse_rfc3339("2026-11-27T22:49:22Z")
    );
}

#[test]
fn an_offset_can_move_the_instant_to_another_day() {
    assert_eq!(
        parse_rfc3339("2027-01-01T00:30:00+01:00"),
        parse_date("2027-01-01").map(|midnight| midnight - 30 * 60)
    );
}

#[test]
fn the_date_separator_and_the_utc_zone_may_be_lower_case() {
    let expected = parse_rfc3339("2026-11-27T22:49:22Z");
    assert!(expected.is_some());
    assert_eq!(parse_rfc3339("2026-11-27t22:49:22Z"), expected);
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22z"), expected);
}

#[test]
fn a_fraction_of_a_second_is_dropped() {
    let expected = parse_rfc3339("2026-11-27T22:49:22Z");
    assert!(expected.is_some());
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22.345Z"), expected);
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22.999999999Z"), expected);
    assert_eq!(
        parse_rfc3339("2026-11-27T23:49:22.5+01:00"),
        parse_rfc3339("2026-11-27T22:49:22Z")
    );
}

#[test]
fn a_fraction_needs_at_least_one_digit() {
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22.Z"), None);
}

#[test]
fn a_leap_second_counts_as_the_second_after_it() {
    assert_eq!(
        parse_rfc3339("2016-12-31T23:59:60Z"),
        parse_date("2017-01-01")
    );
}

#[test]
fn month_13_is_refused() {
    assert_eq!(parse_rfc3339("2026-13-01T00:00:00Z"), None);
    assert_eq!(parse_date("2026-13-01"), None);
}

#[test]
fn month_zero_is_refused() {
    assert_eq!(parse_date("2026-00-01"), None);
}

#[test]
fn day_zero_is_refused() {
    assert_eq!(parse_date("2026-11-00"), None);
}

#[test]
fn a_day_past_the_end_of_its_month_is_refused() {
    assert_eq!(parse_rfc3339("2026-02-30T00:00:00Z"), None);
    assert_eq!(parse_date("2026-02-30"), None);
    assert_eq!(parse_date("2026-04-31"), None);
    assert_eq!(parse_date("2026-12-32"), None);
}

#[test]
fn the_29th_of_february_exists_in_a_leap_year_only() {
    assert_eq!(parse_rfc3339("2026-02-29T00:00:00Z"), None);
    assert_eq!(parse_date("2026-02-29"), None);
    assert_eq!(
        parse_date("2028-02-29"),
        parse_date("2028-03-01").map(|march| march - DAY)
    );
}

#[test]
fn hour_24_is_refused() {
    assert_eq!(parse_rfc3339("2026-11-27T24:00:00Z"), None);
}

#[test]
fn minute_60_is_refused() {
    assert_eq!(parse_rfc3339("2026-11-27T22:60:00Z"), None);
}

#[test]
fn second_61_is_refused() {
    assert_eq!(parse_rfc3339("2026-11-27T22:49:61Z"), None);
}

#[test]
fn a_timestamp_without_a_zone_is_refused() {
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22"), None);
}

#[test]
fn an_offset_past_a_day_or_an_hour_is_refused() {
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22+24:00"), None);
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22+01:60"), None);
}

#[test]
fn an_offset_without_a_colon_is_refused() {
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22+0100"), None);
}

#[test]
fn text_after_a_timestamp_is_refused() {
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22Z "), None);
    assert_eq!(parse_rfc3339("2026-11-27T22:49:22+01:00x"), None);
}

#[test]
fn text_before_a_timestamp_is_refused() {
    assert_eq!(parse_rfc3339(" 2026-11-27T22:49:22Z"), None);
}

#[test]
fn text_after_a_date_is_refused() {
    assert_eq!(parse_date("2026-12-01 "), None);
    assert_eq!(parse_date("2026-12-01T00:00:00Z"), None);
}

#[test]
fn empty_text_is_refused() {
    assert_eq!(parse_rfc3339(""), None);
    assert_eq!(parse_date(""), None);
}

#[test]
fn a_date_alone_is_not_a_timestamp() {
    assert_eq!(parse_rfc3339("2026-11-27"), None);
}

#[test]
fn a_space_between_date_and_time_is_refused() {
    assert_eq!(parse_rfc3339("2026-11-27 22:49:22Z"), None);
}

#[test]
fn a_field_of_the_wrong_width_is_refused() {
    assert_eq!(parse_date("26-12-01"), None);
    assert_eq!(parse_date("2026-12-1"), None);
    assert_eq!(parse_rfc3339("2026-11-27T22:49:2Z"), None);
}

#[test]
fn a_sign_in_place_of_a_digit_is_refused() {
    assert_eq!(parse_date("+026-12-01"), None);
    assert_eq!(parse_date("2026-+2-01"), None);
}

#[test]
fn digits_of_another_script_are_refused() {
    // Full-width digits, as an input method for Japanese produces them.
    assert_eq!(parse_date("２０２６-12-01"), None);
    assert_eq!(parse_date("2026-12-0１"), None);
}

#[test]
fn a_time_before_1970_is_the_instant_that_many_seconds_earlier() {
    assert_eq!(format_rfc3339(-1), "1969-12-31T23:59:59Z");
    assert_eq!(parse_rfc3339("1969-12-31T23:59:59Z"), Some(-1));
    assert_eq!(parse_date("1969-12-31"), Some(-DAY));
    assert_eq!(format_date(-DAY), "1969-12-31");
}

#[test]
fn a_time_before_1970_belongs_to_the_month_it_falls_in() {
    let december = parse_date("1969-12-01").unwrap();
    assert_eq!(year_month(-1), (1969, 12));
    assert_eq!(month_start(-1), december);
    assert_eq!(next_month_start(-1), 0);
}

#[test]
fn the_calendar_covers_the_years_0000_to_9999() {
    assert_eq!(format_rfc3339(FIRST), "0000-01-01T00:00:00Z");
    assert_eq!(format_rfc3339(LAST), "9999-12-31T23:59:59Z");
    assert_eq!(parse_rfc3339("0000-01-01T00:00:00Z"), Some(FIRST));
    assert_eq!(parse_rfc3339("9999-12-31T23:59:59Z"), Some(LAST));
}

#[test]
fn a_time_outside_the_calendar_is_read_as_its_nearest_end() {
    assert_eq!(format_rfc3339(i64::MIN), format_rfc3339(FIRST));
    assert_eq!(format_rfc3339(i64::MAX), format_rfc3339(LAST));
    assert_eq!(format_date(i64::MAX), format_date(LAST));
    assert_eq!(year_month(i64::MIN), (0, 1));
    assert_eq!(year_month(i64::MAX), (9999, 12));
    assert_eq!(month_start(i64::MIN), FIRST);
    assert_eq!(next_month_start(i64::MAX), LAST + 1);
}

#[test]
fn an_offset_that_leaves_the_calendar_is_refused() {
    assert_eq!(parse_rfc3339("0000-01-01T00:00:00+00:01"), None);
    assert_eq!(parse_rfc3339("9999-12-31T23:59:59-00:01"), None);
}

#[test]
fn a_span_is_shown_in_its_two_largest_units() {
    let (minute, hour, day) = (60, 3_600, DAY);
    assert_eq!(human_duration(3 * day + 2 * hour), "3d 2h");
    assert_eq!(human_duration(2 * hour + 10 * minute), "2h 10m");
    assert_eq!(human_duration(45 * minute), "45m");
    assert_eq!(human_duration(30), "30s");
    assert_eq!(human_duration(5 * minute + 7), "5m 7s");
}

#[test]
fn a_span_drops_everything_below_its_two_largest_units() {
    let (minute, hour, day) = (60, 3_600, DAY);
    assert_eq!(human_duration(day + hour + minute + 1), "1d 1h");
    assert_eq!(human_duration(2 * hour - 1), "1h 59m");
}

#[test]
fn a_span_does_not_show_a_second_unit_of_zero() {
    let (minute, hour, day) = (60, 3_600, DAY);
    assert_eq!(human_duration(3 * day), "3d");
    assert_eq!(human_duration(3 * day + 5 * minute), "3d");
    assert_eq!(human_duration(hour + 59), "1h");
}

#[test]
fn a_zero_span_is_now() {
    assert_eq!(human_duration(0), "now");
}

#[test]
fn a_negative_span_is_now() {
    assert_eq!(human_duration(-1), "now");
    assert_eq!(human_duration(i64::MIN), "now");
}

#[test]
fn the_longest_span_is_shown_in_days_and_hours() {
    let (days, hours) = (i64::MAX / DAY, i64::MAX % DAY / 3_600);
    assert_eq!(human_duration(i64::MAX), format!("{days}d {hours}h"));
}

#[test]
fn a_day_starts_at_midnight_utc() {
    let noon = parse_rfc3339("2026-12-01T12:34:56Z").unwrap();
    let midnight = parse_rfc3339("2026-12-01T00:00:00Z").unwrap();
    assert_eq!(day_start(noon), midnight);
    assert_eq!(day_start(midnight), midnight);
}

/// The working days left from noon of one day to midnight of another.
fn days_left(from: &str, end: &str) -> u32 {
    let now = parse_rfc3339(&format!("{from}T12:00:00Z")).unwrap();
    working_days_left(now, parse_rfc3339(&format!("{end}T00:00:00Z")).unwrap())
}

#[test]
fn working_days_are_counted_from_today_to_the_day_before_the_end() {
    // 2026-12-01 is a Tuesday; December 2026 has 23 working days.
    assert_eq!(days_left("2026-12-01", "2027-01-01"), 23);
    // Tuesday to Thursday.
    assert_eq!(days_left("2026-12-29", "2027-01-01"), 3);
}

#[test]
fn a_day_of_the_weekend_counts_only_when_it_is_today() {
    // A Saturday, followed by a Sunday and a Monday.
    assert_eq!(days_left("2026-12-05", "2026-12-08"), 2);
    // A Friday, followed by a weekend.
    assert_eq!(days_left("2026-12-04", "2026-12-07"), 1);
}

#[test]
fn there_is_always_a_day_left_and_never_more_than_a_year_of_them() {
    assert_eq!(days_left("2026-12-31", "2026-12-01"), 1);
    assert!(days_left("2026-12-01", "2126-12-01") < 300);
}
