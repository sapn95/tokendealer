//! The `[pot.budget]` table: how fast a pot may be used up by handed-over
//! tasks, and on which models.

use serde::Deserialize;

use crate::clients::ClientKind;
use crate::error::Result;
use crate::glob;

use super::schema::{Pot, Unit};

/// The models that count as expensive unless a pot says otherwise.
const DEFAULT_EXPENSIVE: [&str; 2] = ["*opus*", "*fable*"];

/// The longest model name `--model` takes.
pub(crate) const MAX_MODEL_CHARS: usize = 100;

/// What a pot holds handed-over tasks to. Every amount is in the unit of the
/// pot's `limit`, credits where it has none. An amount that is left out
/// follows from what the pot has left; see [`crate::budget`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Budget {
    /// The most one run may use. A run that reaches it is ended.
    pub max_per_run: Option<f64>,
    /// The most the runs of any sixty minutes may use together.
    pub max_per_hour: Option<f64>,
    /// The most the pot may lose in one UTC day, sessions of your own
    /// included.
    pub max_per_day: Option<f64>,
    /// How many runs may be under way at the same time.
    pub max_parallel: Option<u32>,
    /// The model of a run that names none.
    pub default_model: Option<String>,
    /// The models a run may use, as globs; all of them when empty.
    pub models: Vec<String>,
    /// The models that need `--allow-expensive`, as globs.
    pub expensive: Vec<String>,
    /// The most the runs on expensive models may use in one UTC day.
    pub max_expensive_per_day: Option<f64>,
}

impl Default for Budget {
    /// Amounts that follow from the pot, every model allowed, and the
    /// largest models only when asked for.
    fn default() -> Self {
        Self {
            max_per_run: None,
            max_per_hour: None,
            max_per_day: None,
            max_parallel: None,
            default_model: None,
            models: Vec::new(),
            expensive: DEFAULT_EXPENSIVE.map(str::to_string).to_vec(),
            max_expensive_per_day: None,
        }
    }
}

impl Budget {
    /// Whether a run may use `model`.
    pub fn allows(&self, model: &str) -> bool {
        self.models.is_empty() || covers(&self.models, model)
    }

    /// Whether `model` needs `--allow-expensive`.
    pub fn is_expensive(&self, model: &str) -> bool {
        covers(&self.expensive, model)
    }

    /// The amounts with the key each stands under.
    fn amounts(&self) -> [(&'static str, Option<f64>); 4] {
        [
            ("max_per_run", self.max_per_run),
            ("max_per_hour", self.max_per_hour),
            ("max_per_day", self.max_per_day),
            ("max_expensive_per_day", self.max_expensive_per_day),
        ]
    }
}

/// Whether one of `globs` covers `model`, whatever the case.
fn covers(globs: &[String], model: &str) -> bool {
    globs.iter().any(|glob| glob::matches(glob, model, true))
}

/// Whether `model` is spelled like a model name.
pub(crate) fn is_model_name(model: &str) -> bool {
    let plain = |c: char| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@' | '[' | ']')
    };
    // A name that starts with `-` would be read by the client as a flag.
    let starts_well = model
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    starts_well && model.len() <= MAX_MODEL_CHARS && model.chars().all(plain)
}

impl Pot {
    /// What the pot's amounts are counted in: the unit of its limit, and
    /// credits without one.
    pub fn unit(&self) -> Unit {
        self.limit.map_or(Unit::Credits, |limit| limit.unit)
    }

    /// The budget handed-over tasks are held to: the pot's own table, or the
    /// default one. `None` for a Claude Code pot, whose usage is reported in
    /// percent and not as an amount a run could be measured by.
    pub fn guarded_by(&self) -> Option<Budget> {
        match self.client {
            ClientKind::ClaudeCode => None,
            ClientKind::Kiro | ClientKind::Copilot => Some(self.budget.clone().unwrap_or_default()),
        }
    }

    /// The model the pot's own `args` pick, if they pick one.
    pub fn model_in_args(&self) -> Option<&str> {
        let mut args = self.args.iter().map(String::as_str);
        while let Some(arg) = args.next() {
            if arg == "--model" {
                return args.next();
            }
            if let Some(model) = arg.strip_prefix("--model=") {
                return Some(model);
            }
        }
        None
    }

    /// Refuse a budget that could not hold: one on a client whose runs
    /// cannot be measured, an amount that is no positive number, no run at
    /// all, a glob that covers nothing, and a default model that a run would
    /// then be refused for.
    pub(super) fn check_budget(&self) -> Result<()> {
        let picks = |arg: &&String| *arg == "--model" || arg.starts_with("--model=");
        if self.args.iter().filter(picks).count() > 1 {
            return self.invalid("args pick a model more than once; only one can hold");
        }
        let Some(budget) = &self.budget else {
            return Ok(());
        };
        if self.client == ClientKind::ClaudeCode {
            return self.invalid(
                "budget is set, but Claude Code reports its usage in percent and not as an \
                 amount a run could be held to; remove it",
            );
        }
        for (key, amount) in budget.amounts() {
            if let Some(amount) = amount
                && !(amount.is_finite() && amount > 0.0)
            {
                return self.invalid(format!(
                    "budget.{key} is {amount}; it must be a finite number greater than zero"
                ));
            }
        }
        if budget.max_parallel == Some(0) {
            return self.invalid(
                "budget.max_parallel is 0; it must be at least 1. With executor = false a pot \
                 takes no tasks",
            );
        }
        let globs = [("models", &budget.models), ("expensive", &budget.expensive)];
        for (key, globs) in globs {
            if globs.iter().any(|glob| glob.trim().is_empty()) {
                return self.invalid(format!("budget.{key} has an empty entry"));
            }
        }
        self.check_default_model(budget)
    }

    /// Refuse a `default_model` that no run could use without asking for
    /// more, and one beside a model in `args`, of which only one can hold.
    fn check_default_model(&self, budget: &Budget) -> Result<()> {
        let Some(model) = &budget.default_model else {
            return Ok(());
        };
        if !is_model_name(model) {
            return self.invalid("budget.default_model is not a model name");
        }
        if self.model_in_args().is_some() {
            return self.invalid("budget.default_model is set, but args already picks a model");
        }
        if !budget.allows(model) {
            return self.invalid("budget.default_model is not among budget.models");
        }
        if budget.is_expensive(model) {
            return self.invalid(
                "budget.default_model is covered by budget.expensive, so every run without \
                 --model would be refused; name a cheaper one",
            );
        }
        Ok(())
    }
}
