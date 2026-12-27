//! The overview a session opens with.

use std::collections::BTreeMap;

use super::text::because;
use super::{World, handover};
use crate::config::{self, Pot};
use crate::exec;
use crate::process;
use crate::profile::Resolved;
use crate::quota::Reading;
use crate::rank::Ranked;
use crate::render;
use crate::time::Unix;

/// The overview a session opens with, at most five lines:
///
/// 1. `Profile work (remote git.example.com/team/repo matches git.example.com/*).`
/// 2. `This session draws from claude-private: 5h 66% left, 7d 39% left.`, or
///    without the windows when there is no reading; left out without a pot.
/// 3. `Pots for work, best first: kiro-work (98% left, resets in 3d 2h); claude-work (metered).`
///    with each pot written by [`crate::render::pot_summary`]; left out when
///    the profile has no pots.
/// 4. `texts.offload`, when the session may offload a task that holds none
///    of its data now; see [`crate::offload`].
/// 5. `texts.handover`, when a task that names no pot would go to another
///    pot than the session's own ([`crate::exec::handover_pot`], the rule
///    `run` goes by, on the readings given here) and that pot stands before
///    the session's own in `ranked`.
///
/// A control character in a line is written as a space, so that five lines
/// stay five.
pub fn brief(
    world: &World,
    profile: &Resolved,
    own: Option<&Pot>,
    ranked: &[Ranked],
    readings: &BTreeMap<String, Reading>,
) -> String {
    let lines: [Option<String>; 5] = [
        Some(format!(
            "Profile {} ({}).",
            profile.profile,
            because(profile)
        )),
        own.map(|pot| own_line(pot, readings.get(&pot.id), world.now)),
        (!ranked.is_empty()).then(|| ranked_line(&profile.profile, ranked, world.now)),
        offload_line(world, profile, own),
        handover_line(world, profile, own, ranked, readings),
    ];
    let lines = lines.iter().flatten().map(|line| render::printable(line));
    lines.collect::<Vec<String>>().join("\n")
}

/// The second line of the brief: the session's own pot and what each of its
/// windows has left.
fn own_line(pot: &Pot, reading: Option<&Reading>, now: Unix) -> String {
    let windows = reading.into_iter().flat_map(|reading| &reading.windows);
    let shares: Vec<String> = windows
        .map(|window| format!("{} {} left", window.name, render::percent(window.left(now))))
        .collect();
    if shares.is_empty() {
        format!("This session draws from {}.", pot.id)
    } else {
        format!("This session draws from {}: {}.", pot.id, shares.join(", "))
    }
}

/// The third line of the brief: the pots of the profile in the order to use
/// them.
fn ranked_line(profile: &str, ranked: &[Ranked], now: Unix) -> String {
    let pots: Vec<String> = ranked
        .iter()
        .map(|entry| render::pot_summary(entry, now))
        .collect();
    format!("Pots for {profile}, best first: {}.", pots.join("; "))
}

/// The last line of the brief: where a task can go instead.
///
/// The pot it names is the one `run` would take for a task that names none,
/// by the one rule for that ([`crate::exec::handover_pot`]): an executor,
/// flat unless `settings.run_metered` is on, its client on `PATH`, usable on
/// the readings the brief has, and its `require` entries holding. So the
/// line never sends the assistant to a command that would be refused.
///
/// `None` when there is no such pot, when it is the session's own, and when
/// the session's own pot stands before it in `ranked`: then staying is the
/// better choice.
fn handover_line(
    world: &World,
    profile: &Resolved,
    own: Option<&Pot>,
    ranked: &[Ranked],
    readings: &BTreeMap<String, Reading>,
) -> Option<String> {
    let stored = |_: &[&Pot]| readings.clone();
    let find = process::find_program;
    let next = exec::handover_pot(world, &profile.profile, find, stored).ok()?;
    let place = |pot: &Pot| ranked.iter().position(|entry| entry.pot.id == pot.id);
    // A session on a pot outside its profile has no place among `ranked`,
    // and so nothing to stay on.
    let places = own.and_then(place).zip(place(next));
    if places.is_some_and(|(own, next)| own <= next) {
        return None;
    }
    let values = [
        ("next", next.id.as_str()),
        (
            "program",
            handover::command_word(world).unwrap_or(handover::PROGRAM),
        ),
    ];
    let text = config::fill(&world.config.settings.texts.handover, &values);
    Some(handover::with_path_note(world, text))
}

/// The line that offers the offload, in the words of `texts.offload`, when
/// [`crate::offload::offer`] says the session can use it now.
fn offload_line(world: &World, profile: &Resolved, own: Option<&Pot>) -> Option<String> {
    let (pot, left) = crate::offload::offer(world, &profile.profile, own)?;
    let values = [
        ("pot", pot),
        ("percent", &left.to_string()),
        (
            "program",
            handover::command_word(world).unwrap_or(handover::PROGRAM),
        ),
    ];
    let text = config::fill(&world.config.settings.texts.offload, &values);
    Some(handover::with_path_note(world, text))
}
