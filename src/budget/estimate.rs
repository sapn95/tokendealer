//! What a run is likely to use.

use crate::clients::Model;
use crate::config::{Budget, Unit};
use crate::time::Unix;

use super::ledger::{Ledger, Run};

/// How many calls of a model a task takes, for an estimate without history.
const EXPECTED_CALLS: f64 = 20.0;

/// How many measured runs an estimate looks back on.
const LOOK_BACK_RUNS: usize = 5;

/// How old a measured run may be to say something about the next, in
/// seconds: a week.
const LOOK_BACK_SECS: i64 = 7 * 86_400;

/// Parts of the names of small models.
const SMALL: [&str; 5] = ["haiku", "mini", "nano", "flash", "small"];

/// An estimate and what it rests on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Estimate {
    /// The amount.
    pub(super) amount: f64,
    /// How many measured runs it is the average of; 0 when it follows from
    /// the size of the model alone.
    pub(super) runs: usize,
}

/// How a model is weighed when no run on it has been measured.
#[derive(Debug, Clone, Copy)]
pub(super) struct Scale<'a> {
    /// The pot's budget, which says what counts as expensive.
    pub(super) budget: &'a Budget,
    /// What the pot counts.
    pub(super) unit: Unit,
    /// What one call of an ordinary model costs, in credits.
    pub(super) per_call: f64,
    /// The models the client offers, with the multiplier in their note.
    pub(super) models: &'a [Model],
}

impl Scale<'_> {
    /// How much dearer than an ordinary model `model` is: the multiplier the
    /// client states, or one that goes with its size. No name is the
    /// client's own choice, which is taken for an ordinary model.
    pub(super) fn multiplier(&self, model: Option<&str>) -> f64 {
        let Some(model) = model else {
            return 1.0;
        };
        let listed = self.models.iter().find(|known| known.id == model);
        if let Some(stated) = listed.and_then(|known| stated_multiplier(known.note.as_deref()?)) {
            return stated;
        }
        let name = model.to_ascii_lowercase();
        let expensive = self.budget.is_expensive(model);
        match self.unit {
            // A premium request of the largest models counts as fifteen.
            Unit::Requests if expensive => 15.0,
            Unit::Credits if expensive => 5.0,
            _ if SMALL.iter().any(|part| name.contains(part)) => 0.33,
            _ => 1.0,
        }
    }

    /// What `calls` calls of `model` cost.
    pub(super) fn cost_of(&self, model: Option<&str>, calls: f64) -> f64 {
        let multiplier = self.multiplier(model);
        match self.unit {
            Unit::Credits => multiplier * self.per_call * calls,
            // One prompt is one premium request times the multiplier,
            // however many calls the task takes.
            Unit::Requests => multiplier,
        }
    }
}

/// The multiplier in a model's note, such as `default, 1.3x credits`.
fn stated_multiplier(note: &str) -> Option<f64> {
    let words = note.split([' ', ',']);
    let mut multipliers = words.filter_map(|word| word.strip_suffix('x')?.parse::<f64>().ok());
    multipliers.find(|value| value.is_finite() && *value > 0.0)
}

/// What a run on `model` is likely to use at `now`: the average of the last
/// measured runs on that model, or without one what a task of usual length
/// costs on a model of that size.
///
/// A run that was ended at its limit counts with that limit. What it used
/// beyond is the overshoot of one call, and an estimate above the limit would
/// refuse every run after it.
pub(super) fn estimate(ledger: &Ledger, scale: &Scale, model: Option<&str>, now: Unix) -> Estimate {
    let measured = |run: &&Run| run.measures(model, now - LOOK_BACK_SECS);
    let recent = ledger.runs.iter().rev().filter(measured);
    let amounts: Vec<f64> = recent
        .take(LOOK_BACK_RUNS)
        .map(|run| run.counts().min(run.cap))
        .collect();
    if amounts.is_empty() {
        return Estimate {
            amount: scale.cost_of(model, EXPECTED_CALLS),
            runs: 0,
        };
    }
    Estimate {
        amount: amounts.iter().sum::<f64>() / amounts.len() as f64,
        runs: amounts.len(),
    }
}
