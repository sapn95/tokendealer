//! The pots a table or a status line shows, ranked, with what is known of
//! them. Shared by `status` and `statusline`.

use std::collections::BTreeMap;

use crate::config::Pot;
use crate::dealer::{self, SessionPot, World};
use crate::profile::Resolved;
use crate::quota::Reading;
use crate::rank::{self, Ranked};
use crate::time::Unix;

/// The pots a table or a status line shows, with what is known of them.
pub(super) struct Overview<'a> {
    /// The pot the session draws from, when that can be told.
    pub(super) own: Option<&'a Pot>,
    /// Whether the session runs on a pot outside its profile.
    pub(super) mismatch: bool,
    /// The pots in the order to use them.
    pub(super) ranked: Vec<Ranked<'a>>,
    /// The readings of the pots, and of the session's own pot, by pot id.
    pub(super) readings: BTreeMap<String, Reading>,
}

/// Rank `pots` for a session of `profile` that draws from `session`, on the
/// readings `read` gives. `session` is `None` for a command that no client
/// session started. The mismatch is judged by [`dealer::is_outside`], the
/// rule the hooks warn and refuse by, so that a table can never disagree
/// with a hook about it. The session's own pot is read as well, also where
/// it is not among `pots`.
pub(super) fn overview<'a>(
    pots: &[&'a Pot],
    profile: Option<&Resolved>,
    session: Option<SessionPot<'a>>,
    read: impl FnOnce(&[&Pot]) -> BTreeMap<String, Reading>,
    now: Unix,
) -> Overview<'a> {
    let own = session.and_then(SessionPot::pot);
    let readings = read(&dealer::with_own(pots, own));
    let outside = |(profile, pot)| dealer::is_outside(profile, pot);
    Overview {
        own,
        mismatch: profile.zip(session).is_some_and(outside),
        ranked: rank::rank(pots, &readings, now),
        readings,
    }
}

/// The readings the store holds for `pots`, by pot id, without a look at any
/// client.
pub(super) fn stored_readings(world: &World, pots: &[&Pot]) -> BTreeMap<String, Reading> {
    pots.iter()
        .filter_map(|pot| Some((pot.id.clone(), dealer::stored_reading(world, pot)?)))
        .collect()
}
