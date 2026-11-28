//! `tokendealer refresh`: ask the clients how much is used.

use std::collections::BTreeMap;

use super::output::Output;
use crate::dealer::World;
use crate::error::Result;
use crate::exec;
use crate::quota::Reading;
use crate::rank;
use crate::render;

/// `tokendealer refresh`: ask the clients and say, pot by pot, what came of
/// it. A pot that failed goes to standard error and decides the exit code,
/// the first failure winning; the others are still asked and shown.
///
/// A pot whose client has no command that prints usage is passed over when
/// every pot is asked, and said so by name when it was named: somebody who
/// asks about one pot should hear about that pot. Those lines come last.
pub(super) fn run(world: &World, pot_ids: &[String]) -> Result<Output> {
    let asked = exec::refresh(world, pot_ids)?;
    let silent = not_asked(pot_ids, &asked);
    if asked.is_empty() && silent.is_empty() {
        return Ok(Output::text(
            "no pot has a client that prints its usage\n".to_string(),
        ));
    }
    let mut output = Output::default();
    for (id, result) in asked {
        match result {
            Ok(reading) => output.push_line(&refreshed_line(world, &id, reading)),
            Err(error) => output.push_pot_failure(&id, &error),
        }
    }
    for id in silent {
        output.push_line(&no_usage_command_line(world, id));
    }
    Ok(output)
}

/// The pots that were named to `refresh` and are not among those it asked,
/// in the order they were named. `exec::refresh` asks every pot whose client
/// has a command that prints usage, so these are the ones whose client has
/// none.
pub(super) fn not_asked<'a>(
    pot_ids: &'a [String],
    asked: &[(String, Result<Option<Reading>>)],
) -> Vec<&'a str> {
    let was_asked = |id: &str| asked.iter().any(|(asked, _)| asked == id);
    let named = pot_ids.iter().map(String::as_str);
    named.filter(|id| !was_asked(id)).collect()
}

/// What `refresh` says about a named pot whose client has no command that
/// prints usage: the pot and the client, so that the answer cannot be read
/// as one about every pot.
fn no_usage_command_line(world: &World, id: &str) -> String {
    match world.config.pot(id) {
        Some(pot) => format!(
            "{id}: the client {} has no command that prints its usage",
            pot.client
        ),
        None => format!("{id}: its client has no command that prints its usage"),
    }
}

/// What `refresh` says about a pot whose client answered: the pot as
/// [`render::pot_summary`] writes it on its new reading, or that the answer
/// held no usage, with the pot, its client and the program that was asked.
pub(super) fn refreshed_line(world: &World, id: &str, reading: Option<Reading>) -> String {
    let Some(pot) = world.config.pot(id) else {
        return format!("{id}: the client printed no usage");
    };
    let Some(reading) = reading else {
        let program = (world.clients)(pot.client).program();
        return format!(
            "{id}: the client {} ({program}) printed no usage",
            pot.client
        );
    };
    let readings = BTreeMap::from([(pot.id.clone(), reading)]);
    let ranked = rank::rank(&[pot], &readings, world.now);
    ranked.first().map_or_else(
        || id.to_string(),
        |entry| render::printable(&render::pot_summary(entry, world.now)),
    )
}
