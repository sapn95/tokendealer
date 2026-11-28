//! The pot a task goes to when it names none, and the refusal when none fits.

use std::collections::BTreeMap;

use crate::config::{Config, Cost, Pot};
use crate::dealer::World;
use crate::error::Result;
use crate::quota::Reading;
use crate::rank::{self, Ranked};
use crate::time::{self, Unix};

use super::require::check_require;
use super::{ProgramFinder, refuse};

/// The pot a task of `profile` goes to when it names none, or the refusal
/// that says why none takes it.
///
/// This is the one rule for a hand-over. `run` goes by it, and so does the
/// hand-over line of the brief, which must never name a pot that `run` would
/// then refuse. It asks more of a pot than `tokendealer next` does, which
/// names the subscription to turn to ([`crate::rank::best`] of all pots of
/// the profile):
///
/// - the candidates are the pots of the profile that are executors, that
///   are flat unless `settings.run_metered` is on, and whose program `find`
///   finds;
/// - they are ranked on what `read` says of them, and the first usable one
///   is taken. When none is usable the refusal says when the next one
///   resets and names the pots that were left out and why;
/// - every `require` entry of the pot taken must hold, or the task is
///   refused: no other pot stands in for an account that is not signed in.
///
/// `read` is handed the candidates, so that a caller who reads usage afresh
/// reads it for those pots only.
pub fn handover_pot<'a>(
    world: &World<'a>,
    profile: &str,
    find: ProgramFinder,
    read: impl FnOnce(&[&Pot]) -> BTreeMap<String, Reading>,
) -> Result<&'a Pot> {
    let config: &'a Config = world.config;
    let mut candidates = Vec::new();
    let mut left_out = Vec::new();
    for pot in config.pots_for(profile) {
        match unfit(world, pot, find) {
            Some(why) => left_out.push(format!("{} ({why})", pot.id)),
            None => candidates.push(pot),
        }
    }
    let ranked = rank::rank(&candidates, &read(&candidates), world.now);
    let Some(best) = rank::best(&ranked) else {
        let unusable = ranked
            .iter()
            .map(|entry| format!("{} ({})", entry.pot.id, entry.reason));
        left_out.extend(unusable);
        return refuse(nothing_usable(profile, &ranked, &left_out, world.now));
    };
    check_require(world, best.pot)?;
    Ok(best.pot)
}

/// Why a pot of the profile is no candidate for a task that names no pot, or
/// `None` when it is one. The lookup on `PATH` comes last, so that a pot that
/// is out anyway costs no look at the disk.
fn unfit(world: &World, pot: &Pot, find: ProgramFinder) -> Option<String> {
    if !pot.executor {
        return Some("takes no tasks".to_string());
    }
    if pot.cost == Cost::Metered && !world.config.settings.run_metered {
        return Some("metered, and settings.run_metered is off".to_string());
    }
    let program = (world.clients)(pot.client).program();
    match find(program, world.env) {
        Some(_) => None,
        None => Some(format!("{program} is not on PATH")),
    }
}

/// The refusal for a profile none of whose pots can take a task now.
/// `ranked` holds the candidates, none of them usable, and `left_out` every
/// pot of the profile with the reason it was passed over.
fn nothing_usable(profile: &str, ranked: &[Ranked], left_out: &[String], now: Unix) -> String {
    if left_out.is_empty() {
        return no_pots(profile);
    }
    // Unusable pots are ranked by their reset, soonest first.
    let next = ranked
        .iter()
        .find_map(|entry| Some((&entry.pot.id, entry.resets_at?)));
    let reset = match next {
        Some((id, reset)) => format!(
            "the next one, {id}, resets in {}",
            time::human_duration(reset.saturating_sub(now))
        ),
        None => "no reset is known".to_string(),
    };
    format!(
        "no pot of the profile {profile} can take a task now; {reset}. Left out: {}. Wait for \
         the reset, or name a pot with --pot",
        left_out.join("; ")
    )
}

/// What is wrong with a profile that has no pot at all, for `run` and for
/// `next` alike.
pub(crate) fn no_pots(profile: &str) -> String {
    format!("the profile {profile} has no pots; give it one in the configuration")
}
