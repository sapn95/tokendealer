//! Holding the runs of a pot to its budget: the checks before a run, and the
//! place it takes in the ledger.

use std::cell::OnceCell;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::clients::{Client, Model, RunKey, Tally};
use crate::config::{Budget, Pot};
use crate::dealer::{self, World};
use crate::error::{Error, Result};
use crate::time::Unix;

use super::alive::{Alive, is_gone};
use super::amount;
use super::estimate::{Estimate, Scale, estimate};
use super::ledger::{Ledger, Run, ledger_key};
use super::limits::{Asked, Limits, Settled, Verdict, decide, limits, settled, slots};
use super::spend::unit_name;
use super::ticket::Ticket;

/// How long a run that waits sleeps between two looks at the ledger.
const WAIT_POLL: Duration = Duration::from_millis(500);

/// Where the lines go that a run says about its budget.
pub(crate) type Say<'a> = &'a mut dyn FnMut(&str);

/// The budget of one pot, for one run.
pub(crate) struct Guard<'a> {
    /// The world the run is made in.
    pub(super) world: &'a World<'a>,
    /// The pot.
    pub(super) pot: &'a Pot,
    /// The profile the run is made for.
    profile: &'a str,
    /// The pot's budget.
    budget: Budget,
    /// The models the client is known to offer.
    models: Vec<Model>,
    /// When the guard was made: the clock of the world stands still, and a
    /// run may wait.
    made: Instant,
}

/// The counts a decision about a run rests on.
struct Facts {
    /// What has been used.
    settled: Settled,
    /// What may be used.
    limits: Limits,
    /// What the run is likely to use.
    estimate: Estimate,
    /// What is to become of the run.
    verdict: Verdict,
}

impl<'a> Guard<'a> {
    /// The guard of `pot` for a run of `profile`, or `None` for a pot
    /// without a budget. `models` are those its client is known to offer.
    pub(crate) fn new(
        world: &'a World<'a>,
        pot: &'a Pot,
        profile: &'a str,
        models: Vec<Model>,
    ) -> Option<Self> {
        Some(Self {
            world,
            pot,
            profile,
            budget: pot.guarded_by()?,
            models,
            made: Instant::now(),
        })
    }

    /// The model of a run that names none and whose pot's `args` pick none.
    pub(crate) fn default_model(&self) -> Option<&str> {
        self.budget.default_model.as_deref()
    }

    /// Refuse a model the pot does not allow, and an expensive one that was
    /// not asked for with `--allow-expensive`. The client's own choice, no
    /// model at all, cannot be judged and passes.
    pub(crate) fn check_model(&self, model: Option<&str>, allow_expensive: bool) -> Result<()> {
        let Some(model) = model else {
            return Ok(());
        };
        if !self.budget.allows(model) {
            return Err(self.refused(&format!(
                "the pot does not allow the model {model}; budget.models has {}",
                self.budget.models.join(", ")
            )));
        }
        if self.budget.is_expensive(model) && !allow_expensive {
            let cheaper = self.cheaper(Some(model), self.made_at())?;
            return Err(self.refused(&format!(
                "{model} counts as an expensive model. {cheaper} If it has to be this model, \
                 add --allow-expensive"
            )));
        }
        Ok(())
    }

    /// What a dry run says: the line a run starts with, or the refusal it
    /// would meet. Nothing is written, and a run that would have to wait is
    /// described like one that starts at once.
    pub(crate) fn preview(&self, model: Option<&str>) -> Result<String> {
        let now = self.made_at();
        let ledger = Ledger::load(self.world, &self.pot.id)?;
        let facts = self.facts(&ledger, self.tally(now)?.as_ref(), model, now);
        match &facts.verdict {
            Verdict::Refuse(why) => Err(self.too_dear(why, model, now)?),
            Verdict::Admit(cap) => Ok(self.opening(&facts, model, *cap)),
            Verdict::Wait(_) => Ok(self.opening(&facts, model, facts.limits.per_run)),
        }
    }

    /// Take a place for a run on `model` in `cwd`, waiting up to `patience`
    /// seconds for one. What the run may use and what the pot has left goes
    /// to `say` first, and so does the reason for a wait, once.
    ///
    /// The decision and the entry in the ledger are one step under the lock
    /// of the store, so two runs that start in the same moment cannot both
    /// take the last place.
    pub(crate) fn admit(
        self,
        model: Option<&str>,
        cwd: &Path,
        patience: u64,
        say: Say,
    ) -> Result<Ticket<'a>> {
        // The first update makes the state directory, readable by its owner
        // only, before the mark of the run goes into it.
        self.bury(self.now())?;
        let id = new_id();
        let alive = Alive::mark(self.world.store.root(), &id)?;
        let mut told = None;
        loop {
            let now = self.now();
            self.bury(now)?;
            let before = Ledger::load(self.world, &self.pot.id)?;
            let tally = self.tally(now)?;
            let key = ledger_key(&self.pot.id);
            let facts = self
                .world
                .store
                .update_strict(&key, |ledger: &mut Ledger| {
                    // A run that ended after the client's count was read is in
                    // neither: its cost is not in the count, and its place in
                    // the ledger is free. Count again.
                    if *ledger != before {
                        return None;
                    }
                    ledger.forget(now);
                    let facts = self.facts(ledger, tally.as_ref(), model, now);
                    if let Verdict::Admit(cap) = facts.verdict {
                        ledger.runs.push(Run {
                            id: id.clone(),
                            started: now,
                            model: model.map(str::to_string),
                            expensive: self.is_expensive(model),
                            estimate: facts.estimate.amount,
                            cap,
                            ended: None,
                            used: None,
                            session: None,
                        });
                    }
                    Some(facts)
                })?;
            let Some(facts) = facts else {
                continue;
            };
            match &facts.verdict {
                Verdict::Refuse(why) => return Err(self.too_dear(why, model, now)?),
                Verdict::Admit(cap) => {
                    say(&self.opening(&facts, model, *cap));
                    return Ok(Ticket {
                        id,
                        model: model.map(str::to_string),
                        cap: *cap,
                        started: now,
                        cwd: cwd.to_path_buf(),
                        session: OnceCell::new(),
                        _alive: alive,
                        guard: self,
                    });
                }
                Verdict::Wait(why) => {
                    if self.made.elapsed() >= Duration::from_secs(patience) {
                        return Err(self.refused(&format!(
                            "no place became free within {patience} seconds: {why}"
                        )));
                    }
                    if told.as_ref() != Some(why) {
                        say(&format!("budget: waiting on {}: {why}", self.pot.id));
                        told = Some(why.clone());
                    }
                }
            }
            std::thread::sleep(WAIT_POLL);
        }
    }

    /// The time the guard was made, by the clock of the world.
    fn made_at(&self) -> Unix {
        self.world.now
    }

    /// The time now, by the clock of the world.
    pub(super) fn now(&self) -> Unix {
        let passed = i64::try_from(self.made.elapsed().as_secs()).unwrap_or(i64::MAX);
        self.world.now.saturating_add(passed)
    }

    /// The adapter of the pot's client.
    pub(super) fn adapter(&self) -> &'static dyn Client {
        (self.world.clients)(self.pot.client)
    }

    /// The client's own counts at `now`.
    fn tally(&self, now: Unix) -> Result<Option<Tally>> {
        let world = World { now, ..*self.world };
        self.adapter().tally(self.pot, &dealer::source_ctx(&world))
    }

    /// Whether a run on `model` counts against the expensive allowance.
    fn is_expensive(&self, model: Option<&str>) -> bool {
        model.is_some_and(|model| self.budget.is_expensive(model))
    }

    /// How models are weighed on this pot.
    pub(super) fn scale(&self) -> Scale<'_> {
        Scale {
            budget: &self.budget,
            unit: self.pot.unit(),
            per_call: self.adapter().credits_per_call(),
            models: &self.models,
        }
    }

    /// Everything the decision about a run on `model` rests on, and the
    /// decision.
    fn facts(
        &self,
        ledger: &Ledger,
        tally: Option<&Tally>,
        model: Option<&str>,
        now: Unix,
    ) -> Facts {
        let settled = settled(tally, ledger, now);
        let limits = limits(self.pot, &self.budget, tally, settled, now);
        let estimate = estimate(ledger, &self.scale(), model, now);
        let asked = Asked {
            model,
            expensive: self.is_expensive(model),
            estimate: estimate.amount,
            slots: slots(self.pot, &self.budget),
        };
        Facts {
            verdict: decide(&asked, &limits, settled, ledger, now),
            settled,
            limits,
            estimate,
        }
    }

    /// Note the end of every run whose process is gone without having done
    /// so: ended from outside, or with the machine. It counts with what the
    /// client logged for it, and with no less than was expected, because its
    /// client may still be at work.
    fn bury(&self, now: Unix) -> Result<()> {
        let root = self.world.store.root();
        let ledger = Ledger::load(self.world, &self.pot.id)?;
        let gone: Vec<(String, Option<f64>)> = ledger
            .active()
            .filter(|run| is_gone(root, &run.id))
            .map(|run| {
                let key = RunKey {
                    session: &run.id,
                    started: run.started,
                    cwd: Path::new(""),
                    own: run.session.as_deref(),
                    claimed: &[],
                };
                let usage = self
                    .adapter()
                    .run_usage(self.pot, &self.world.dirs.home, &key);
                let used = usage.and_then(|usage| {
                    let calls = f64::from(usage.calls);
                    let by_calls = || self.scale().cost_of(run.model.as_deref(), calls);
                    usage.amount.or_else(|| (calls > 0.0).then(by_calls))
                });
                (run.id.clone(), used.map(|used| used.max(run.estimate)))
            })
            .collect();
        self.world
            .store
            .update_strict(&ledger_key(&self.pot.id), |ledger: &mut Ledger| {
                for (id, used) in gone {
                    ledger.settle(&id, now, used);
                }
            })
    }

    /// The line a run starts with: what the pot has left, what the run is
    /// expected to use and what it may.
    fn opening(&self, facts: &Facts, model: Option<&str>, cap: f64) -> String {
        let unit = unit_name(self.pot.unit());
        let left = |limit: f64, used: f64| amount((limit - used).max(0.0));
        let period = facts.limits.period.map(|limit| {
            let left = left(limit, facts.settled.period);
            format!("{left} of {} {unit} left", amount(limit))
        });
        let today = facts.limits.per_day.map(|limit| {
            let left = left(limit, facts.settled.today);
            format!("{left} of {} for today", amount(limit))
        });
        let has: Vec<String> = period.into_iter().chain(today).collect();
        let has = if has.is_empty() {
            "a quota nobody has stated".to_string()
        } else {
            has.join(", ")
        };
        let rests_on = match facts.estimate.runs {
            0 => "by the size of the model".to_string(),
            1 => "by the last run on it".to_string(),
            runs => format!("by the last {runs} runs on it"),
        };
        format!(
            "budget: {} has {has}; a run on {} uses about {} {unit} {rests_on}, and this one is \
             ended at {}",
            self.pot.id,
            model.unwrap_or("the client's own choice of model"),
            amount(facts.estimate.amount),
            amount(cap)
        )
    }

    /// The refusal of a run that does not fit, with the cheaper way.
    fn too_dear(&self, why: &str, model: Option<&str>, now: Unix) -> Result<Error> {
        let unit = unit_name(self.pot.unit());
        let on = model.map_or_else(String::new, |model| format!(" on {model}"));
        let cheaper = self.cheaper(model, now)?;
        Ok(self.refused(&format!(
            "a run{on} does not fit the budget, counted in {unit}: {why}. {cheaper}"
        )))
    }

    /// A refusal that names the pot.
    pub(super) fn refused(&self, why: &str) -> Error {
        Error::Policy(format!("pot {}: {why}", self.pot.id))
    }

    /// The cheaper way to have the task done, as a sentence: the pot's
    /// default model, else its cheapest one, if a run on that would be
    /// admitted; else another pot of the profile; else what is left to do.
    fn cheaper(&self, model: Option<&str>, now: Unix) -> Result<String> {
        let ledger = Ledger::load(self.world, &self.pot.id)?;
        let tally = self.tally(now)?;
        let judge = |model: Option<&str>| self.facts(&ledger, tally.as_ref(), model, now);
        let dear = judge(model).estimate.amount;
        let fits = |id: &str| {
            let facts = judge(Some(id));
            let refused = matches!(facts.verdict, Verdict::Refuse(_));
            let cheap = facts.estimate.amount < dear && !refused;
            (cheap && self.budget.allows(id) && !self.budget.is_expensive(id))
                .then(|| (id.to_string(), facts.estimate.amount))
        };
        let listed = self.models.iter().filter_map(|known| fits(&known.id));
        let cheapest = listed.min_by(|(_, one), (_, other)| one.total_cmp(other));
        // A pot whose args pick the model takes no --model.
        let named = match self.pot.model_in_args() {
            Some(_) => None,
            None => self.default_model().and_then(fits).or(cheapest),
        };
        if let Some((id, estimate)) = named {
            let unit = unit_name(self.pot.unit());
            return Ok(format!(
                "Cheaper: --pot {} --model {id}, about {} {unit}.",
                self.pot.id,
                amount(estimate)
            ));
        }
        let others = self.world.config.pots_for(self.profile);
        let other = others
            .into_iter()
            .find(|pot| pot.executor && pot.id != self.pot.id);
        Ok(match other {
            Some(pot) => format!("Another pot of the profile is {}: --pot {0}.", pot.id),
            None => "Give the task a smaller model with --model, wait until there is room, or \
                     raise the limit in the pot's budget."
                .to_string(),
        })
    }
}

/// A new id for a run, in the form of a random (version 4) UUID, which is
/// what a client takes for a session. The bits come from the seeds the
/// standard library draws for its hash maps. An id has to be new, not hard to
/// guess.
fn new_id() -> String {
    let random = || RandomState::new().build_hasher().finish();
    let high = (random() & 0xffff_ffff_ffff_0fff) | 0x4000;
    let low = (random() & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    let hex = format!("{high:016x}{low:016x}");
    let part = |from: usize, to: usize| hex.get(from..to).unwrap_or_default();
    [
        part(0, 8),
        part(8, 12),
        part(12, 16),
        part(16, 20),
        part(20, 32),
    ]
    .join("-")
}
