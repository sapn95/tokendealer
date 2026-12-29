//! A run that was admitted: the watch while it is under way, and the count at
//! its end.

use std::cell::OnceCell;
use std::path::PathBuf;

use crate::clients::{RunKey, RunUsage};
use crate::config::Unit;
use crate::error::Error;
use crate::process::TIMEOUT_EXIT;
use crate::time::Unix;

use super::alive::Alive;
use super::amount;
use super::guard::Guard;
use super::ledger::{Ledger, ledger_key};
use super::spend::unit_name;

/// What a run has used.
struct Used {
    /// The amount.
    amount: f64,
    /// Whether the client stated it; else it follows from its answers.
    stated: bool,
}

/// The place a run has taken in the ledger of its pot.
pub(crate) struct Ticket<'a> {
    /// The budget it was admitted by.
    pub(super) guard: Guard<'a>,
    /// The id of the run, and of the client's session where it takes one.
    pub(super) id: String,
    /// The model it runs on.
    pub(super) model: Option<String>,
    /// What it may use.
    pub(super) cap: f64,
    /// When it was admitted.
    pub(super) started: Unix,
    /// The directory it runs in.
    pub(super) cwd: PathBuf,
    /// The client's session, once it is found and noted in the ledger.
    pub(super) session: OnceCell<String>,
    /// The mark that the run is under way, for as long as the ticket lives.
    pub(super) _alive: Alive,
}

impl Ticket<'_> {
    /// The arguments that hold the client itself to the limit.
    pub(crate) fn args(&self) -> Vec<String> {
        let guard = &self.guard;
        guard.adapter().run_args(guard.pot, &self.id, self.cap)
    }

    /// Whether the run has used more than it may. Asked while it runs.
    pub(crate) fn is_over(&self) -> bool {
        self.used().is_some_and(|used| used.amount > self.cap)
    }

    /// What the run has used so far. The amount is the client's own, or
    /// follows from the number of answers while there is none.
    fn used(&self) -> Option<Used> {
        let usage = self.usage()?;
        let guard = &self.guard;
        let by_calls = || {
            let calls = f64::from(usage.calls);
            (usage.calls > 0).then(|| guard.scale().cost_of(self.model.as_deref(), calls))
        };
        Some(Used {
            stated: usage.amount.is_some(),
            amount: usage.amount.or_else(by_calls)?,
        })
    }

    /// What the client says about the run's session. The session is looked
    /// for among those no other run has, and noted in the ledger at once, so
    /// that runs that are under way together never count the same one. A
    /// session another run took in the same moment is left to it, and the
    /// next look finds the next one.
    fn usage(&self) -> Option<RunUsage> {
        let guard = &self.guard;
        let claimed = match self.session.get() {
            Some(_) => Vec::new(),
            None => Ledger::load(guard.world, &guard.pot.id)
                .ok()?
                .claimed_beside(&self.id),
        };
        let key = RunKey {
            session: &self.id,
            started: self.started,
            cwd: &self.cwd,
            own: self.session.get().map(String::as_str),
            claimed: &claimed,
        };
        let usage = guard
            .adapter()
            .run_usage(guard.pot, &guard.world.dirs.home, &key)?;
        if self.session.get().is_none() {
            let ledger = ledger_key(&guard.pot.id);
            let store = guard.world.store;
            let is_ours = store
                .update_strict(&ledger, |ledger: &mut Ledger| {
                    ledger.claim(&self.id, &usage.session)
                })
                .ok()?;
            if !is_ours {
                return None;
            }
            let _ = self.session.set(usage.session.clone());
        }
        Some(usage)
    }

    /// Note what the run used now that it has ended with the exit code
    /// `code`, or was ended (`None`), and say it in a line. A ledger that
    /// cannot be written keeps the run as one under way, and the next run
    /// finds it gone.
    ///
    /// A client that failed without leaving a session, for want of a sign-in
    /// for example, cost nothing and is not counted. One whose session is there
    /// and cannot be read counts with the estimate, and so does one that
    /// succeeded and states no credits.
    pub(crate) fn settle(self, code: Option<i32>) -> String {
        let pot = self.guard.pot;
        let unit = unit_name(pot.unit());
        let failed = code.is_some_and(|code| code != 0 && code != TIMEOUT_EXIT);
        let used = self.used();
        if used.is_none() && failed && self.usage().is_none() {
            let id = pot.id.clone();
            self.give_back();
            return format!("budget: the run on {id} failed before it used anything");
        }
        let believed = |used: &Used| used.amount > 0.0 || failed || pot.unit() != Unit::Credits;
        let used = used.filter(believed);
        let said = match &used {
            Some(used) => format!(
                "budget: the run on {} used {}{} {unit}",
                pot.id,
                if used.stated { "" } else { "about " },
                amount(used.amount)
            ),
            None => format!(
                "budget: what the run on {} used could not be read; it counts as the estimate",
                pot.id
            ),
        };
        let amount_used = used.map(|used| used.amount);
        let now = self.guard.now();
        let noted =
            self.guard
                .world
                .store
                .update_strict(&ledger_key(&pot.id), |ledger: &mut Ledger| {
                    ledger.settle(&self.id, now, amount_used);
                });
        match noted {
            Ok(()) => said,
            Err(error) => format!("{said}; it could not be noted: {error}"),
        }
    }

    /// Give the place back: the client never began.
    fn give_back(self) {
        let key = ledger_key(&self.guard.pot.id);
        // A place that cannot be given back is buried by the next run.
        let _ = self
            .guard
            .world
            .store
            .update_strict(&key, |ledger: &mut Ledger| {
                ledger.runs.retain(|run| run.id != self.id);
            });
    }

    /// The error for a run that was ended because it went over its limit.
    pub(crate) fn overrun(&self) -> Error {
        let guard = &self.guard;
        guard.refused(&format!(
            "the run was ended because it used more than the {} {} it may; what it printed so \
             far is not a finished answer. Give it a smaller task or a cheaper model",
            amount(self.cap),
            unit_name(guard.pot.unit())
        ))
    }
}
