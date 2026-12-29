//! The reading that follows from the event logs.

use std::fs;
use std::path::Path;

use super::DEFAULT_HOME;
use super::scan::{EVENT_LOG, scan, session_usage};
use super::state::{CACHE_VERSION, Cache, Used};
use crate::clients::logs::Budget;
use crate::clients::{RunKey, RunUsage, SourceCtx, Tally, pot_home};
use crate::config::{Limit, Pot, Unit};
use crate::error::Result;
use crate::quota::{Reading, Window};
use crate::time::{self, Unix};

/// The directory below the client's own that holds one directory per session.
pub(super) const SESSION_STATE: &str = "session-state";

/// Where a reading from the event logs says it comes from.
const SOURCE: &str = "copilot-sessions";

/// The name of the one window a Copilot pot has.
const WINDOW: &str = "month";

/// The store key of a pot's scan cache.
pub(super) fn scan_key(pot_id: &str) -> String {
    format!("copilot/{}.scan.json", crate::store::safe_name(pot_id))
}

/// The month's usage from the event logs below the pot's directory; see
/// [`Client::read_usage`](crate::clients::Client::read_usage) for the rules
/// of the scan.
pub(super) fn read_usage(pot: &Pot, ctx: &SourceCtx) -> Result<Option<Reading>> {
    let cache = current_cache(pot, ctx)?;
    Ok(cache.map(|cache| reading(pot, month_usage(&cache, ctx.now), ctx.now)))
}

/// The counts behind the reading; see
/// [`Client::tally`](crate::clients::Client::tally). A pot without a limit is
/// counted in credits, which is what usage-billed plans count.
pub(super) fn tally(pot: &Pot, ctx: &SourceCtx) -> Result<Option<Tally>> {
    let unit = pot.unit();
    Ok(current_cache(pot, ctx)?.map(|cache| Tally {
        used: month_usage(&cache, ctx.now).in_unit(unit),
        today: day_usage(&cache, ctx.now).in_unit(unit),
        limit: pot.limit.map(|limit| limit.amount),
        start: time::month_start(ctx.now),
        reset: time::next_month_start(ctx.now),
        // A handed-over task writes the same event log as any session.
        runs_missing_from: None,
    }))
}

/// The scan cache, brought up to date with the logs and stored. `None` when
/// there are no logs, and when the scan stopped at its byte limit.
fn current_cache(pot: &Pot, ctx: &SourceCtx) -> Result<Option<Cache>> {
    let session_state = pot_home(pot, DEFAULT_HOME, ctx.home).join(SESSION_STATE);
    let key = scan_key(&pot.id);
    let dir = session_state.to_string_lossy().into_owned();
    let mut cached: Cache = ctx.store.read(&key)?.unwrap_or_default();
    if cached.dir != dir {
        cached = Cache::default();
    }
    if cached.version != CACHE_VERSION {
        let is_there = |name: &str| session_state.join(name).join(EVENT_LOG).exists();
        cached.logs.retain(|name, log| log.gone || !is_there(name));
        // What these had reached before today is not known any more. They
        // count for the month, and for no day.
        for log in cached.logs.values_mut() {
            (log.before_day_credits, log.before_day_requests) = (log.credits, log.requests);
        }
    }
    let mut budget = Budget::new(ctx.max_bytes);
    let Some((mut cache, complete)) = scan(&session_state, &cached, &mut budget, ctx.now)? else {
        return Ok(None);
    };
    cache.dir = dir;
    cache.version = CACHE_VERSION;
    // A hook runs this on many prompts; most of the time nothing is new.
    if cache != cached {
        ctx.store.write(&key, &cache)?;
    }
    Ok(complete.then_some(cache))
}

/// The usage of the UTC month that contains `now`: the sum, over the
/// sessions, of what each added to its count in that month.
fn month_usage(cache: &Cache, now: Unix) -> Used {
    let month = time::year_month(now);
    let added = cache.logs.values().filter_map(|log| log.added_in(month));
    added.fold(Used::NOTHING, Used::plus)
}

/// The usage of the UTC day that contains `now`, summed up like the month's.
fn day_usage(cache: &Cache, now: Unix) -> Used {
    let added = cache
        .logs
        .values()
        .filter_map(|log| log.added_on_day_of(now));
    added.fold(Used::NOTHING, Used::plus)
}

/// What the one session `run` was given has used so far; see
/// [`Client::run_usage`](crate::clients::Client::run_usage). `None` while the
/// client has not written the session's log.
pub(super) fn run_usage(pot: &Pot, home: &Path, run: &RunKey) -> Option<RunUsage> {
    let sessions = pot_home(pot, DEFAULT_HOME, home).join(SESSION_STATE);
    let session = sessions.join(run.session);
    // A log that is there and cannot be read is a session of unknown cost.
    fs::symlink_metadata(session.join(EVENT_LOG)).ok()?;
    Some(RunUsage {
        amount: session_usage(&session).map(|used| used.in_unit(pot.unit())),
        calls: 0,
        session: run.session.to_string(),
    })
}

/// The reading that follows from a month's usage: a window when the pot has
/// a limit to measure against, a note with both counts when it has none.
fn reading(pot: &Pot, used: Used, now: Unix) -> Reading {
    let (windows, note) = match pot.limit {
        Some(limit) => (vec![month_window(limit, used, now)], None),
        None => (Vec::new(), Some(unlimited_note(used, now))),
    };
    Reading {
        pot: pot.id.clone(),
        observed_at: now,
        source: SOURCE.to_string(),
        // The logs know the sessions of this machine and nothing else.
        estimate: true,
        windows,
        note,
    }
}

/// The window of the UTC month that contains `now`, counting what the limit
/// names.
fn month_window(limit: Limit, used: Used, now: Unix) -> Window {
    let (amount, unit) = match limit.unit {
        Unit::Credits => (used.credits, "credits"),
        Unit::Requests => (used.requests, "requests"),
    };
    let reset = time::next_month_start(now);
    Window {
        name: WINDOW.to_string(),
        used: amount / limit.amount,
        resets_at: Some(reset),
        length_secs: Some(reset - time::month_start(now)),
        detail: Some(format!("{amount:.1} of {} {unit}", limit.amount)),
    }
}

/// What is said about a pot without a limit: both counts, because nothing
/// tells which of them the plan bills.
fn unlimited_note(used: Used, now: Unix) -> String {
    // Requests are mostly whole numbers; rounding to a tenth keeps a sum of
    // fractions readable without writing `1.0` for one request.
    let requests = (used.requests * 10.0).round() / 10.0;
    format!(
        "{:.1} credits and {requests} premium requests used since {}, limit unknown",
        used.credits,
        time::format_date(time::month_start(now)),
    )
}
