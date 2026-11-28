//! What each pot has to go on: its `require` files, its reading and its limit.

use crate::config::{Cost, Pot};
use crate::dealer::World;
use crate::error::Result;
use crate::exec;
use crate::time;

use super::Check;

/// Whether the `require` files of a pot hold; no check for a pot that
/// requires nothing. The refusal `run` would give is the finding: it names
/// the file and says what to do.
pub(super) fn require_check(world: &World, pot: &Pot) -> Option<Check> {
    if pot.require.is_empty() {
        return None;
    }
    let held: Result<()> = exec::check_require(world, pot);
    Some(match held {
        Ok(()) => Check::passed(format!("pot {}: its require files hold", pot.id)),
        Err(error) => Check::failed(format!("pot {}: {error}", pot.id)),
    })
}

/// Whether a reading of the pot is stored, how old it is, and whether it
/// knows the pot's limit. The store is asked and no client: this says what
/// `status` has to go on. A pot without a reading is said by
/// [`no_reading`], and a reading that knows no limit by [`no_limit`].
pub(super) fn reading_check(world: &World, pot: &Pot) -> Check {
    let id = &pot.id;
    let Some(reading) = world.store.reading(id).ok().flatten() else {
        return no_reading(world, pot);
    };
    let age = age(world.now.saturating_sub(reading.observed_at));
    let known = format!("pot {id}: reading from {}, taken {age}", reading.source);
    if reading.windows.is_empty() {
        no_limit(world, pot, &known)
    } else {
        Check::passed(format!("{known}; its limit is known"))
    }
}

/// What is said about a pot whose reading has no window, which is a reading
/// that knows no limit; `known` is what the line says about the reading. A
/// metered pot is in order, as it is without a reading: it has no quota to
/// measure. A flat pot gets a note with the [`limit_advice`]. It is no
/// failure, because everything `doctor` is there to find works on such a
/// machine: the client, its hooks and the reading. Only a number is missing
/// that nobody has stated yet.
fn no_limit(world: &World, pot: &Pot, known: &str) -> Check {
    if pot.cost == Cost::Metered {
        return Check::passed(format!("{known}; metered, no quota to read"));
    }
    Check::note(format!("{known}; {}", limit_advice(world, pot)))
}

/// What makes the limit of a flat pot known whose reading knows none.
///
/// - The pot has a `limit` by now: the reading was taken before, and the
///   next look at the client measures against it. `status` takes that look.
/// - The client has a command that prints usage
///   ([`crate::clients::Client::usage_command`]): `refresh` asks it, and the
///   client's own count is the better answer than a number in a file.
/// - The client has none: `refresh` would pass the pot over, so only a
///   `limit` in the configuration is named.
fn limit_advice(world: &World, pot: &Pot) -> String {
    let program = world.program;
    if pot.limit.is_some() {
        return format!("it does not know the `limit` of the pot yet: run: {program} status");
    }
    let adapter = (world.clients)(pot.client);
    match adapter.usage_command(pot, &world.dirs.home) {
        Some(_) => {
            format!("its limit is not known: run: {program} refresh (or set `limit` for the pot)")
        }
        None => "its limit is not known: set `limit` for the pot".to_string(),
    }
}

/// What is said about a pot no reading is stored for. A metered pot is in
/// order, because it has no quota anybody could read. A flat pot gets a
/// note that says how a reading comes about: the client has not been used
/// yet, which is no fault of the installation. That the limit is not known
/// is only said of a pot whose limit has to come from a reading; one with a
/// `limit` of its own in the configuration has it already. The line sends
/// nobody to `refresh`: using the client once brings a reading on every
/// client, and `refresh` has nothing to ask on a client without a command
/// that prints usage.
fn no_reading(world: &World, pot: &Pot) -> Check {
    let id = &pot.id;
    if pot.cost == Cost::Metered {
        return Check::passed(format!("pot {id}: metered, no quota to read"));
    }
    let limit = match pot.limit {
        Some(_) => "",
        None => ", so its limit is not known",
    };
    Check::note(format!(
        "pot {id}: no reading yet{limit}; use the client once, then run: {} status",
        world.program
    ))
}

/// How long ago something was, for people: `2h 10m ago`, and `just now`
/// for a reading of this very second or one whose clock ran ahead.
fn age(seconds: i64) -> String {
    if seconds > 0 {
        format!("{} ago", time::human_duration(seconds))
    } else {
        "just now".to_string()
    }
}
