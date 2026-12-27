//! `tokendealer doctor`: what works on this machine and what does not.

use std::path::Path;

use crate::cli;
use crate::clients::ClientKind;
use crate::dealer::{self, World};
use crate::error::Error;
use crate::git;
use crate::paths::Env;
use crate::process;
use crate::profile::PathRule;
use crate::project::Found;
use crate::render;

mod accounts;
mod hooks;
mod pots;

use accounts::account_checks;
use hooks::{hook_checks, program_check};
use pots::{reading_check, require_check};

/// The key of the file that is written and removed again to see whether the
/// state directory takes a write.
const PROBE_KEY: &str = "doctor-probe.json";

/// How a check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Everything is in order.
    Passed,
    /// Something is worth saying and nothing is broken: a state that passes
    /// by itself, such as a pot nobody has used yet.
    Note,
    /// Something has to be repaired.
    Failed,
}

impl Verdict {
    /// The two characters a line of the report starts with.
    fn mark(self) -> &'static str {
        match self {
            Self::Passed => "ok",
            Self::Note => "--",
            Self::Failed => "!!",
        }
    }
}

/// One thing that was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// How it came out.
    pub verdict: Verdict,
    /// What was checked and what was found, in one line.
    pub text: String,
}

impl Check {
    /// A check that found everything in order.
    pub(super) fn passed(text: String) -> Self {
        let verdict = Verdict::Passed;
        Self { verdict, text }
    }

    /// A finding that is said and is no fault: `doctor` right after a
    /// correct install must not read as a broken installation.
    pub(super) fn note(text: String) -> Self {
        let verdict = Verdict::Note;
        Self { verdict, text }
    }

    /// A check that found something to repair.
    pub(super) fn failed(text: String) -> Self {
        let verdict = Verdict::Failed;
        Self { verdict, text }
    }
}

/// Check the installation and return one line per finding.
///
/// Checked, in this order:
/// - the state directory can be written;
/// - the directory pins can be read: `status` and `run` refuse on a pins
///   file that cannot, so a report that passed over it would call a machine
///   healthy on which neither works;
/// - for every `paths` rule whose literal part is spelled otherwise on disk
///   than in the configuration, because it leads through a link or is
///   written in another letter case: what the rule is matched as. This is
///   said and is no fault, the rule works;
/// - for every client that has a pot: its program is on `PATH`
///   ([`crate::process::find_program`]), and the hook files `install` would write
///   are in place (a file that `install` would change counts as not in place);
/// - for every pot: its `require` files hold, a reading exists and how old it
///   is, and whether its limit is known. A flat pot without a reading is a
///   note and no failure: that is every pot right after an install. A flat
///   pot whose reading knows no limit is a note as well, with what makes the
///   limit known for that client: a limit nobody has stated yet is no fault
///   of the installation;
/// - for every client that has a pot: none of its account variables is set in
///   this environment without a pot that expects it through `when_env` or
///   `env_pass`. The variable that names the client's own directory has a
///   rule of its own: it is expected where it names the directory of one of
///   the client's pots, and fails where it names another one. Only the names
///   of variables and the directories of the configuration are ever
///   reported, never the value of a variable;
/// - for the directory `cwd`: whether a repository around it has an
///   `[include]` or `[includeIf]` section. A `remotes` rule reads only the
///   `url` keys of `.git/config` itself, so that is a note;
/// - for the directory `cwd`: the project file that applies there and what it
///   sets, one that is passed over for its owner or its mode, or one that is
///   not valid, which fails ([`crate::project`]);
/// - for the directory `cwd`, on Unix: whether a repository around it is
///   passed over because its files belong to another user than the home
///   directory, or because the owner of the home directory cannot be read.
///   A `remotes` rule cannot match there, so that is a note as well;
/// - with `[offload]` on: whether this system can offload, the root of the
///   runs' directories, the client and its flags, and whether the scan has
///   words to look for.
pub fn report(world: &World, cwd: &Path) -> Vec<Check> {
    let has_pot = |kind: &ClientKind| world.config.pots.iter().any(|pot| pot.client == *kind);
    let clients: Vec<ClientKind> = ClientKind::ALL.into_iter().filter(has_pot).collect();
    let exe = cli::this_program(world.env).path;
    let mut checks = vec![state_check(world), pins_check(world)];
    checks.extend(rule_checks(world));
    for kind in &clients {
        checks.push(program_check(world, *kind));
        checks.extend(hook_checks(world, *kind, &exe));
    }
    for pot in &world.config.pots {
        checks.extend(require_check(world, pot));
        checks.push(reading_check(world, pot));
    }
    for kind in &clients {
        checks.extend(account_checks(world, *kind));
    }
    checks.extend(include_check(world, cwd));
    checks.extend(owner_check(world, cwd));
    checks.extend(project_check(world, cwd));
    checks.extend(offload_checks(world));
    checks
}

/// The offload's checks, when its table is there and on; see
/// [`crate::offload`].
fn offload_checks(world: &World) -> Vec<Check> {
    use crate::offload::Health;
    crate::offload::health(world)
        .into_iter()
        .map(|health| match health {
            Health::Good(text) => Check::passed(text),
            Health::Note(text) => Check::note(text),
            Health::Bad(text) => Check::failed(text),
        })
        .collect()
}

/// What is found of a project file for the directory `cwd`: nothing to say
/// without one. One that applies is said with the keys it sets, one that is
/// not read is a note with the reason, and one that may be read and is not
/// valid is a failure with the line, because its settings do not hold and
/// `run` refuses. So does one of the user's own that cannot be opened. A file
/// of another user is only a note: it is not the user's, and nothing reads it.
fn project_check(world: &World, cwd: &Path) -> Option<Check> {
    let dir = dealer::resolved_dir(cwd);
    let effective = dealer::effective_in(world, &dir);
    Some(match effective.found {
        Found::Nothing => return None,
        Found::Applied { file, changes } => {
            let sets = if changes.is_empty() {
                "sets nothing".to_string()
            } else {
                changes.join(", ")
            };
            Check::passed(format!(
                "the project file {} applies: {sets}",
                file.display()
            ))
        }
        Found::Ignored { file, why } if why.stops_run() => Check::failed(format!(
            "the project file {} is not read: {why}; run refuses until it can be",
            file.display()
        )),
        Found::Ignored { file, why } => Check::note(format!(
            "the project file {} is not read: {why}",
            file.display()
        )),
        Found::Broken { file, message } => Check::failed(format!(
            "the project file {} is not valid, so none of it applies and run refuses: {message}",
            file.display()
        )),
    })
}

/// A note when a repository around `cwd` includes other config files. A
/// remote that only stands in such a file, or that `insteadOf` rewrites, is
/// not what a `remotes` rule sees.
fn include_check(world: &World, cwd: &Path) -> Option<Check> {
    let dir = dealer::resolved_dir(cwd);
    dealer::has_include(world, &dir).then(|| {
        Check::note(format!(
            "the repository of {} includes other config files; a remotes rule reads only the \
             url keys of .git/config itself",
            dir.display()
        ))
    })
}

/// A note when a repository around `cwd` is not asked for its remotes
/// because of who owns it. It names the reason and never a user id.
fn owner_check(world: &World, cwd: &Path) -> Option<Check> {
    let dir = dealer::resolved_dir(cwd);
    let reason = match dealer::skipped_for_owner(world, &dir)? {
        git::OwnerSkip::OtherUser => "its files belong to another user than the home directory",
        git::OwnerSkip::HomeOwnerUnknown => "the owner of the home directory cannot be read",
    };
    Some(Check::note(format!(
        "the repository of {} is not asked for its remotes, because {reason}; no remotes rule \
         matches there",
        dir.display()
    )))
}

/// The report `doctor` gives when the configuration cannot be loaded: that
/// failure first, with what to run, then whether each client's program is on
/// `PATH`, which needs no configuration. Everything else needs it and is left
/// out until it is there.
pub fn without_config(error: &Error, env: Env, clients: dealer::ClientLookup) -> Vec<Check> {
    // The error says what to run: `config init` for a missing file, the
    // place and the problem for a file that does not parse.
    let first = Check::failed(error.to_string());
    let programs = ClientKind::ALL.into_iter().map(|kind| {
        let name = clients(kind).program();
        match process::find_program(name, env) {
            Some(path) => Check::passed(format!("{kind}: {name} is at {}", path.display())),
            None => Check::failed(format!("{kind}: {name} is not on PATH")),
        }
    });
    std::iter::once(first).chain(programs).collect()
}

/// The report as text, one line per check, each starting with `ok`, with
/// `--` for a note or with `!!` for a failure.
pub fn render(checks: &[Check]) -> String {
    let line = |check: &Check| {
        let mark = check.verdict.mark();
        format!("{mark} {}\n", render::printable(&check.text))
    };
    checks.iter().map(line).collect()
}

/// Whether no check failed. A note is no failure.
pub fn healthy(checks: &[Check]) -> bool {
    checks.iter().all(|check| check.verdict != Verdict::Failed)
}

/// Whether the state directory takes a write: a small file is written the
/// way every state file is, and removed again.
fn state_check(world: &World) -> Check {
    let root = world.store.root().display();
    match world.store.write(PROBE_KEY, &world.now) {
        Ok(()) => {
            // The probe is no state; one that stays behind is overwritten by
            // the next look.
            let _ = std::fs::remove_file(world.store.root().join(PROBE_KEY));
            Check::passed(format!("state directory {root} can be written"))
        }
        Err(error) => Check::failed(format!("state directory cannot be written: {error}")),
    }
}

/// Whether the directory pins can be read. A machine without a pins file
/// passes: nothing is pinned there. A file that is there and cannot be read
/// fails, with the error `status` and `run` end on; it names the file and
/// where it stops being readable, and never what stands in it.
fn pins_check(world: &World) -> Check {
    match world.store.pins() {
        Ok(_) => Check::passed("directory pins can be read".to_string()),
        Err(error) => Check::failed(format!(
            "directory pins cannot be read, so status and run refuse: {error}"
        )),
    }
}

/// One line for each `paths` rule that is matched as another path than the
/// configuration writes; see [`rule_check`]. None where every rule is
/// spelled on disk as it is written.
fn rule_checks(world: &World) -> Vec<Check> {
    let rules = dealer::path_rules(world.config, &world.dirs.home);
    let rerouted = rules.rerouted(world.config, cfg!(windows));
    rerouted
        .into_iter()
        .map(|(profile, rule)| rule_check(profile, rule))
        .collect()
}

/// What is said about a rule of `profile` whose literal part resolves to
/// another path than written: a directory arrives in the spelling of the
/// disk, so that is what the rule is matched as. Somebody who wonders why a
/// rule names one path and a pin or a refusal another finds the answer here.
fn rule_check(profile: &str, rule: &PathRule) -> Check {
    Check::passed(format!(
        "profile {profile}: the paths rule {} is matched as {}, which is where its literal \
         part leads",
        rule.pattern, rule.matched
    ))
}

#[cfg(test)]
mod tests;
