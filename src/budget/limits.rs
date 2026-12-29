//! The amounts a pot's runs are held to, and whether a run fits them.

use crate::clients::{ClientKind, Tally};
use crate::config::{Budget, Pot, Unit};
use crate::time::{self, Unix};

use super::amount;
use super::ledger::{HOUR, Ledger};

/// The share of the period's quota one run may use unless the pot says
/// otherwise: a twentieth.
const RUN_SHARE: f64 = 0.05;

/// The share of the period's quota the expensive models may use in a day
/// unless the pot says otherwise: a tenth.
const EXPENSIVE_SHARE: f64 = 0.1;

/// The share of the day's budget one hour may use unless the pot says
/// otherwise: a quarter.
const HOUR_SHARE: f64 = 0.25;

/// The limit per run where the size of the quota is not known, in credits.
const RUN_WITHOUT_QUOTA: f64 = 100.0;

/// The least a limit per run comes to by itself, in credits: below it an
/// ordinary task would never fit a small quota.
const LEAST_RUN: f64 = 30.0;

/// How far an amount may lie above a limit and still count as on it.
const ROUNDING: f64 = 1e-6;

/// What the pot has used beyond the runs under way.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Settled {
    /// Since midnight UTC, sessions of the user's own included.
    pub(super) today: f64,
    /// In the period.
    pub(super) period: f64,
}

/// The limits of a pot at one moment, all in the unit of the pot. `None` is
/// no limit, because nothing says how large the quota is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Limits {
    /// For one run.
    pub(super) per_run: f64,
    /// For the runs of sixty minutes.
    pub(super) per_hour: Option<f64>,
    /// For the pot in one UTC day.
    pub(super) per_day: Option<f64>,
    /// For the expensive runs of one UTC day.
    pub(super) expensive_per_day: f64,
    /// For the period: the quota less the pot's reserve.
    pub(super) period: Option<f64>,
}

/// What has been used, from the client's counts and the ledger.
///
/// A client whose logs hold the runs counts them itself. The ledger is then
/// only asked in case the client's log of a run is gone, so the higher of
/// the two holds. Where the logs miss the runs, the ledger's are added.
pub(super) fn settled(tally: Option<&Tally>, ledger: &Ledger, now: Unix) -> Settled {
    let runs_today = ledger.ended_since(time::day_start(now));
    let Some(tally) = tally else {
        return Settled {
            today: runs_today,
            period: ledger.ended_since(time::month_start(now)),
        };
    };
    match tally.runs_missing_from {
        Some(from) => Settled {
            today: tally.today + runs_today,
            period: tally.used + ledger.ended_since(from),
        },
        None => Settled {
            today: tally.today.max(runs_today),
            period: tally.used.max(ledger.ended_since(tally.start)),
        },
    }
}

/// The limits of `pot` under `budget`. An amount the budget leaves out
/// follows from the quota: a twentieth for a run, and for the day what the
/// period had left this morning, spread over the working days it still has.
pub(super) fn limits(
    pot: &Pot,
    budget: &Budget,
    tally: Option<&Tally>,
    settled: Settled,
    now: Unix,
) -> Limits {
    let quota = tally
        .and_then(|tally| tally.limit)
        .or(pot.limit.map(|limit| limit.amount));
    let least = match pot.unit() {
        Unit::Credits => LEAST_RUN,
        Unit::Requests => 1.0,
    };
    let share = |share: f64| quota.map_or(RUN_WITHOUT_QUOTA, |quota| (quota * share).max(least));
    let per_run = budget.max_per_run.unwrap_or_else(|| share(RUN_SHARE));
    let period = quota.map(|quota| quota * (1.0 - f64::from(pot.reserve_percent) / 100.0));
    let reset = tally.map_or_else(|| time::next_month_start(now), |tally| tally.reset);
    let spread = |period: f64| {
        let this_morning = (period - (settled.period - settled.today)).max(0.0);
        this_morning / f64::from(time::working_days_left(now, reset))
    };
    let per_day = budget.max_per_day.or(period.map(spread));
    let hour_of = |day: f64| (day * HOUR_SHARE).max(per_run);
    Limits {
        per_run,
        per_hour: budget.max_per_hour.or(per_day.map(hour_of)),
        per_day,
        expensive_per_day: budget
            .max_expensive_per_day
            .unwrap_or_else(|| share(EXPENSIVE_SHARE)),
        period,
    }
}

/// How many runs of a pot may be under way at once: what its budget says, or
/// one on Copilot, where a run draws on the quota with every call, and four
/// on Kiro.
pub(super) fn slots(pot: &Pot, budget: &Budget) -> usize {
    let usual = match pot.client {
        ClientKind::Copilot => 1,
        ClientKind::Kiro | ClientKind::ClaudeCode => 4,
    };
    usize::try_from(budget.max_parallel.unwrap_or(usual)).unwrap_or(usize::MAX)
}

/// What is to become of a run that asks to start.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Verdict {
    /// It may start, and use this much.
    Admit(f64),
    /// It may start once the runs before it are done; the reason, for people.
    Wait(String),
    /// It may not start; the reason, for people.
    Refuse(String),
}

/// A run that asks to start.
#[derive(Debug, Clone, Copy)]
pub(super) struct Asked<'a> {
    /// Its model.
    pub(super) model: Option<&'a str>,
    /// Whether that model counts as expensive.
    pub(super) expensive: bool,
    /// What it is likely to use.
    pub(super) estimate: f64,
    /// How many runs may be under way.
    pub(super) slots: usize,
}

/// One limit with what counts against it.
struct Room {
    /// What the limit is for, in words that follow "of".
    what: &'static str,
    /// The limit.
    limit: f64,
    /// What has been used.
    used: f64,
    /// What the runs under way are expected to add.
    reserved: f64,
    /// What they are allowed to add.
    granted: f64,
}

impl Room {
    /// What is left once the runs under way have used what they reserved.
    fn left(&self) -> f64 {
        (self.limit - self.used - self.reserved).max(0.0)
    }

    /// What is left even if the runs under way use all they are allowed to.
    fn sure(&self) -> f64 {
        self.limit - self.used - self.granted
    }
}

/// Decide about a run: refuse one that cannot fit whatever the runs under
/// way come to, let one wait that has to see them end first, and admit any
/// other. It may use the smallest amount a limit has room for once the runs
/// under way have used all they may, and always as much as it is expected to:
/// runs side by side can go past a limit by their estimates and no further.
///
/// A run also waits while others are under way and no run on its model has
/// been measured within the last hour. The first of a batch is the probe:
/// its real cost is the estimate the others are then judged by.
pub(super) fn decide(
    asked: &Asked,
    limits: &Limits,
    settled: Settled,
    ledger: &Ledger,
    now: Unix,
) -> Verdict {
    let estimate = asked.estimate;
    if estimate > limits.per_run + ROUNDING {
        return Verdict::Refuse(format!(
            "it would use about {}, and one run may use {}",
            amount(estimate),
            amount(limits.per_run)
        ));
    }
    let rooms = rooms(asked, limits, settled, ledger, now);
    let too_small = |room: &&Room| estimate > room.limit - room.used + ROUNDING;
    if let Some(room) = rooms.iter().find(too_small) {
        return Verdict::Refuse(format!(
            "it would use about {}, and {} of the {} for {} are left",
            amount(estimate),
            amount((room.limit - room.used).max(0.0)),
            amount(room.limit),
            room.what
        ));
    }
    let active = ledger.active().count();
    if active >= asked.slots {
        return Verdict::Wait(format!(
            "{active} of {} runs at a time are under way",
            asked.slots
        ));
    }
    if let Some(room) = rooms.iter().find(|room| estimate > room.left() + ROUNDING) {
        return Verdict::Wait(format!(
            "the runs under way may use up what is left for {}",
            room.what
        ));
    }
    if active > 0 && !measured_lately(asked.model, ledger, now) {
        return Verdict::Wait(
            "the first run on this model is under way, and its real cost decides about the next"
                .to_string(),
        );
    }
    let least = rooms.iter().map(Room::sure).fold(limits.per_run, f64::min);
    Verdict::Admit(least.max(estimate))
}

/// The limits beyond the one per run that hold for a run, each with what
/// counts against it.
fn rooms(
    asked: &Asked,
    limits: &Limits,
    settled: Settled,
    ledger: &Ledger,
    now: Unix,
) -> Vec<Room> {
    let reserved = ledger.reserved();
    let room = |what, limit: Option<f64>, used, reserved| {
        limit.map(|limit| Room {
            what,
            limit,
            used,
            reserved,
            granted: ledger.granted(false),
        })
    };
    let expensive = asked.expensive.then_some(limits.expensive_per_day);
    let mut rooms = [
        room("the period", limits.period, settled.period, reserved),
        room("today", limits.per_day, settled.today, reserved),
        room(
            "sixty minutes",
            limits.per_hour,
            ledger.ended_since(now - HOUR),
            reserved,
        ),
        room(
            "expensive models today",
            expensive,
            ledger.expensive_today(now),
            ledger.expensive_reserved(),
        ),
    ];
    if let [.., Some(expensive)] = &mut rooms {
        expensive.granted = ledger.granted(true);
    }
    rooms.into_iter().flatten().collect()
}

/// Whether a run on `model` ended within the last hour with its cost known.
fn measured_lately(model: Option<&str>, ledger: &Ledger, now: Unix) -> bool {
    ledger
        .runs
        .iter()
        .any(|run| run.measures(model, now - HOUR))
}
