//! The period a reading is about, and the reading itself.

use super::calibration::Calibration;
use crate::quota::{Reading, Window};
use crate::time::{self, Unix};

/// The source name of every reading this adapter gives.
const SOURCE: &str = "kiro-sessions";

/// The name of the one window a Kiro pot has.
const WINDOW: &str = "month";

/// From when on the scan cache keeps entries: the start of the month before
/// the one that holds `now`, or the start of `period` where that lies
/// further back. A period that follows a reset late in a month can begin in
/// the month before that, and its entries must stay as long as it lasts.
pub(super) fn forget_horizon(period: &Period, now: Unix) -> Unix {
    period.start.min(previous_month_start(now))
}

/// Midnight UTC on the first day of the month before the one that holds `t`.
fn previous_month_start(t: Unix) -> Unix {
    time::month_start(time::month_start(t).saturating_sub(1))
}

/// How far `t` is into its month, in seconds; zero for a month start.
fn into_month(t: Unix) -> i64 {
    t.saturating_sub(time::month_start(t))
}

/// The instant one calendar month before `reset`.
///
/// A reset that `/usage` printed is midnight UTC on the first of a month, and
/// the result is the first of the month before. Any other reset keeps its
/// distance from the start of its month: the 15th at noon gives the 15th at
/// noon. From the 29th on that distance can be longer than the month before,
/// and the result then lies in the first days of the reset's own month.
pub(super) fn month_before(reset: Unix) -> Unix {
    previous_month_start(reset).saturating_add(into_month(reset))
}

/// The period that holds `now` when the periods follow a `reset` that has
/// passed, one calendar month each: its start, which is `reset` advanced by
/// whole months to the latest instant not after `now`, and its end one month
/// later.
///
/// A reset on a month start gives the calendar month of `now`. Any other
/// reset keeps its distance from the start of its month in every period, as
/// [`month_before`] does, so periods of a reset from the 29th on are not all
/// one calendar month long, but they never overlap and leave no gap.
pub(super) fn period_around(reset: Unix, now: Unix) -> (Unix, Unix) {
    let distance = into_month(reset);
    let mut month = time::month_start(now);
    // The distance is less than 31 days and a month has at least 28, so the
    // period starts in this month or in one of the two before it.
    for _ in 0..2 {
        if month.saturating_add(distance) > now {
            month = previous_month_start(month);
        }
    }
    let end = time::next_month_start(month).saturating_add(distance);
    (month.saturating_add(distance), end)
}

/// The period a reading is about and what is known about it beforehand.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Period {
    /// When it began.
    pub(super) start: Unix,
    /// When it ends and the count starts afresh.
    pub(super) reset: Unix,
    /// The credits it holds, if anything says so.
    pub(super) limit: Option<f64>,
    /// The credits the client itself counted, before any log entry is added.
    pub(super) counted: f64,
    /// The log entries written at this time or later are added.
    pub(super) add_from: Unix,
    /// Whether the count rests on the logs alone.
    pub(super) estimate: bool,
}

/// The period that holds `now`.
///
/// - A calibration whose reset lies ahead is the client's own count: the
///   period ends at that reset and began one calendar month before it (see
///   [`month_before`]), and only log entries written after the calibration
///   was observed are added to its count.
/// - A calibration whose reset has passed still knows the limit and the day
///   of the month the periods turn on (see [`period_around`]); the count
///   starts from the logs again and is an estimate.
/// - Without a calibration the period is the UTC calendar month, the limit is
///   the pot's own, and the count is an estimate.
pub(super) fn period(
    calibration: Option<&Calibration>,
    pot_limit: Option<f64>,
    now: Unix,
) -> Period {
    match calibration {
        Some(known) if known.resets_at > now => Period {
            start: month_before(known.resets_at),
            reset: known.resets_at,
            limit: Some(known.limit),
            counted: known.used,
            add_from: known.observed_at.saturating_add(1),
            estimate: false,
        },
        Some(known) => {
            let (start, reset) = period_around(known.resets_at, now);
            estimated(start, reset, Some(known.limit))
        }
        None => estimated(
            time::month_start(now),
            time::next_month_start(now),
            pot_limit,
        ),
    }
}

/// A period whose count comes from the logs alone, from its start on.
fn estimated(start: Unix, reset: Unix, limit: Option<f64>) -> Period {
    Period {
        start,
        reset,
        limit,
        counted: 0.0,
        add_from: start,
        estimate: true,
    }
}

/// The reading of a pot that has used `used` credits in `period`: one window
/// named `month` when the limit is known, else a note that states the count.
pub(super) fn reading(pot_id: &str, period: &Period, used: f64, now: Unix) -> Reading {
    let window = period.limit.map(|limit| Window {
        name: WINDOW.to_string(),
        used: used / limit,
        resets_at: Some(period.reset),
        length_secs: Some(period.reset.saturating_sub(period.start)),
        detail: Some(format!("{used:.1} of {limit} credits")),
    });
    let since = time::format_date(period.start);
    let note = format!("{used:.1} credits used since {since}, limit unknown");
    Reading {
        pot: pot_id.to_string(),
        observed_at: now,
        source: SOURCE.to_string(),
        estimate: period.estimate,
        note: window.is_none().then_some(note),
        windows: window.into_iter().collect(),
    }
}
