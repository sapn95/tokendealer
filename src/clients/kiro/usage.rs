//! The credits Kiro has used: what the session logs and `/usage` say.

use super::DEFAULT_HOME;
use super::cache::ScanCache;
use super::cache::scan_key;
use super::calibration::{calibration_key, parse_usage, stored_calibration};
use super::period::{Period, forget_horizon, period, reading};
use super::scan::{Scan, scan};
use crate::clients::{SourceCtx, Tally, pot_home};
use crate::config::Pot;
use crate::error::Result;
use crate::quota::Reading;
use crate::time;

/// The directory below the client's directory that holds the session logs.
pub(super) const SESSIONS_DIR: &str = "sessions";

/// The credits of the current period, from the session logs below the pot's
/// directory and, when there is one, the calibration; see
/// [`Client::read_usage`](crate::clients::Client::read_usage) for the rules.
pub(super) fn read_usage(pot: &Pot, ctx: &SourceCtx) -> Result<Option<Reading>> {
    let Some((period, cache)) = current(pot, ctx)? else {
        return Ok(None);
    };
    let used = period.counted + cache.credits_since(period.add_from);
    Ok(Some(reading(&pot.id, &period, used, ctx.now)))
}

/// The counts behind the reading; see
/// [`Client::tally`](crate::clients::Client::tally).
pub(super) fn tally(pot: &Pot, ctx: &SourceCtx) -> Result<Option<Tally>> {
    Ok(current(pot, ctx)?.map(|(period, cache)| Tally {
        used: period.counted + cache.credits_since(period.add_from),
        today: cache.credits_since(time::day_start(ctx.now)),
        limit: period.limit,
        start: period.start,
        reset: period.reset,
        runs_missing_from: Some(period.add_from),
    }))
}

/// The period that holds now and the scan cache, brought up to date. `None`
/// when there are neither logs nor a calibration, and when the scan stopped
/// at its byte limit.
fn current(pot: &Pot, ctx: &SourceCtx) -> Result<Option<(Period, ScanCache)>> {
    let calibration = stored_calibration(pot, ctx)?;
    let limit = pot.limit.map(|limit| limit.amount);
    let period = period(calibration.as_ref(), limit, ctx.now);
    let sessions = pot_home(pot, DEFAULT_HOME, ctx.home).join(SESSIONS_DIR);
    let horizon = forget_horizon(&period, ctx.now);
    let cache = match scan(&sessions, &scan_key(&pot.id), ctx, horizon)? {
        Scan::Complete(cache) => cache,
        Scan::Stopped => return Ok(None),
        Scan::NoLogs if calibration.is_none() => return Ok(None),
        Scan::NoLogs => ScanCache::default(),
    };
    Ok(Some((period, cache)))
}

/// Store the calibration found in what `/usage` printed and return the
/// reading that [`read_usage`] now gives. Text without usage is `Ok(None)`
/// and stores nothing.
pub(super) fn absorb_usage(pot: &Pot, output: &str, ctx: &SourceCtx) -> Result<Option<Reading>> {
    let Some(calibration) = parse_usage(output, ctx.now) else {
        return Ok(None);
    };
    ctx.store.write(&calibration_key(&pot.id), &calibration)?;
    read_usage(pot, ctx)
}
