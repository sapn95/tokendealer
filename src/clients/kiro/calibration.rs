//! What `/usage` said, kept as the client's own count.

use serde::{Deserialize, Serialize};

use crate::clients::SourceCtx;
use crate::config::Pot;
use crate::error::Result;
use crate::time::{self, Unix};

/// What `/usage` said, kept so that later readings start from the client's
/// own count instead of from the logs alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Calibration {
    /// Credits used when it was printed.
    pub(super) used: f64,
    /// Credits the plan covers per period.
    pub(super) limit: f64,
    /// When the period ends: midnight UTC of the `resets on` date.
    pub(super) resets_at: Unix,
    /// When it was printed.
    pub(super) observed_at: Unix,
}

/// Read the output of `/usage`, already free of colour codes. Needs the
/// `Credits (<used> of <limit> covered in plan)` line and the `resets on
/// <date>` date; numbers may carry thousands separators (`10,000`) and need
/// no decimals. Anything else is `None`, and so is a limit of zero.
pub(super) fn parse_usage(output: &str, now: Unix) -> Option<Calibration> {
    let (used, limit) = output.lines().find_map(credits_of_line)?;
    let calibration = Calibration {
        used,
        limit,
        resets_at: output.lines().find_map(reset_of_line)?,
        observed_at: now,
    };
    Some(calibration).filter(is_plausible)
}

/// The used and covered credits a line of `/usage` states, if it is the
/// `Credits (<used> of <limit> covered in plan)` line.
fn credits_of_line(line: &str) -> Option<(f64, f64)> {
    let (_, rest) = line.split_once("Credits (")?;
    let (amounts, _) = rest.split_once(" covered in plan")?;
    let (used, limit) = amounts.split_once(" of ")?;
    Some((plain_number(used)?, plain_number(limit)?))
}

/// The date a line of `/usage` gives after `resets on`, as midnight UTC.
fn reset_of_line(line: &str) -> Option<Unix> {
    let (_, rest) = line.split_once("resets on ")?;
    let date = rest
        .split(|c: char| !(c.is_ascii_digit() || c == '-'))
        .next()
        .unwrap_or(rest);
    time::parse_date(date)
}

/// Read a count as `/usage` prints it: digits, thousands separators and at
/// most a decimal point. The number parser of the language would also take
/// `inf`, `nan` and exponents, which no count is.
fn plain_number(text: &str) -> Option<f64> {
    let text = text.trim();
    if !text
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ',' | '.'))
    {
        return None;
    }
    let number: f64 = text.replace(',', "").parse().ok()?;
    number.is_finite().then_some(number)
}

/// Whether a calibration can be calculated with: a count that is not
/// negative, a limit above zero, and times the calendar of [`crate::time`]
/// covers. The one in the store is a file like any other and is not trusted
/// to be what was written.
fn is_plausible(calibration: &Calibration) -> bool {
    calibration.used >= 0.0
        && calibration.limit > 0.0
        && in_calendar(calibration.resets_at)
        && in_calendar(calibration.observed_at)
}

/// Whether the calendar covers `t`. A time outside it is formatted as the
/// nearest end of the calendar and so does not read back as itself.
fn in_calendar(t: Unix) -> bool {
    time::parse_rfc3339(&time::format_rfc3339(t)) == Some(t)
}

/// The store key of a pot's calibration.
pub(super) fn calibration_key(pot_id: &str) -> String {
    format!("kiro/{}.calibration.json", crate::store::safe_name(pot_id))
}

/// The calibration stored for a pot, if there is one that can be used.
pub(super) fn stored_calibration(pot: &Pot, ctx: &SourceCtx) -> Result<Option<Calibration>> {
    let stored: Option<Calibration> = ctx.store.read(&calibration_key(&pot.id))?;
    Ok(stored.filter(is_plausible))
}
