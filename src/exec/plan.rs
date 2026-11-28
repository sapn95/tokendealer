//! The command a task is started with, and its environment.

use std::collections::BTreeMap;

use crate::clients::{self, ClientKind, ExecPlan, RunMode};
use crate::config::{self, Pot};
use crate::dealer::{self, DEPTH_ENV, World};
use crate::paths;
use crate::process;

use super::{Chosen, RunRequest};

/// How an entry of a variable list is matched against a name:
/// [`crate::process::covers`] in the program, and a stand-in in a test.
pub(super) type Covers = fn(&str, &str) -> bool;

/// Build the command for a chosen pot.
///
/// The task is wrapped in `settings.template` with [`crate::config::fill`]:
/// `{task}`, `{cwd}` and `{access}` (from `settings.texts`) are replaced in
/// one pass, so braces inside the task are left alone. `{cwd}` is the
/// directory of the request after [`crate::paths::resolve_dir`].
///
/// The environment is built so that no account of one profile can ride along
/// into the other. `env_remove` gets every removal, unfiltered: what the
/// adapter's own plan removes, the `account_env` and `session_env` variables
/// of every adapter, not only the chosen one, everything `settings.env_clear`
/// names, and every `when_env` variable of the pot whose value is empty.
///
/// `env_keep` gets the pot's `env_pass`, and
/// [`crate::process::removed_variables`] spares what it covers. The two lists
/// meet there and not here, because only the real environment tells which
/// variables a prefix such as `AWS_*` removes, and so which one of them the
/// name `AWS_PROFILE` keeps. An `env_pass` entry is left out of `env_keep`
/// when it could spare a variable that has to be absent whatever `env_pass`
/// says: one the adapter's plan removes, one the pot's `when_env` wants
/// unset, or one of [`crate::clients::always_absent`], which lift the limits
/// of a mode or name the calling session. Such an entry is left out whole, a
/// prefix too: a prefix cannot keep all of its variables but one.
///
/// `env` gets, in this order: the pot's `when_env` (a non-empty value is
/// set, an empty one stays removed), what the adapter's plan sets, the pot's
/// `env`, and last [`crate::dealer::DEPTH_ENV`] as `1`. A leading `~/` in a
/// value is the home directory.
pub fn plan(world: &World, chosen: &Chosen, request: &RunRequest) -> ExecPlan {
    plan_with(world, chosen, request, process::covers)
}

/// [`plan`] with the matching of variable lists handed in, so that a test
/// can check the environment rule on its own.
pub(super) fn plan_with(
    world: &World,
    chosen: &Chosen,
    request: &RunRequest,
    covers: Covers,
) -> ExecPlan {
    let settings = &world.config.settings;
    let cwd = dealer::resolved_dir(&request.cwd);
    let values = [
        ("task", request.task.as_str()),
        ("cwd", &cwd.to_string_lossy()),
        ("access", settings.texts.access(request.mode)),
    ];
    let prompt = config::fill(&settings.template, &values);
    let adapter = (world.clients)(chosen.pot.client);
    let mut command = adapter.exec_plan(chosen.pot, request.mode, &prompt, &world.dirs.home);
    // All three clients take `--model <name>`; it comes last, after the
    // pot's own arguments, which `check_model` keeps free of a second one.
    if let Some(model) = &request.model {
        command.args.extend(["--model".to_string(), model.clone()]);
    }
    with_environment(world, chosen.pot, command, covers)
}

/// Complete the environment of a command that `pot`'s adapter planned; the
/// rule is spelled out at [`plan`]. A task and a usage command get the same
/// environment through this one function.
pub(super) fn with_environment(
    world: &World,
    pot: &Pot,
    command: ExecPlan,
    covers: Covers,
) -> ExecPlan {
    let home = &world.dirs.home;
    let unset = unset_by_pot(pot);
    let mut env_keep = command.env_keep;
    for entry in kept(pot, &absent(world, &command.env_remove, &unset), covers) {
        push_once(&mut env_keep, entry);
    }
    let mut env_remove = command.env_remove;
    for entry in cleared(world).into_iter().chain(unset) {
        push_once(&mut env_remove, entry);
    }
    let set = pot.when_env.iter().filter(|(_, value)| !value.is_empty());
    let mut env = BTreeMap::new();
    let layers = [
        set.map(|(name, value)| (name.clone(), paths::home_text(value, home)))
            .collect(),
        command.env,
        clients::pot_env(pot, home),
        BTreeMap::from([(DEPTH_ENV.to_string(), "1".to_string())]),
    ];
    for layer in layers {
        merge_env(&mut env, layer, cfg!(windows));
    }
    ExecPlan {
        env,
        env_remove,
        env_keep,
        ..command
    }
}

/// The variables that no `env_pass` entry may let through: what `removed`
/// says the adapter's plan removes, and what the pot wants `unset`. The pot is
/// defined by these being absent. So are the variables that lift a mode or
/// name the calling session, which no task may have.
fn absent<'a>(world: &World, removed: &'a [String], unset: &'a [String]) -> Vec<&'a str> {
    let always = clients::always_absent(world.clients);
    let named = removed.iter().chain(unset).map(String::as_str);
    named.chain(always).collect()
}

/// The `env_pass` entries of `pot` that a handed-over task of it keeps: the
/// ones [`plan`] puts into `env_keep`. `doctor` asks here whether a variable
/// that is set is let through on purpose.
pub(crate) fn passed(world: &World, pot: &Pot) -> Vec<String> {
    let adapter = (world.clients)(pot.client);
    let command = adapter.exec_plan(pot, RunMode::Read, "", &world.dirs.home);
    let unset = unset_by_pot(pot);
    let absent = absent(world, &command.env_remove, &unset);
    kept(pot, &absent, process::covers)
}

/// Lay `layer` over `env`. Where `windows` is set, a name replaces one that
/// differs from it in ASCII case only: Windows reads both as one variable and
/// would take whichever it meets last, which is the lower layer's when that
/// sorts after.
pub(super) fn merge_env(
    env: &mut BTreeMap<String, String>,
    layer: BTreeMap<String, String>,
    windows: bool,
) {
    for (name, value) in layer {
        if windows {
            env.retain(|other, _| !other.eq_ignore_ascii_case(&name));
        }
        env.insert(name, value);
    }
}

/// The variables the pot wants unset: its `when_env` entries with an empty
/// value.
fn unset_by_pot(pot: &Pot) -> Vec<String> {
    let empty = pot.when_env.iter().filter(|(_, value)| value.is_empty());
    empty.map(|(name, _)| name.clone()).collect()
}

/// The `env_pass` entries of a pot that its plan keeps: all but those that
/// could spare one of the `absent` entries, which have to stay removed
/// whatever `env_pass` says. Two entries can meet in a variable when either
/// covers the other read as a name: `AWS_*` and `AWS_PROFILE`, or `AWS_*`
/// and `AWS_SESSION_*`.
fn kept(pot: &Pot, absent: &[&str], covers: Covers) -> Vec<String> {
    let meets = |pass: &str, entry: &str| covers(pass, entry) || covers(entry, pass);
    let spares_absent = |pass: &str| absent.iter().any(|entry| meets(pass, entry));
    let passed = pot.env_pass.iter().filter(|pass| !spares_absent(pass));
    passed.cloned().collect()
}

/// Every variable a handed-over task starts without: what selects an account
/// or names a session in any client, what lifts the limits of a mode, what a
/// session hands to the programs it starts besides its id, and what the
/// configuration adds. The variables of all clients are taken, because a
/// token of one client's account is as much out of place in another client as
/// in the wrong pot.
fn cleared(world: &World) -> Vec<String> {
    let adapters = ClientKind::ALL
        .into_iter()
        .map(|kind| (world.clients)(kind));
    let of_clients = adapters.flat_map(|adapter| {
        let accounts = adapter.account_env().iter().copied();
        let mode = adapter.mode_env().iter().copied();
        let extras = adapter.session_extras().iter().copied();
        accounts
            .chain(mode)
            .chain(adapter.session_env())
            .chain(extras)
    });
    let configured = world.config.settings.env_clear.iter().map(String::as_str);
    of_clients.chain(configured).map(str::to_string).collect()
}

/// Add an entry to a list that holds each entry once, keeping the order.
fn push_once(list: &mut Vec<String>, entry: String) {
    if !list.contains(&entry) {
        list.push(entry);
    }
}
