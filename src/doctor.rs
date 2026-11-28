//! `tokendealer doctor`: what works on this machine and what does not.

use std::path::Path;

use crate::cli;
use crate::clients::{ClientKind, FilePlan};
use crate::config::{Cost, Pot};
use crate::dealer::{self, World};
use crate::error::Result;
use crate::exec;
use crate::git;
use crate::install;
use crate::process;
use crate::profile::PathRule;
use crate::render;
use crate::time;

/// The key of the file that is written and removed again to see whether the
/// state directory takes a write.
const PROBE_KEY: &str = "doctor-probe.json";

/// What a pot without a `home` is listed as where the directories of pots are
/// shown: where a client keeps its files by default only its adapter knows.
const DEFAULT_DIR: &str = "the client's default directory";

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
    fn passed(text: String) -> Self {
        let verdict = Verdict::Passed;
        Self { verdict, text }
    }

    /// A finding that is said and is no fault: `doctor` right after a
    /// correct install must not read as a broken installation.
    fn note(text: String) -> Self {
        let verdict = Verdict::Note;
        Self { verdict, text }
    }

    /// A check that found something to repair.
    fn failed(text: String) -> Self {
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
///   are in place (a file that `install` would change counts as not in place,
///   which also catches a tool hook that is missing since the configuration
///   was changed to `block`);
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
/// - for the directory `cwd`, on Unix: whether a repository around it is
///   passed over because its files belong to another user than the home
///   directory, or because the owner of the home directory cannot be read.
///   A `remotes` rule cannot match there, so that is a note as well.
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
    checks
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
pub fn without_config(
    error: &crate::Error,
    env: crate::paths::Env,
    clients: dealer::ClientLookup,
) -> Vec<Check> {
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

/// Whether the program of a client is on `PATH`. It is only looked for,
/// never started.
fn program_check(world: &World, kind: ClientKind) -> Check {
    let program = (world.clients)(kind).program();
    match process::find_program(program, world.env) {
        Some(path) => Check::passed(format!("{kind}: {program} is at {}", path.display())),
        None => Check::failed(format!("{kind}: {program} is not on PATH")),
    }
}

/// Whether each hook file of a client is what `install` would write for
/// `exe` today. The plan is the judge: it is made from the file as it is, so
/// a plan that would change nothing means the file is in place.
fn hook_checks(world: &World, kind: ClientKind, exe: &Path) -> Vec<Check> {
    let foreign = install::foreign_commands(world, kind).unwrap_or_default();
    let notes = foreign.iter().map(|path| {
        Check::note(format!(
            "{kind}: {} is a /{} command of another author, so tokendealer's is not there",
            path.display(),
            install::COMMAND_NAME
        ))
    });
    match install::plans(world, kind, exe, false) {
        Ok(plans) => plans
            .iter()
            .map(|plan| hook_check(world, kind, plan))
            .chain(notes)
            .collect(),
        Err(error) => vec![Check::failed(format!(
            "{kind}: its hook files cannot be looked at: {error}"
        ))],
    }
}

/// Whether one planned hook file already holds what the plan would write.
fn hook_check(world: &World, kind: ClientKind, plan: &FilePlan) -> Check {
    let path = plan.path.display();
    if plan.before.as_deref() == Some(plan.content.as_str()) {
        if plan.what == install::COMMAND_PURPOSE {
            let name = install::COMMAND_NAME;
            return Check::passed(format!("{kind}: the /{name} command is in place in {path}"));
        }
        return Check::passed(format!("{kind}: hooks are in place in {path}"));
    }
    let state = match plan.before {
        Some(_) => "is not what install would write",
        None => "is missing",
    };
    Check::failed(format!(
        "{kind}: {path} {state}; run: {} install {kind} --apply",
        world.program
    ))
}

/// Whether the `require` files of a pot hold; no check for a pot that
/// requires nothing. The refusal `run` would give is the finding: it names
/// the file and says what to do.
fn require_check(world: &World, pot: &Pot) -> Option<Check> {
    if pot.require.is_empty() {
        return None;
    }
    let held: Result<()> = exec::check_require(world, pot);
    Some(match held {
        Ok(()) => Check::passed(format!("pot {}: its require files hold", pot.id)),
        Err(error) => Check::failed(format!("pot {}: {error}", pot.id)),
    })
}

/// Whether a reading of the pot is stored, how old it is, and whether it
/// knows the pot's limit. The store is asked and no client: this says what
/// `status` has to go on. A pot without a reading is said by
/// [`no_reading`], and a reading that knows no limit by [`no_limit`].
fn reading_check(world: &World, pot: &Pot) -> Check {
    let id = &pot.id;
    let Some(reading) = world.store.reading(id).ok().flatten() else {
        return no_reading(world, pot);
    };
    let age = age(world.now.saturating_sub(reading.observed_at));
    let known = format!("pot {id}: reading from {}, taken {age}", reading.source);
    if reading.windows.is_empty() {
        no_limit(world, pot, &known)
    } else {
        Check::passed(format!("{known}; its limit is known"))
    }
}

/// What is said about a pot whose reading has no window, which is a reading
/// that knows no limit; `known` is what the line says about the reading. A
/// metered pot is in order, as it is without a reading: it has no quota to
/// measure. A flat pot gets a note with the [`limit_advice`]. It is no
/// failure, because everything `doctor` is there to find works on such a
/// machine: the client, its hooks and the reading. Only a number is missing
/// that nobody has stated yet.
fn no_limit(world: &World, pot: &Pot, known: &str) -> Check {
    if pot.cost == Cost::Metered {
        return Check::passed(format!("{known}; metered, no quota to read"));
    }
    Check::note(format!("{known}; {}", limit_advice(world, pot)))
}

/// What makes the limit of a flat pot known whose reading knows none.
///
/// - The pot has a `limit` by now: the reading was taken before, and the
///   next look at the client measures against it. `status` takes that look.
/// - The client has a command that prints usage
///   ([`crate::clients::Client::usage_command`]): `refresh` asks it, and the
///   client's own count is the better answer than a number in a file.
/// - The client has none: `refresh` would pass the pot over, so only a
///   `limit` in the configuration is named.
fn limit_advice(world: &World, pot: &Pot) -> String {
    let program = world.program;
    if pot.limit.is_some() {
        return format!("it does not know the `limit` of the pot yet: run: {program} status");
    }
    let adapter = (world.clients)(pot.client);
    match adapter.usage_command(pot, &world.dirs.home) {
        Some(_) => {
            format!("its limit is not known: run: {program} refresh (or set `limit` for the pot)")
        }
        None => "its limit is not known: set `limit` for the pot".to_string(),
    }
}

/// What is said about a pot no reading is stored for. A metered pot is in
/// order, because it has no quota anybody could read. A flat pot gets a
/// note that says how a reading comes about: the client has not been used
/// yet, which is no fault of the installation. That the limit is not known
/// is only said of a pot whose limit has to come from a reading; one with a
/// `limit` of its own in the configuration has it already. The line sends
/// nobody to `refresh`: using the client once brings a reading on every
/// client, and `refresh` has nothing to ask on a client without a command
/// that prints usage.
fn no_reading(world: &World, pot: &Pot) -> Check {
    let id = &pot.id;
    if pot.cost == Cost::Metered {
        return Check::passed(format!("pot {id}: metered, no quota to read"));
    }
    let limit = match pot.limit {
        Some(_) => "",
        None => ", so its limit is not known",
    };
    Check::note(format!(
        "pot {id}: no reading yet{limit}; use the client once, then run: {} status",
        world.program
    ))
}

/// How long ago something was, for people: `2h 10m ago`, and `just now`
/// for a reading of this very second or one whose clock ran ahead.
fn age(seconds: i64) -> String {
    if seconds > 0 {
        format!("{} ago", time::human_duration(seconds))
    } else {
        "just now".to_string()
    }
}

/// What is said about the account variables of a client: one line for each
/// finding of [`stray_check`] and of [`dir_check`], or one line that says
/// there is none. The two rules are kept apart because they are repaired in
/// different places: a stray token in the shell or through `env_pass`, a
/// stray directory by comparing it with the `home` of the pots.
fn account_checks(world: &World, kind: ClientKind) -> Vec<Check> {
    let of_client = |pot: &&Pot| pot.client == kind;
    let pots: Vec<&Pot> = world.config.pots.iter().filter(of_client).collect();
    let findings = [
        stray_check(world, kind, &pots),
        dir_check(world, kind, &pots),
    ];
    let findings: Vec<Check> = findings.into_iter().flatten().collect();
    if findings.is_empty() {
        let text = format!("{kind}: no account variable is set that no pot expects");
        vec![Check::passed(text)]
    } else {
        findings
    }
}

/// Whether an account variable of a client is set here that none of its
/// `pots` accounts for; `None` when there is no such variable. Such a
/// variable sends every session started from this environment to an account
/// the configuration does not know. Names only: the value of such a
/// variable is a token. The variable that names the client's own directory
/// is passed over, because [`dir_check`] judges it by another rule.
fn stray_check(world: &World, kind: ClientKind, pots: &[&Pot]) -> Option<Check> {
    let adapter = (world.clients)(kind);
    let dir_env = adapter.dir_env();
    let stray: Vec<&str> = adapter
        .account_env()
        .iter()
        .copied()
        .filter(|name| Some(*name) != dir_env)
        .filter(|name| is_set(world, name))
        .filter(|name| !pots.iter().any(|pot| expects(pot, name)))
        .collect();
    (!stray.is_empty()).then(|| {
        Check::failed(format!(
            "{kind}: {} set in this environment, and no pot expects it through when_env or \
             env_pass",
            stray.join(", ")
        ))
    })
}

/// Whether the variable that names the client's own directory
/// ([`crate::clients::Client::dir_env`]) is set here to a directory none of
/// the client's `pots` has; `None` when there is nothing to say.
///
/// Set to the directory of a pot, the variable is how a pot with a `home` is
/// meant to be used, and a shell that exports it is in order. Set to another
/// directory, every session started from this environment draws from
/// something the configuration does not know, and that fails. Neither
/// `when_env` nor `env_pass` excuses it: the hooks would not find the pot of
/// such a session either. The adapter says whether a pot has the directory
/// ([`crate::clients::Client::owns_session`]), so `doctor` and the hooks
/// compare directories by one rule, the platform's rule for letter case
/// included.
///
/// The line names the variable and lists the directories as the
/// configuration writes them, so that the mismatch can be seen. What the
/// variable holds is not part of it: no value of the environment is printed.
fn dir_check(world: &World, kind: ClientKind, pots: &[&Pot]) -> Option<Check> {
    let adapter = (world.clients)(kind);
    let name = adapter.dir_env().filter(|name| is_set(world, name))?;
    let home = &world.dirs.home;
    if pots
        .iter()
        .any(|pot| adapter.owns_session(pot, world.env, home))
    {
        return None;
    }
    Some(Check::failed(format!(
        "{kind}: {name} set in this environment names a directory that no {kind} pot has; the \
         configured pots have: {}",
        pot_dirs(pots)
    )))
}

/// The directories of these pots for a line of the report: the `home` of
/// each as the configuration writes it, [`DEFAULT_DIR`] for a pot without
/// one, each once and in the order of the file. The spelling of the
/// configuration is the one the user wrote and has to compare with.
fn pot_dirs(pots: &[&Pot]) -> String {
    let mut dirs: Vec<&str> = Vec::new();
    for pot in pots {
        let dir = pot.home.as_deref().unwrap_or(DEFAULT_DIR);
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.join(", ")
}

/// Whether the variable `name` is set in this environment. One that is set
/// to nothing counts as unset, as it does where an adapter reads it.
fn is_set(world: &World, name: &str) -> bool {
    (world.env)(name).is_some_and(|value| !value.is_empty())
}

/// Whether a pot expects the variable `name` to be set: `when_env` gives it
/// a value, or an `env_pass` entry covers it. A `when_env` entry with an
/// empty value expects the opposite.
fn expects(pot: &Pot, name: &str) -> bool {
    let selected = pot
        .when_env
        .get(name)
        .is_some_and(|value| !value.is_empty());
    selected
        || pot
            .env_pass
            .iter()
            .any(|entry| process::covers(entry, name))
}

#[cfg(test)]
mod tests;
