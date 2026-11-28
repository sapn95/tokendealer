//! The order in which pots should be used.
//!
//! The aim is to use up what would otherwise expire and to leave paid-per-use
//! pots for last. A pot that will lose the most unused quota at its next reset
//! goes first.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::config::{Cost, Pot};
use crate::quota::Reading;
use crate::time::{self, Unix};

/// How far a share may lie from a threshold and still count as on it. Shares
/// arrive as decimal percentages, and `1.0 - 0.95` is a hair more than `0.05`
/// in binary; without this slack a pot exactly at its reserve would pass as
/// ready.
const ROUNDING: f64 = 1e-9;

/// The pressure assumed for a pot whose pressure is unknown: neither ahead of
/// its window nor behind it.
const NEUTRAL_PRESSURE: f64 = 1.0;

/// Whether a pot can take work right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// There is quota above the reserve.
    Ready,
    /// Nothing is known yet; assumed usable.
    Unknown,
    /// Only the reserve is left.
    Reserved,
    /// Nothing is left until the next reset.
    Exhausted,
}

impl State {
    /// Whether work may be handed to a pot in this state.
    pub fn usable(self) -> bool {
        matches!(self, Self::Ready | Self::Unknown)
    }
}

/// A pot with its place in the order and the reason for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Ranked<'a> {
    /// The pot.
    pub pot: &'a Pot,
    /// Whether it can take work.
    pub state: State,
    /// The share left in its emptiest window.
    pub left: Option<f64>,
    /// Its pressure; see [`crate::quota::Reading::pressure`].
    pub pressure: Option<f64>,
    /// When its binding window resets.
    pub resets_at: Option<Unix>,
    /// One short clause for people: why it stands where it stands.
    pub reason: String,
}

/// Put `pots` in the order to use them.
///
/// A pot without a reading, or whose reading has no windows, is
/// [`State::Unknown`]. One with nothing left is [`State::Exhausted`], one with
/// no more than its `reserve_percent` left is [`State::Reserved`], and any
/// other is [`State::Ready`].
///
/// The order compares, in turn:
///
/// 1. usable before not usable;
/// 2. higher `priority`;
/// 3. flat before metered;
/// 4. higher pressure, where an unknown pressure counts as 1.0;
/// 5. ready before unknown;
/// 6. the position in `pots`.
///
/// A pot's pressure is that of its reading, see
/// [`crate::quota::Reading::pressure`]: the lowest of its windows when one of
/// them is running hot, and otherwise that of its longest window, which is
/// the quota that expires.
///
/// Pressure is looked at before the state, so a pot nothing is known about
/// counts as one that is exactly on pace: it goes behind a pot that would
/// let quota expire and ahead of one that is known to be running hot. Only
/// between pots of equal pressure does the one with a reading go first.
///
/// Pots that are not usable stay ordered by when they reset, soonest first,
/// with those of unknown reset last; the rules above only settle what is
/// left between two of them.
pub fn rank<'a>(
    pots: &[&'a Pot],
    readings: &BTreeMap<String, Reading>,
    now: Unix,
) -> Vec<Ranked<'a>> {
    let mut ranked: Vec<Ranked<'a>> = pots
        .iter()
        .map(|pot| assess(pot, readings.get(&pot.id), now))
        .collect();
    // The sort is stable, so pots that tie on every rule keep their position
    // in `pots`. That is the last rule of the order.
    ranked.sort_by(compare);
    ranked
}

/// Judge one pot on its own: its state, its numbers and the reason given for
/// them. The order among pots is decided afterwards, in [`compare`].
fn assess<'a>(pot: &'a Pot, reading: Option<&Reading>, now: Unix) -> Ranked<'a> {
    let left = reading.and_then(|reading| reading.left(now));
    let state = state_of(left, pot.reserve_percent);
    let resets_at = reading.and_then(|reading| reading.next_reset(now));
    Ranked {
        pot,
        state,
        left,
        pressure: reading.and_then(|reading| reading.pressure(now)),
        resets_at,
        reason: reason(pot, state, left, resets_at, now),
    }
}

/// The state that follows from the share left and the pot's reserve. `None`
/// means there is no reading, or one without windows.
fn state_of(left: Option<f64>, reserve_percent: u8) -> State {
    let Some(left) = left else {
        return State::Unknown;
    };
    let reserve = f64::from(reserve_percent) / 100.0;
    if left <= ROUNDING {
        State::Exhausted
    } else if left <= reserve + ROUNDING {
        State::Reserved
    } else {
        State::Ready
    }
}

/// The order of two assessed pots; `Less` means `a` is used first. The rules
/// are those of [`rank`], one per line, minus the last one, which the stable
/// sort supplies.
fn compare(a: &Ranked, b: &Ranked) -> Ordering {
    b.state
        .usable()
        .cmp(&a.state.usable())
        .then_with(|| by_reset(a, b))
        .then_with(|| b.pot.priority.cmp(&a.pot.priority))
        .then_with(|| is_metered(a).cmp(&is_metered(b)))
        .then_with(|| pressure_of(b).total_cmp(&pressure_of(a)))
        // `State` is declared in order of preference, ready first.
        .then_with(|| a.state.cmp(&b.state))
}

/// The order of two pots that cannot take work: the one that comes back
/// sooner first, one of unknown reset last. Usable pots are not ordered by
/// their reset, so with one of those in the pair this rule has no say.
fn by_reset(a: &Ranked, b: &Ranked) -> Ordering {
    if a.state.usable() || b.state.usable() {
        return Ordering::Equal;
    }
    // `false` sorts before `true`, which puts a known reset first.
    let key = |entry: &Ranked| (entry.resets_at.is_none(), entry.resets_at.unwrap_or(0));
    key(a).cmp(&key(b))
}

/// Whether every use of the pot is billed. `false` sorts before `true`, which
/// puts flat pots first.
fn is_metered(entry: &Ranked) -> bool {
    entry.pot.cost == Cost::Metered
}

/// The pressure to compare a pot by; an unknown one counts as neutral. That
/// holds for a pot without a reading as much as for a reading without a reset
/// time, and for one whose windows have all passed their reset since they
/// were read.
fn pressure_of(entry: &Ranked) -> f64 {
    entry.pressure.unwrap_or(NEUTRAL_PRESSURE)
}

/// One short clause on why a pot stands where it stands, such as
/// `98% left, resets in 3d 2h`. A metered pot says so first, because that is
/// what puts it behind the flat ones.
fn reason(
    pot: &Pot,
    state: State,
    left: Option<f64>,
    resets_at: Option<Unix>,
    now: Unix,
) -> String {
    let until_reset = resets_at.map(|reset| time::human_duration(reset.saturating_sub(now)));
    let clause = match (state, until_reset) {
        (State::Unknown, _) => "nothing known yet".to_string(),
        (State::Reserved, _) => format!("only the {}% reserve is left", pot.reserve_percent),
        (State::Exhausted, Some(span)) => format!("empty until the reset in {span}"),
        (State::Exhausted, None) => "empty, reset unknown".to_string(),
        (State::Ready, Some(span)) => format!("{}% left, resets in {span}", whole_percent(left)),
        (State::Ready, None) => format!("{}% left", whole_percent(left)),
    };
    if pot.cost == Cost::Metered {
        format!("metered, {clause}")
    } else {
        clause
    }
}

/// A share as a whole percentage between 0 and 100, rounded half up; an
/// unknown share is 0. [`crate::render::percent`] states the same rule for
/// the status table.
fn whole_percent(share: Option<f64>) -> u8 {
    // The cast cannot wrap: the value is already between 0 and 100.
    (share.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).round() as u8
}

/// The pot to use next: the first usable one.
pub fn best<'a, 'b>(ranked: &'b [Ranked<'a>]) -> Option<&'b Ranked<'a>> {
    ranked.iter().find(|entry| entry.state.usable())
}

#[cfg(test)]
mod tests;
