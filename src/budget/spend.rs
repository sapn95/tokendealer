//! What a pot spends, for `status`.

use crate::config::{Pot, Unit};
use crate::dealer::{self, World};

use super::alive::is_gone;
use super::amount;
use super::ledger::{HOUR, Ledger};
use super::limits::{limits, settled};

/// Seconds in a day.
const DAY: f64 = 86_400.0;

/// The shares of the period's quota at which `status` warns, highest first,
/// in percent.
const WARN_AT: [u8; 2] = [80, 50];

/// How fast a pot is being used up.
#[derive(Debug, Clone, PartialEq)]
pub struct Spend {
    /// What the amounts count.
    pub unit: Unit,
    /// Used since midnight UTC.
    pub today: f64,
    /// What the day may use; `None` when the quota is not known.
    pub day_limit: Option<f64>,
    /// Used by the handed-over runs that ended within the last hour.
    pub last_hour: f64,
    /// The average a day since the period began.
    pub per_day: f64,
    /// The runs under way.
    pub running: usize,
    /// The highest of 50 and 80 percent of the quota that has been passed.
    pub warning: Option<u8>,
}

/// What `pot` spends, by the client's logs and the ledger. `None` for a pot
/// that counts no amount, and for one nothing can be read of.
pub fn spend(world: &World, pot: &Pot) -> Option<Spend> {
    let budget = pot.guarded_by()?;
    let ctx = dealer::source_ctx(world);
    let tally = (world.clients)(pot.client).tally(pot, &ctx).ok().flatten();
    let ledger = Ledger::load(world, &pot.id).ok()?;
    if tally.is_none() && ledger.runs.is_empty() {
        return None;
    }
    let now = world.now;
    let used = settled(tally.as_ref(), &ledger, now);
    let limits = limits(pot, &budget, tally.as_ref(), used, now);
    let start = tally.map_or_else(|| crate::time::month_start(now), |tally| tally.start);
    // The first day counts as a whole one, or its first hour would read as a
    // pace no month could hold.
    let days = (now.saturating_sub(start) as f64 / DAY).max(1.0);
    let quota = tally
        .and_then(|tally| tally.limit)
        .or(pot.limit.map(|limit| limit.amount));
    let share = quota.map(|quota| used.period / quota * 100.0);
    let passed = |percent: &u8| share.is_some_and(|share| share >= f64::from(*percent));
    Some(Spend {
        unit: pot.unit(),
        today: used.today,
        day_limit: limits.per_day,
        last_hour: ledger.ended_since(now - HOUR),
        per_day: used.period / days,
        running: ledger
            .active()
            .filter(|run| !is_gone(world.store.root(), &run.id))
            .count(),
        warning: WARN_AT.into_iter().find(passed),
    })
}

impl Spend {
    /// The spending in words for the note of `status`:
    /// `over 50% of the period used; today 12 of 63.3 credits; 40 a day so
    /// far; 12 in the last hour; 1 run under way`. The parts that say
    /// nothing are left out.
    pub fn in_words(&self) -> String {
        let unit = unit_name(self.unit);
        let today = amount(self.today);
        let mut parts = Vec::new();
        if let Some(percent) = self.warning {
            parts.push(format!("WARNING: over {percent}% of the period used"));
        }
        parts.push(match self.day_limit {
            Some(limit) => format!("today {today} of {} {unit}", amount(limit)),
            None => format!("today {today} {unit}"),
        });
        parts.push(format!("{} a day so far", amount(self.per_day)));
        if self.last_hour > 0.0 {
            parts.push(format!("{} in the last hour", amount(self.last_hour)));
        }
        match self.running {
            0 => {}
            1 => parts.push("1 run under way".to_string()),
            more => parts.push(format!("{more} runs under way")),
        }
        parts.join("; ")
    }
}

/// A unit as the configuration spells it.
pub(crate) fn unit_name(unit: Unit) -> &'static str {
    match unit {
        Unit::Credits => "credits",
        Unit::Requests => "requests",
    }
}
