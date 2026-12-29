//! The runs of one pot and what each of them used.
//!
//! One small file per pot, changed only under the lock of the store. It
//! holds times, amounts, model names and session ids, and nothing of a task.

use serde::{Deserialize, Serialize};

use crate::dealer::World;
use crate::error::Result;
use crate::store::safe_name;
use crate::time::{self, Unix};

/// How long a finished run is kept, in seconds: a month, and a little more.
const KEPT_SECS: i64 = 35 * 86_400;

/// The most runs a ledger keeps, so that the file stays small.
const KEPT_RUNS: usize = 1_000;

/// Seconds in an hour.
pub(super) const HOUR: i64 = 3_600;

/// The runs of one pot, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Ledger {
    /// The runs.
    #[serde(default)]
    pub(super) runs: Vec<Run>,
}

/// One run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Run {
    /// Its id, which is also the client's session where the client takes one.
    pub(super) id: String,
    /// When it was admitted.
    pub(super) started: Unix,
    /// The model it was started with; `None` for the client's own choice.
    #[serde(default)]
    pub(super) model: Option<String>,
    /// Whether it counts against the allowance of the expensive models.
    #[serde(default)]
    pub(super) expensive: bool,
    /// What it was expected to use.
    pub(super) estimate: f64,
    /// What it was allowed to use.
    pub(super) cap: f64,
    /// When it ended; `None` while it is under way.
    #[serde(default)]
    pub(super) ended: Option<Unix>,
    /// What it used, by the client's own count.
    #[serde(default)]
    pub(super) used: Option<f64>,
    /// The client's session it was matched with.
    #[serde(default)]
    pub(super) session: Option<String>,
}

impl Run {
    /// The amount the run stands for: what it used, or what it was expected
    /// to use while nothing better is known. A run nobody could measure is
    /// never free.
    pub(super) fn counts(&self) -> f64 {
        self.used.unwrap_or(self.estimate)
    }

    /// Whether the run ended at `since` or later and says what a run on
    /// `model` costs. One that used nothing does not: it failed before its
    /// first call.
    pub(super) fn measures(&self, model: Option<&str>, since: Unix) -> bool {
        self.model.as_deref() == model
            && self.used.is_some_and(|used| used > 0.0)
            && self.ended.is_some_and(|ended| ended >= since)
    }

    /// Whether the run is under way.
    pub(super) fn is_active(&self) -> bool {
        self.ended.is_none()
    }
}

/// The store key of a pot's ledger.
pub(super) fn ledger_key(pot_id: &str) -> String {
    format!("spend/{}.json", safe_name(pot_id))
}

impl Ledger {
    /// The ledger of a pot as it is stored. One that is there and cannot be
    /// read is an error: limits counted from nothing would hold nobody.
    pub(super) fn load(world: &World, pot_id: &str) -> Result<Self> {
        let stored = world.store.read_strict(&ledger_key(pot_id))?;
        Ok(stored.unwrap_or_default())
    }

    /// The runs that are under way.
    pub(super) fn active(&self) -> impl Iterator<Item = &Run> {
        self.runs.iter().filter(|run| run.is_active())
    }

    /// What the runs that ended at `since` or later used together.
    pub(super) fn ended_since(&self, since: Unix) -> f64 {
        self.sum(|run| run.ended.is_some_and(|ended| ended >= since))
    }

    /// What the runs under way are expected to use together.
    pub(super) fn reserved(&self) -> f64 {
        self.sum(Run::is_active)
    }

    /// What the runs under way are allowed to use together; of the expensive
    /// ones alone when `expensive` says so.
    pub(super) fn granted(&self, expensive: bool) -> f64 {
        let counted = self.active().filter(|run| run.expensive || !expensive);
        counted.map(|run| run.cap.max(run.estimate)).sum()
    }

    /// What the expensive runs that ended since midnight UTC used.
    pub(super) fn expensive_today(&self, now: Unix) -> f64 {
        let today = time::day_start(now);
        self.sum(|run| run.expensive && run.ended.is_some_and(|ended| ended >= today))
    }

    /// What the expensive runs under way are expected to use.
    pub(super) fn expensive_reserved(&self) -> f64 {
        self.sum(|run| run.expensive && run.is_active())
    }

    /// The amounts of the runs that `counted` picks, added up.
    fn sum(&self, counted: impl Fn(&Run) -> bool) -> f64 {
        let picked = self.runs.iter().filter(|run| counted(run));
        picked.map(Run::counts).sum()
    }

    /// The client sessions that runs other than `id` have been matched with.
    pub(super) fn claimed_beside(&self, id: &str) -> Vec<String> {
        let others = self.runs.iter().filter(|run| run.id != id);
        others.filter_map(|run| run.session.clone()).collect()
    }

    /// Match the run `id` with a client session. `false` when another run
    /// has it already: a session is counted once.
    pub(super) fn claim(&mut self, id: &str, session: &str) -> bool {
        let taken = |run: &Run| run.id != id && run.session.as_deref() == Some(session);
        if self.runs.iter().any(taken) {
            return false;
        }
        if let Some(run) = self.runs.iter_mut().find(|run| run.id == id) {
            run.session = Some(session.to_string());
        }
        true
    }

    /// Note how the run `id` ended. A run whose end is noted already keeps
    /// what was noted: whoever finds a process gone may be a moment late, and
    /// must not write an estimate over a measured amount.
    pub(super) fn settle(&mut self, id: &str, now: Unix, used: Option<f64>) {
        let mut active = self.runs.iter_mut().filter(|run| run.is_active());
        if let Some(run) = active.find(|run| run.id == id) {
            run.ended = Some(now);
            run.used = used;
        }
    }

    /// Drop the runs that ended too long ago to matter, and the oldest ones
    /// when there are too many. A run of today always stays: the allowance of
    /// the expensive models is counted from here alone.
    pub(super) fn forget(&mut self, now: Unix) {
        self.runs
            .retain(|run| run.ended.is_none_or(|ended| ended >= now - KEPT_SECS));
        let surplus = self.runs.len().saturating_sub(KEPT_RUNS);
        let mut dropped = 0;
        // The last hour reaches into yesterday just after midnight.
        let keep_from = time::day_start(now).min(now - HOUR);
        self.runs.retain(|run| {
            let drop = dropped < surplus && run.ended.is_some_and(|ended| ended < keep_from);
            dropped += usize::from(drop);
            !drop
        });
    }
}
