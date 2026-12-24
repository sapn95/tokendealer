//! Sessions that draw from a pot their profile may not use.

use super::readings::stored_readings;
use super::session::SessionPot;
use super::text::{because, pot_ids, said};
use super::{NONE, World};
use crate::clients::ClientKind;
use crate::config::Pot;
use crate::profile::Resolved;
use crate::rank;

/// Whether a session that draws from `pot` runs outside `profile`: its pot
/// is known and does not allow the profile, or its client has pots and none
/// of them fits the session. A client without pots is never outside. This is
/// the one statement of step 5 of [`handle`](super::handle); the status line and `status`
/// mark a mismatch by it as well.
pub(crate) fn is_outside(profile: &Resolved, pot: SessionPot) -> bool {
    match pot {
        SessionPot::Known(pot) => !pot.allows(&profile.profile),
        SessionPot::Unidentified => true,
        SessionPot::NoPots => false,
    }
}

/// What is said about a session whose pot is outside its profile, or `None`
/// when [`is_outside`] says it is not.
pub(super) fn outside_text(
    world: &World,
    client: ClientKind,
    profile: &Resolved,
    pot: SessionPot,
) -> Option<String> {
    if !is_outside(profile, pot) {
        return None;
    }
    let texts = &world.config.settings.texts;
    let because = because(profile);
    let allowed = allowed_pots(world, profile);
    let mut values = vec![
        ("profile", profile.profile.as_str()),
        ("because", &because),
        ("allowed", &allowed),
    ];
    // A session that is outside its profile has a pot of its own or none
    // that can be told; each has its own text.
    Some(match pot.pot() {
        Some(pot) => {
            values.push(("pot", &pot.id));
            said(&texts.mismatch, &values)
        }
        None => {
            values.push(("client", client.as_str()));
            said(&texts.unknown_pot, &values)
        }
    })
}

/// The ids of the pots `profile` may use, best first, as a text lists them.
/// Best first is judged on stored readings, so that the list says where to
/// turn and not only what the configuration holds.
pub(super) fn allowed_pots(world: &World, profile: &Resolved) -> String {
    let pots = world.config.pots_for(&profile.profile);
    let ranked = rank::rank(&pots, &stored_readings(world, &pots), world.now);
    let in_order: Vec<&Pot> = ranked.iter().map(|entry| entry.pot).collect();
    pot_ids(&in_order)
}

/// The key under which a mismatch warning is remembered: once per profile and
/// pot, so that a session that moves to another profile is told again.
pub(super) fn mismatch_key(profile: &str, pot: Option<&Pot>) -> String {
    let pot = pot.map_or(NONE, |pot| pot.id.as_str());
    format!("mismatch/{profile}/{pot}")
}
