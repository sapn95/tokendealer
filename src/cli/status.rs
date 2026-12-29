//! `tokendealer status` and `tokendealer next`: what each pot has left, and
//! which one to turn to.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::json;

use super::output::Output;
use super::overview::{Overview, overview};
use super::profile::{calling_pot, no_profile, profile_here};
use crate::budget::{self, Spend};
use crate::config::{Config, Pot};
use crate::dealer::{self, World};
use crate::error::{Error, Result};
use crate::exec;
use crate::profile::Resolved;
use crate::rank::{self, Ranked};
use crate::render;
use crate::time::Unix;

/// What `status --profile` gives as the reason for the profile it shows.
pub(super) const NAMED_BECAUSE: &str = "named with --profile";

/// What each pot spends, by pot id; see [`budget::spend`].
type Spending = BTreeMap<String, Spend>;

/// `tokendealer status`: the pots of the profile, or of `named`, or with
/// `all` every pot, ranked on readings taken now.
///
/// The first line and the mismatch mark speak of the profile that applies
/// here. Only when `named` is another one does the first line name that
/// instead, with [`NAMED_BECAUSE`] as its reason: the table below it then
/// answers a question about that profile, not about this session.
pub(super) fn show<'a>(
    world: &World<'a>,
    cwd: &Path,
    as_json: bool,
    named: Option<&str>,
    all: bool,
) -> Result<Output> {
    let config: &'a Config = world.config;
    if let Some(name) = named {
        dealer::require_profile(config, name)?;
    }
    let profile = profile_here(world, cwd)?;
    let here = profile.as_ref().map(|profile| profile.profile.as_str());
    let pots: Vec<&Pot> = match (all, named.or(here)) {
        (true, _) => config.pots.iter().collect(),
        (false, Some(name)) => config.pots_for(name),
        (false, None) => Vec::new(),
    };
    let fresh = |pots: &[&Pot]| dealer::readings(world, pots, 0);
    let view = overview(
        &pots,
        profile.as_ref(),
        calling_pot(world),
        fresh,
        world.now,
    );
    let spending: Spending = pots
        .iter()
        .filter_map(|pot| Some((pot.id.clone(), budget::spend(world, pot)?)))
        .collect();
    let named = named.filter(|name| Some(*name) != here);
    Ok(Output::text(if as_json {
        status_json(&view, &spending, profile.as_ref(), named)
    } else {
        status_table(&view, &spending, profile.as_ref(), named, world.now)
    }))
}

/// The status table of [`render::status`], with the first line rewritten
/// when the table is about a profile `named` on the command line.
fn status_table(
    view: &Overview,
    spending: &Spending,
    profile: Option<&Resolved>,
    named: Option<&str>,
    now: Unix,
) -> String {
    let table = render::status(
        profile,
        view.own,
        view.mismatch,
        &view.ranked,
        &view.readings,
        spending,
        now,
    );
    let rest = table.split_once('\n').map_or("", |(_, rest)| rest);
    match named {
        Some(name) => format!("profile: {name} ({NAMED_BECAUSE})\n{rest}"),
        None => table,
    }
}

/// [`render::status_json`] as pretty text with a final newline, with the
/// `profile` member rewritten when the answer is about a profile `named` on
/// the command line.
fn status_json(
    view: &Overview,
    spending: &Spending,
    profile: Option<&Resolved>,
    named: Option<&str>,
) -> String {
    let mut value = render::status_json(
        profile,
        view.own,
        view.mismatch,
        &view.ranked,
        &view.readings,
        spending,
    );
    if let (Some(name), Some(members)) = (named, value.as_object_mut()) {
        let profile = json!({ "name": name, "because": NAMED_BECAUSE });
        members.insert("profile".to_string(), profile);
    }
    format!("{value:#}\n")
}

/// `tokendealer next`: the id of the pot to turn to next, for the profile
/// `named` or the one that applies here. That is [`rank::best`] of all pots
/// of the profile on readings taken now: the first usable one in the order
/// `status` shows. The status line and a threshold notice name their next
/// pot by the same rule. Where `run` would send a task is the other
/// question, with checks of its own ([`exec::handover_pot`]). Without a
/// profile, and without a pot that can take work, the answer is a refusal
/// that says why.
pub(super) fn next<'a>(world: &World<'a>, cwd: &Path, named: Option<&str>) -> Result<Output> {
    let config: &'a Config = world.config;
    let name = profile_name(world, cwd, named)?;
    let pots = config.pots_for(&name);
    let readings = dealer::readings(world, &pots, 0);
    let ranked = rank::rank(&pots, &readings, world.now);
    match rank::best(&ranked) {
        Some(best) => Ok(Output::text(format!("{}\n", best.pot.id))),
        None => Err(nothing_usable(&name, &ranked)),
    }
}

/// The profile `next` looks at: the one named on the command line, which must
/// exist, else the one that applies here.
fn profile_name(world: &World, cwd: &Path, named: Option<&str>) -> Result<String> {
    if let Some(name) = named {
        dealer::require_profile(world.config, name)?;
        return Ok(name.to_string());
    }
    match profile_here(world, cwd)? {
        Some(profile) => Ok(profile.profile),
        None => Err(no_profile(world)),
    }
}

/// The refusal of `next` for a profile none of whose pots can take work,
/// with the reason each pot gives.
fn nothing_usable(profile: &str, ranked: &[Ranked]) -> Error {
    if ranked.is_empty() {
        return Error::Policy(exec::no_pots(profile));
    }
    let reasons: Vec<String> = ranked
        .iter()
        .map(|entry| format!("{} ({})", entry.pot.id, entry.reason))
        .collect();
    Error::Policy(format!(
        "no pot of the profile {profile} can take work now: {}",
        render::printable(&reasons.join("; "))
    ))
}
