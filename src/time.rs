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

/// Seconds in a minute.
const MINUTE: i64 = 60;

/// Seconds in an hour.
const HOUR: i64 = 60 * MINUTE;

/// Seconds in a day. Unix time has no leap seconds, so every day is this long.
const DAY: i64 = 24 * HOUR;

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

/// Midnight UTC on the day that contains `t`.
pub fn day_start(t: Unix) -> Unix {
    in_range(t).div_euclid(DAY) * DAY
}

/// How many days are left to work in before `end`, seen at `now`: the day of
/// `now`, whatever day of the week it is, and every Monday to Friday after it
/// that begins before `end`. Never zero, so that it can be divided by. Public
/// holidays are not known here.
pub fn working_days_left(now: Unix, end: Unix) -> u32 {
    let today = in_range(now).div_euclid(DAY);
    // The last day that begins before `end`, and at most a year from today:
    // a quota with a longer window is not spread by days.
    let last = in_range(end.saturating_sub(1))
        .div_euclid(DAY)
        .min(today + 366);
    // 1970-01-01 was a Thursday, so 0 is a Monday here.
    let is_working_day = |day: i64| (day + 3).rem_euclid(7) < 5;
    let after_today = ((today + 1)..=last).filter(|day| is_working_day(*day));
    u32::try_from(after_today.count())
        .unwrap_or(u32::MAX)
        .saturating_add(1)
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
        second_of_day / HOUR,
        second_of_day / MINUTE % MINUTE,
        second_of_day % MINUTE,
    );
    format!("{}T{hour:02}:{minute:02}:{second:02}Z", format_date(t))
}

/// A span for people, using its two largest units: `3d 2h`, `2h 10m`, `45m`,
/// `30s`. Zero and negative spans are `now`.
pub fn human_duration(seconds: i64) -> String {
    const UNITS: [(&str, i64); 4] = [("d", DAY), ("h", HOUR), ("m", MINUTE), ("s", 1)];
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
    exists.then_some((hour * HOUR + minute * MINUTE + second, rest))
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
    exists.then_some(sign * (hours * HOUR + minutes * MINUTE))
}

#[cfg(test)]
mod tests;
