//! Asking clients for their usage.

use crate::clients::ExecPlan;
use crate::config::{Config, Pot};
use crate::dealer::{self, World};
use crate::error::Result;
use crate::process;
use crate::quota::Reading;

use super::USAGE_TIMEOUT_SECS;
use super::choose::unknown_pot;
use super::plan::with_environment;
use super::require::check_require;

/// Ask clients for authoritative usage and store what they say.
///
/// For each named pot, or every pot when `pot_ids` is empty, the adapter's
/// usage command is run through [`crate::process::capture`] in the home
/// directory, with the environment a handed-over task of that pot would get
/// and a time limit of `USAGE_TIMEOUT_SECS`; its output is cleaned with
/// [`crate::process::strip_ansi`] and given to the adapter. A pot whose
/// `require` does not hold is reported as failed and not started. The result
/// lists every pot that has a usage command with what came of it; a failure
/// of one pot does not stop the others. An unknown pot id is
/// [`crate::Error::Usage`], and then nothing is started at all.
pub fn refresh(
    world: &World,
    pot_ids: &[String],
) -> Result<Vec<(String, Result<Option<Reading>>)>> {
    let pots = pots_to_refresh(world.config, pot_ids)?;
    let asked = pots.into_iter().filter_map(|pot| {
        let adapter = (world.clients)(pot.client);
        let command = adapter.usage_command(pot, &world.dirs.home)?;
        Some((pot.id.clone(), ask_usage(world, pot, command)))
    });
    Ok(asked.collect())
}

/// The pots `refresh` was asked about, in the order they were named: all of
/// them when none is named.
pub(super) fn pots_to_refresh<'a>(config: &'a Config, pot_ids: &[String]) -> Result<Vec<&'a Pot>> {
    if pot_ids.is_empty() {
        return Ok(config.pots.iter().collect());
    }
    pot_ids
        .iter()
        .map(|id| config.pot(id).ok_or_else(|| unknown_pot(config, id)))
        .collect()
}

/// Run the usage command of one pot and store the reading that follows from
/// what it printed.
fn ask_usage(world: &World, pot: &Pot, command: ExecPlan) -> Result<Option<Reading>> {
    let plan = usage_plan(world, pot, command)?;
    let output = process::capture(&plan, &world.dirs.home, USAGE_TIMEOUT_SECS, world.env)?;
    let clean = process::strip_ansi(&output);
    let adapter = (world.clients)(pot.client);
    let reading = adapter.absorb_usage(pot, &clean, &dealer::source_ctx(world))?;
    Ok(reading.map(|reading| dealer::keep_reading(world, pot, reading)))
}

/// What is started for the usage `command` of a pot: the command with the
/// environment a handed-over task of that pot gets, so that it asks the
/// account the pot is for and no other, and its hooks stay silent. A pot
/// whose `require` does not hold gets no plan: asking an account that is not
/// the pot's would store its usage under the pot's name.
pub(super) fn usage_plan(world: &World, pot: &Pot, command: ExecPlan) -> Result<ExecPlan> {
    check_require(world, pot)?;
    Ok(with_environment(world, pot, command, process::covers))
}
