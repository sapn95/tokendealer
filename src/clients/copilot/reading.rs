//! The reading that follows from the event logs.

use super::DEFAULT_HOME;
use super::scan::scan;
use super::state::{Cache, Used};
use crate::clients::logs::Budget;
use crate::clients::{SourceCtx, pot_home};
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
    let session_state = pot_home(pot, DEFAULT_HOME, ctx.home).join(SESSION_STATE);
    let key = scan_key(&pot.id);
    let dir = session_state.to_string_lossy().into_owned();
    let mut cached: Cache = ctx.store.read(&key)?.unwrap_or_default();
    if cached.dir != dir {
        cached = Cache::default();
    }
    let mut budget = Budget::new(ctx.max_bytes);
    let Some((mut cache, complete)) = scan(&session_state, &cached, &mut budget, ctx.now)? else {
        return Ok(None);
    };
    cache.dir = dir;
    // A hook runs this on many prompts; most of the time nothing is new.
    if cache != cached {
        ctx.store.write(&key, &cache)?;
    }
    Ok(complete.then(|| reading(pot, month_usage(&cache, ctx.now), ctx.now)))
}

/// The usage of the UTC month that contains `now`: the sum, over the
/// sessions, of what each added to its count in that month.
fn month_usage(cache: &Cache, now: Unix) -> Used {
    let month = time::year_month(now);
    let mut used = Used {
        credits: 0.0,
        requests: 0.0,
    };
    for added in cache.logs.values().filter_map(|log| log.added_in(month)) {
        used.credits += added.credits;
        used.requests += added.requests;
    }
    used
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
