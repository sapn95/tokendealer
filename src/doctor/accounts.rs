//! Account variables in this environment that no pot accounts for.

use crate::clients::ClientKind;
use crate::config::Pot;
use crate::dealer::World;
use crate::exec;
use crate::process;

use super::Check;

/// What a pot without a `home` is listed as where the directories of pots are
/// shown: where a client keeps its files by default only its adapter knows.
const DEFAULT_DIR: &str = "the client's default directory";

/// What is said about the account variables of a client: one line for each
/// finding of [`stray_check`] and of [`dir_check`], or one line that says
/// there is none. The two rules are kept apart because they are repaired in
/// different places: a stray token in the shell or through `env_pass`, a
/// stray directory by comparing it with the `home` of the pots.
pub(super) fn account_checks(world: &World, kind: ClientKind) -> Vec<Check> {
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
        .filter(|name| !pots.iter().any(|pot| expects(world, pot, name)))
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
pub(super) fn dir_check(world: &World, kind: ClientKind, pots: &[&Pot]) -> Option<Check> {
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
/// a value, or an `env_pass` entry covers it and a task of the pot keeps that
/// entry ([`crate::exec::passed`]). A `when_env` entry with an empty value
/// expects the opposite, and so an `env_pass` entry that would spare such a
/// variable does not count.
fn expects(world: &World, pot: &Pot, name: &str) -> bool {
    expects_on(world, pot, name, cfg!(windows))
}

/// [`expects`] with the platform passed in, so that a test on any system can
/// check both: names are compared without regard to ASCII case on Windows.
pub(super) fn expects_on(world: &World, pot: &Pot, name: &str, windows: bool) -> bool {
    let same = |other: &str| {
        if windows {
            other.eq_ignore_ascii_case(name)
        } else {
            other == name
        }
    };
    let selected = pot
        .when_env
        .iter()
        .any(|(other, value)| same(other) && !value.is_empty());
    selected
        || exec::passed(world, pot)
            .iter()
            .any(|entry| process::covers(entry, name))
}
