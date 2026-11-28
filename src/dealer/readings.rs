//! Current readings of pots: what is stored, what a client says, and which of
//! the two a decision goes by.

use std::collections::BTreeMap;

use super::World;
use crate::clients::SourceCtx;
use crate::config::Pot;
use crate::quota::Reading;
use crate::time::Unix;

/// Current readings for `pots`, by pot id.
///
/// A stored reading younger than `max_age_secs`, and not from the future, is
/// used as it is. Otherwise the pot's adapter reads the client's local files,
/// limited to `world.max_bytes` new bytes, and what it returns is stored;
/// where an adapter returns nothing or fails, the stored reading is used
/// whatever its age. A failed read must never make a pot look better than
/// the last thing known about it: no reading counts as usable, and the
/// stored one may say that the pot is empty. A pot without any reading is
/// left out.
pub fn readings(world: &World, pots: &[&Pot], max_age_secs: i64) -> BTreeMap<String, Reading> {
    pots.iter()
        .filter_map(|pot| Some((pot.id.clone(), current_reading(world, pot, max_age_secs)?)))
        .collect()
}

/// The reading of one pot as [`readings`] describes it, or `None` when there
/// is none.
fn current_reading(world: &World, pot: &Pot, max_age_secs: i64) -> Option<Reading> {
    let stored = stored_reading(world, pot);
    let fresh = |reading: &Reading| is_fresh(reading, world.now, max_age_secs);
    if stored.as_ref().is_some_and(fresh) {
        return stored;
    }
    match (world.clients)(pot.client).read_usage(pot, &source_ctx(world)) {
        Ok(Some(reading)) => Some(keep_reading(world, pot, reading)),
        Ok(None) | Err(_) => stored,
    }
}

/// The reading the store holds for a pot. One that cannot be read is none:
/// readings come back with the next look at the client.
pub(crate) fn stored_reading(world: &World, pot: &Pot) -> Option<Reading> {
    world.store.reading(&pot.id).ok().flatten()
}

/// The stored readings of `pots`, by pot id, without asking any client. A
/// pot with none stored is left out.
pub(crate) fn stored_readings(world: &World, pots: &[&Pot]) -> BTreeMap<String, Reading> {
    pots.iter()
        .filter_map(|pot| Some((pot.id.clone(), stored_reading(world, pot)?)))
        .collect()
}

/// Whether a reading is young enough to be used without asking the client:
/// taken less than `max_age_secs` before `now`. A reading from the future is
/// not fresh, or a clock that was set back would keep it for good.
fn is_fresh(reading: &Reading, now: Unix, max_age_secs: i64) -> bool {
    (0..max_age_secs).contains(&now.saturating_sub(reading.observed_at))
}

/// What an adapter may look at when it reads usage for this world.
pub(crate) fn source_ctx<'a>(world: &World<'a>) -> SourceCtx<'a> {
    SourceCtx {
        store: world.store,
        home: &world.dirs.home,
        now: world.now,
        max_bytes: world.max_bytes,
    }
}

/// Store what a client said about `pot` and return it. The reading is filed
/// under the pot it was asked for, whatever name it carries. A store that
/// cannot be written costs the next call a fresh look and nothing else.
pub(crate) fn keep_reading(world: &World, pot: &Pot, reading: Reading) -> Reading {
    let reading = filed_under(pot, reading);
    let _ = world.store.put_reading(&reading);
    reading
}

/// Store what a session's status line said about `pot` and return what the
/// store then holds for it. Every session of a pot draws its own status
/// line, and one that has been idle for a while keeps showing what its last
/// answer said. So the reading is weighed against the stored one under the
/// lock of the store ([`Reading::kept_against`]): a window with the same
/// reset keeps the larger share, and a window is taken outright only when
/// its reset is later. Where the lock cannot be had, nothing is stored and
/// the reading is returned as it came: the next status line tries again.
///
/// Readings that tokendealer works out from all of a pot's logs, and the
/// count a client gives for `refresh`, replace the stored one as
/// [`keep_reading`] does: they see every session, and the client's own count
/// may well be lower than an estimate.
pub(crate) fn keep_status_reading(world: &World, pot: &Pot, reading: Reading) -> Reading {
    let reading = filed_under(pot, reading);
    let merged = world.store.merge_reading(&pot.id, |stored| {
        reading.clone().kept_against(stored.as_ref())
    });
    merged.unwrap_or(reading)
}

/// `reading` filed under the pot it was asked for, whatever name it carries.
fn filed_under(pot: &Pot, reading: Reading) -> Reading {
    Reading {
        pot: pot.id.clone(),
        ..reading
    }
}
