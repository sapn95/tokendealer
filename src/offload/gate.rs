//! The checks an offload passes before anything is started, in the order
//! they are made.

use crate::clients::{ClientKind, RunMode};
use crate::config::{Offload, Pot};
use crate::dealer::{self, World};
use crate::error::{Error, Result};
use crate::quota::Reading;
use crate::store::safe_name;
use crate::time::Unix;

use super::OffloadRequest;
use super::log::{Counts, LOCKOUT_REFUSALS};
use super::plan::valid_model;

/// The variables that move the configuration or the state elsewhere. An
/// offload reads both from their usual place only: a variable set by a
/// session could otherwise bring a configuration of its own along.
pub(crate) const OVERRIDE_VARIABLES: [&str; 2] = ["TOKENDEALER_CONFIG", "TOKENDEALER_STATE"];

/// The session that asks for the offload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Caller {
    /// Its client.
    pub(crate) client: ClientKind,
    /// Its id, as the store names it.
    pub(crate) session: String,
    /// Its profile.
    pub(crate) profile: String,
    /// The pot it draws from, if one is known.
    pub(crate) pot: Option<String>,
}

/// A refusal before the caller is known, which is not logged: there is
/// nobody to count it against yet.
pub(crate) fn plain_refusal(world: &World, reason: &str) -> Error {
    let text = crate::config::fill(
        &world.config.settings.texts.offload_refused,
        &[("reason", reason)],
    );
    Error::Policy(text)
}

/// The first checks: the table is there and on, the system is one the
/// offload is made for, the configuration and state are in their usual
/// place, this is no handed-over task, and a session of a profile in `from`
/// asks. Returns the table and the caller.
pub(crate) fn admit<'a>(
    world: &World<'a>,
    request: &OffloadRequest,
    unix: bool,
) -> Result<(&'a Offload, Caller)> {
    let config = world.config;
    let Some(offload) = config.offload.as_ref().filter(|offload| offload.enabled) else {
        return Err(plain_refusal(
            world,
            "it is not enabled; set enabled = true in the [offload] table of the configuration",
        ));
    };
    if !unix {
        return Err(plain_refusal(world, "offload is not supported on this OS"));
    }
    if let Some(name) = OVERRIDE_VARIABLES
        .iter()
        .find(|name| (world.env)(name).is_some())
    {
        return Err(plain_refusal(
            world,
            &format!(
                "{name} is set, and an offload reads the configuration and the state from their usual place only"
            ),
        ));
    }
    if dealer::handed_over(world.env) {
        return Err(plain_refusal(world, "a handed-over task does not offload"));
    }
    let Some((client, id)) = dealer::calling_session(world) else {
        return Err(plain_refusal(
            world,
            "no calling session was found; only a session of a client may offload",
        ));
    };
    let profile = dealer::session_profile(world, Some((client, &id)), &request.cwd)
        .map_err(|error| plain_refusal(world, &format!("the profile cannot be told: {error}")))?;
    let Some(profile) = profile.filter(|found| offload.from.contains(&found.profile)) else {
        return Err(plain_refusal(
            world,
            "the calling session is not of a profile in offload.from",
        ));
    };
    let pot = dealer::session_pot(world, client)
        .pot()
        .map(|pot| pot.id.clone());
    Ok((
        offload,
        Caller {
            client,
            session: safe_name(&id),
            profile: profile.profile,
            pot,
        },
    ))
}

/// The checks of the request itself: the claim, no profile, the pot, the
/// mode and the model. Each failure names the gate it is logged under.
pub(crate) fn check_request(
    offload: &Offload,
    request: &OffloadRequest,
    caller_max: RunMode,
    caller_allows: bool,
) -> std::result::Result<(), (&'static str, String)> {
    if !request.data_free {
        return Err((
            "data_free",
            "--data-free is missing; it states that the task holds no work data".to_string(),
        ));
    }
    if request.profile.is_some() {
        return Err((
            "profile",
            "--profile cannot be given with --offload".to_string(),
        ));
    }
    if request.pot.as_ref().is_some_and(|pot| *pot != offload.pot) {
        return Err((
            "pot",
            format!(
                "--pot must be {}, the pot of the offload, or left out",
                offload.pot
            ),
        ));
    }
    if !caller_allows {
        return Err((
            "project",
            "a project file where this runs or where the session works turns the offload off"
                .to_string(),
        ));
    }
    let max = offload.max_mode.min(caller_max).min(RunMode::Write);
    if request.mode > max {
        return Err((
            "mode",
            format!(
                "the mode {} is above what an offload here may do, which is {}",
                request.mode.as_str(),
                max.as_str()
            ),
        ));
    }
    if request
        .model
        .as_deref()
        .is_some_and(|model| !valid_model(model))
    {
        return Err(("model", "--model is not a model name".to_string()));
    }
    Ok(())
}

/// The limits counted from the log: the lockout after refusals, the runs of
/// the day and their cost.
pub(crate) fn check_limits(
    offload: &Offload,
    counts: &Counts,
) -> std::result::Result<(), (&'static str, String)> {
    if counts.refusals_last_hour >= LOCKOUT_REFUSALS {
        return Err((
            super::log::LOCKOUT,
            format!(
                "{LOCKOUT_REFUSALS} offloads were refused within the last hour, so offloading is \
                 locked until that hour is over"
            ),
        ));
    }
    let runs = u32::try_from(counts.runs_today).unwrap_or(u32::MAX);
    if runs >= offload.max_runs_per_day {
        return Err((
            "daily_runs",
            format!("{runs} runs today reach offload.max_runs_per_day"),
        ));
    }
    if counts.cost_today >= offload.max_daily_usd {
        return Err((
            "daily_cost",
            "the cost of today's runs reaches offload.max_daily_usd".to_string(),
        ));
    }
    Ok(())
}

/// The quota of the pot, on the stored reading only: every window must have
/// `min_left_percent` left, the reading must not be older than
/// `max_reading_age_hours`, and with `refresh_between_runs` it must be newer
/// than the end of the last run. The age checks are waived when every window
/// has a reset that has passed: such a window is untouched. Returns what the
/// pot has left, in percent.
pub(crate) fn check_quota(
    offload: &Offload,
    pot: &Pot,
    reading: Option<&Reading>,
    last_run: Option<Unix>,
    now: Unix,
) -> std::result::Result<u8, (&'static str, String)> {
    let Some(reading) = reading.filter(|reading| !reading.windows.is_empty()) else {
        return Err((
            "quota",
            format!(
                "there is no reading of {}; open a session on it once so that its status line \
                 records one",
                pot.id
            ),
        ));
    };
    let floor = f64::from(offload.min_left_percent) / 100.0;
    if reading
        .windows
        .iter()
        .any(|window| window.left(now) < floor)
    {
        return Err((
            "quota",
            format!(
                "{} has less than {}% left in a window",
                pot.id, offload.min_left_percent
            ),
        ));
    }
    let all_reset = reading
        .windows
        .iter()
        .all(|window| window.resets_at.is_some_and(|reset| reset <= now));
    let age = now.saturating_sub(reading.observed_at);
    let max_age = i64::from(offload.max_reading_age_hours) * 3600;
    if !all_reset && age > max_age {
        return Err((
            "quota",
            format!(
                "the reading of {} is older than {} hours; open a session on it so that it is \
                 read again",
                pot.id, offload.max_reading_age_hours
            ),
        ));
    }
    // Every window of the reading has reset since the last run began, so
    // what that run used is gone and an older reading still holds.
    let reset_since = |run: Unix| {
        reading.windows.iter().all(|window| {
            window
                .resets_at
                .is_some_and(|reset| reset > run && reset <= now)
        })
    };
    if offload.refresh_between_runs
        && last_run.is_some_and(|run| reading.observed_at <= run && !reset_since(run))
    {
        return Err((
            "quota",
            format!(
                "the reading of {} is not newer than the last run; open a session on it so that \
                 it is read again",
                pot.id
            ),
        ));
    }
    let left = reading.left(now).unwrap_or(0.0) * 100.0;
    Ok(percent(left))
}

/// A share in percent as a whole number from 0 to 100.
pub(crate) fn percent(value: f64) -> u8 {
    (0..=100u8)
        .rev()
        .find(|whole| f64::from(*whole) <= value)
        .unwrap_or(0)
}
