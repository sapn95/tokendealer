//! Time without a calendar library: seconds since the Unix epoch, in UTC.
//!
//! Quota windows reset at instants, and a month here is a UTC calendar month,
//! so nothing needs a time zone. That keeps a date dependency out of a binary
//! that every hook starts.
//!
//! A negative time is an instant before 1970 and is treated like any other.
//! The calendar is the Gregorian one, extended backwards, and covers the years
//! 0000 to 9999, which is what a four-digit year can say. Text that names an
//! instant outside that range does not parse, and a time outside it is read as
//! the nearest end of the range, so every formatted time parses back.

/// Seconds since 1970-01-01T00:00:00Z.
pub type Unix = i64;

/// Seconds in a day. Unix time has no leap seconds, so every day is this long.
const DAY: i64 = 86_400;

/// The first instant the calendar covers: 0000-01-01T00:00:00Z.
const FIRST: Unix = days_from_civil(0, 1, 1) * DAY;

/// The last instant the calendar covers: 9999-12-31T23:59:59Z.
const LAST: Unix = days_from_civil(10_000, 1, 1) * DAY - 1;

/// The current time.
pub fn now() -> Unix {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Parse an RFC 3339 timestamp such as `2026-11-27T22:49:22.345Z` or
/// `2026-11-27T23:49:22+01:00`. Fractions of a second are dropped. Returns
/// `None` for anything else, including impossible dates.
pub fn parse_rfc3339(text: &str) -> Option<Unix> {
    let (days, rest) = date_prefix(text)?;
    let (seconds, rest) = clock_prefix(rest.strip_prefix(['T', 't'])?)?;
    let offset = zone_offset(skip_fraction(rest)?)?;
    // The text gives local time; the offset says how far that is ahead of UTC.
    let instant = days * DAY + seconds - offset;
    (FIRST..=LAST).contains(&instant).then_some(instant)
}

/// Parse a calendar date such as `2026-12-01` as midnight UTC.
pub fn parse_date(text: &str) -> Option<Unix> {
    let (days, rest) = date_prefix(text)?;
    rest.is_empty().then_some(days * DAY)
}

/// The year and month (1 to 12) of `t` in UTC.
pub fn year_month(t: Unix) -> (i32, u32) {
    let (year, month, _) = civil(t);
    // `civil` keeps the year within four digits and the month within 1 to 12,
    // so neither conversion can fail.
    (
        i32::try_from(year).unwrap_or_default(),
        u32::try_from(month).unwrap_or_default(),
    )
}

/// Midnight UTC on the first day of the month that contains `t`.
pub fn month_start(t: Unix) -> Unix {
    let (year, month, _) = civil(t);
    days_from_civil(year, month, 1) * DAY
}

/// Midnight UTC on the first day of the month after the one that contains `t`.
pub fn next_month_start(t: Unix) -> Unix {
    let (year, month, _) = civil(t);
    let (year, month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    days_from_civil(year, month, 1) * DAY
}

/// `t` as `2026-12-01`.
pub fn format_date(t: Unix) -> String {
    let (year, month, day) = civil(t);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `t` as `2026-12-01T00:00:00Z`.
pub fn format_rfc3339(t: Unix) -> String {
    let second_of_day = in_range(t).rem_euclid(DAY);
    let (hour, minute, second) = (
        second_of_day / 3_600,
        second_of_day / 60 % 60,
        second_of_day % 60,
    );
    format!("{}T{hour:02}:{minute:02}:{second:02}Z", format_date(t))
}

/// A span for people, using its two largest units: `3d 2h`, `2h 10m`, `45m`,
/// `30s`. Zero and negative spans are `now`.
pub fn human_duration(seconds: i64) -> String {
    const UNITS: [(&str, i64); 4] = [("d", 86_400), ("h", 3_600), ("m", 60), ("s", 1)];
    let mut rest = seconds.max(0);
    let mut parts: Vec<String> = Vec::new();
    for (name, size) in UNITS {
        let count = rest / size;
        rest %= size;
        if !parts.is_empty() {
            // The unit right below the largest one: shown unless it is zero.
            if count > 0 {
                parts.push(format!("{count}{name}"));
            }
            break;
        }
        if count > 0 {
            parts.push(format!("{count}{name}"));
        }
    }
    if parts.is_empty() {
        "now".to_string()
    } else {
        parts.join(" ")
    }
}

/// `t`, or the nearest end of the range the calendar covers. Every function
/// that turns a time into a date goes through here, which is what keeps the
/// year within four digits and the arithmetic far away from an overflow.
fn in_range(t: Unix) -> Unix {
    t.clamp(FIRST, LAST)
}

/// The year, month and day of `t` in UTC.
fn civil(t: Unix) -> (i64, i64, i64) {
    // Rounding down rather than towards zero puts an instant before 1970 on
    // the day it belongs to.
    civil_from_days(in_range(t).div_euclid(DAY))
}

/// The days from 1970-01-01 to the given date, negative before it. This is the
/// days-from-civil algorithm: it counts in years that begin on 1 March, so the
/// leap day is the last day of a year and needs no special case. It is `const`
/// so that the ends of the supported range are computed rather than typed.
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let (year, month_from_march) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    // An era is one 400-year cycle of the calendar, 146 097 days long.
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    // 719 468 days lie between 0000-03-01 and 1970-01-01.
    era * 146_097 + day_of_era - 719_468
}

/// The year, month and day that lie `days` after 1970-01-01: the inverse of
/// [`days_from_civil`], with the same years that begin on 1 March.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let since_march_of_year_zero = days + 719_468;
    let era = since_march_of_year_zero.div_euclid(146_097);
    let day_of_era = since_march_of_year_zero.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    // January and February belong to the calendar year after the March year.
    let (year, month) = if month_from_march < 10 {
        (year_of_era + era * 400, month_from_march + 3)
    } else {
        (year_of_era + era * 400 + 1, month_from_march - 9)
    };
    (year, month, day)
}

/// Whether February has 29 days in `year`.
fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// How many days `month` (1 to 12) has in `year`. A date is refused by this
/// table rather than turned into the day it would overflow to.
fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 31,
    }
}

/// Read exactly `count` ASCII digits from the front of `text`: their value and
/// the text after them. Fixed widths are what RFC 3339 asks for, and they keep
/// a sign or a digit of another script from being read as a number.
fn digits(text: &str, count: usize) -> Option<(i64, &str)> {
    let (head, rest) = text.split_at_checked(count)?;
    if !head.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((head.parse().ok()?, rest))
}

/// Read a date such as `2026-12-01` from the front of `text`: its days since
/// 1970-01-01 and the text after it. A date the calendar does not have, such as
/// 30 February, is `None`.
fn date_prefix(text: &str) -> Option<(i64, &str)> {
    let (year, rest) = digits(text, 4)?;
    let (month, rest) = digits(rest.strip_prefix('-')?, 2)?;
    let (day, rest) = digits(rest.strip_prefix('-')?, 2)?;
    let exists = (1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day);
    exists.then(|| (days_from_civil(year, month, day), rest))
}

/// Read a time of day such as `22:49:22` from the front of `text`: its seconds
/// since midnight and the text after it. Second 60 is a leap second, which
/// RFC 3339 allows and Unix time cannot name; it counts as the first second of
/// the next minute, as POSIX has it.
fn clock_prefix(text: &str) -> Option<(i64, &str)> {
    let (hour, rest) = digits(text, 2)?;
    let (minute, rest) = digits(rest.strip_prefix(':')?, 2)?;
    let (second, rest) = digits(rest.strip_prefix(':')?, 2)?;
    let exists = hour <= 23 && minute <= 59 && second <= 60;
    exists.then_some((hour * 3_600 + minute * 60 + second, rest))
}

/// Step over a fraction of a second such as `.345`, if `text` starts with one,
/// and return the text after it. A dot without a digit is `None`.
fn skip_fraction(text: &str) -> Option<&str> {
    let Some(fraction) = text.strip_prefix('.') else {
        return Some(text);
    };
    let rest = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
    (rest.len() < fraction.len()).then_some(rest)
}

/// Read the zone that ends a timestamp, `Z` or an offset such as `+01:00`, as
/// the seconds local time is ahead of UTC. `text` must hold the zone and
/// nothing else, which is also what refuses a timestamp with trailing text.
fn zone_offset(text: &str) -> Option<i64> {
    if text == "Z" || text == "z" {
        return Some(0);
    }
    let (sign, rest) = match text.strip_prefix('+') {
        Some(rest) => (1, rest),
        None => (-1, text.strip_prefix('-')?),
    };
    let (hours, rest) = digits(rest, 2)?;
    let (minutes, rest) = digits(rest.strip_prefix(':')?, 2)?;
    let exists = rest.is_empty() && hours <= 23 && minutes <= 59;
    exists.then_some(sign * (hours * 3_600 + minutes * 60))
}

#[cfg(test)]
mod tests {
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
}
