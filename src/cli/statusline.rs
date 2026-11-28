//! `tokendealer statusline`: the status line for Claude Code.

use std::path::Path;
use std::time::{Duration, Instant};

use super::guard::{HOOK_DEADLINE_MS, deadline_ms, read_payload};
use super::output::{Output, fault_line};
use super::overview::{overview, stored_readings};
use super::scene::{Caller, Configuration, Scene, configuration};
use crate::clients::{ClientKind, claude};
use crate::config::{Config, Pot};
use crate::dealer::{self, World};
use crate::error::Result;
use crate::install;
use crate::process;
use crate::render;

/// What the status line shows where the pots would be when the configuration
/// cannot be read.
const CONFIG_ERROR: &str = "tokendealer: config error";

/// What stands between the last line of a chained command and our own.
const CHAIN_SEPARATOR: &str = " | ";

/// How much of [`HOOK_DEADLINE_MS`] a chained command never gets: the time it
/// takes to end one that is still running and to print the line after it,
/// with room to spare on a machine that is busy.
pub(super) const CHAIN_RESERVE_MS: u64 = 500;

/// How long a chained status line command may take at most: what
/// [`HOOK_DEADLINE_MS`] leaves once the reserve for ending it and printing
/// the line is set aside. The watchdog ends the whole process at the
/// deadline, so no chained command can ever be given more.
pub const CHAIN_TIMEOUT_MS: u64 = HOOK_DEADLINE_MS - CHAIN_RESERVE_MS;

/// `tokendealer statusline`: draw the status line for the JSON on standard
/// input, or nothing when none arrives.
pub(super) fn run(chain: Option<&str>, started: Instant) -> Result<Output> {
    let scene = Scene::here()?;
    match read_payload() {
        Some(payload) => Ok(answer(&scene, chain, &payload, started)),
        None => Ok(Output::default()),
    }
}

/// Print the status line: what the chained command printed, then our own
/// segment. The chained command is started first and runs while our
/// segment is made, so that the time ours takes, a wait for the lock of the
/// store included, does not come off what the command gets: what is left of
/// the deadline when it starts. A fault in our segment costs that segment
/// and one line on standard error, never the user's own status line.
pub(super) fn answer(
    scene: &Scene,
    chain: Option<&str>,
    payload: &str,
    started: Instant,
) -> Output {
    let running = chain.and_then(install::b64_decode).and_then(|command| {
        let limit = chain_limit(started.elapsed(), deadline_ms());
        start_chain(scene, &command, payload, limit)
    });
    let (ours, fault) = match own_segment(scene, payload) {
        Ok(ours) => (ours, None),
        Err(error) => (None, Some(error)),
    };
    let chained = running.and_then(|(running, limit)| running.finish(limit, scene.env).ok());
    Output {
        stdout: joined(chained.as_deref(), ours.as_deref()),
        stderr: fault.as_ref().map(fault_line).unwrap_or_default(),
        code: 0,
    }
}

/// Our segment of the status line: none without a configuration file,
/// [`CONFIG_ERROR`] with one that cannot be read, and else
/// [`status_segment`].
fn own_segment(scene: &Scene, payload: &str) -> Result<Option<String>> {
    match configuration(&scene.dirs.config_file) {
        Configuration::Missing => Ok(None),
        Configuration::Broken => Ok(Some(CONFIG_ERROR.to_string())),
        Configuration::Loaded(config) => scene.with_world(
            &config,
            Some(dealer::HOOK_MAX_BYTES),
            Caller::Client,
            |world| Ok(Some(status_segment(world, &scene.cwd, payload))),
        ),
    }
}

/// Take in what Claude Code's status line JSON says and make our segment
/// from it.
///
/// The reading is stored for the pot this session draws from, merged with
/// the stored one as [`dealer::keep_status_reading`] says, and only when the
/// JSON shows a window: before the first answer of a session it shows
/// none, and the reading the store has must then stay. The profile is that
/// of the session and the directory the JSON names, `cwd` standing in for a
/// directory it does not name. While the state cannot be read, the profile
/// is the one a rule gives, as the hooks decide then, and `?` only where no
/// rule answers ([`dealer::shown_profile`]). The pots are ranked on stored
/// readings alone: a status line is drawn many times a minute and reads no
/// logs.
pub(super) fn status_segment<'a>(world: &World<'a>, cwd: &Path, payload: &str) -> String {
    let config: &'a Config = world.config;
    let client = ClientKind::ClaudeCode;
    let input = claude::parse_statusline(payload);
    let session = dealer::session_pot(world, client);
    if let Some(pot) = session.pot()
        && let Some(reading) = claude::reading(pot, &input, world.now)
    {
        dealer::keep_status_reading(world, pot, reading);
    }
    let id = input.session_id.as_deref().map(|id| (client, id));
    let dir = input.cwd.as_deref().unwrap_or(cwd);
    let profile = dealer::shown_profile(world, id, dir);
    let pots = profile
        .as_ref()
        .map(|profile| config.pots_for(&profile.profile))
        .unwrap_or_default();
    let stored = |pots: &[&Pot]| stored_readings(world, pots);
    let view = overview(&pots, profile.as_ref(), Some(session), stored, world.now);
    render::statusline(
        profile.as_ref(),
        view.own,
        view.mismatch,
        &view.ranked,
        &view.readings,
        world.now,
    )
}

/// How long a chained command may run when `elapsed` of the deadline is
/// used up already: what is left of `deadline_ms` once the reserve is set
/// aside, which for [`HOOK_DEADLINE_MS`] is [`CHAIN_TIMEOUT_MS`]. A command
/// that the watchdog cut off would take our own line with it and stay
/// behind as a process nobody waits for.
pub(super) fn chain_limit(elapsed: Duration, deadline_ms: u64) -> Duration {
    let usable = deadline_ms.saturating_sub(CHAIN_RESERVE_MS);
    Duration::from_millis(usable).saturating_sub(elapsed)
}

/// Start the chained status line command with `input`, to be given `limit`
/// from now; `None` when there is no time left or it cannot be started. What
/// it prints is `None` too when it fails, prints nothing readable or runs
/// out of time. It is the user's own command, taken from the settings file
/// that `install` replaced it in.
fn start_chain(
    scene: &Scene,
    command: &str,
    input: &str,
    limit: Duration,
) -> Option<(process::Briefly, Duration)> {
    if limit.is_zero() {
        return None;
    }
    let running = process::start_shell_briefly(command, input, &scene.cwd, scene.env).ok()?;
    Some((running, limit))
}

/// The output of the status line: what the chained command printed, with our
/// segment joined onto its last line by [`CHAIN_SEPARATOR`]. Either may be
/// missing; without both nothing is printed, not even a line end.
pub(super) fn joined(chained: Option<&str>, ours: Option<&str>) -> String {
    let chained = chained.map(str::trim_end).filter(|text| !text.is_empty());
    match (chained, ours) {
        (Some(chained), Some(ours)) => format!("{chained}{CHAIN_SEPARATOR}{ours}\n"),
        (Some(text), None) | (None, Some(text)) => format!("{text}\n"),
        (None, None) => String::new(),
    }
}
