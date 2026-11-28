//! Handing a task to a client, and asking a client for its usage.
//!
//! This is where the profile rule is enforced: a task only ever goes to a pot
//! its profile may use, and without a profile it goes nowhere. It is a guard
//! rail against mistakes, not a sandbox: a process that can run commands can
//! start a client itself.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::clients::{self, ClientKind, ExecPlan, Model, RunMode};
use crate::config::{self, Config, Cost, Pot, Require};
use crate::dealer::{self, DEPTH_ENV, World};
use crate::error::{Error, Result};
use crate::paths::{self, Env};
use crate::process;
use crate::profile::Resolved;
use crate::quota::Reading;
use crate::rank::{self, Ranked};
use crate::store;
use crate::time::{self, Unix};

/// Seconds a usage command may take.
pub const USAGE_TIMEOUT_SECS: u64 = 60;

/// How much of a `require` file is searched for its text.
const MAX_REQUIRE_BYTES: u64 = 1024 * 1024;

/// How a program is looked up on `PATH`: [`crate::process::find_program`] in
/// the program, and a stand-in in a test, which has no clients installed.
pub type ProgramFinder = fn(&str, Env) -> Option<PathBuf>;

/// How an entry of a variable list is matched against a name:
/// [`crate::process::covers`] in the program, and a stand-in in a test.
type Covers = fn(&str, &str) -> bool;

/// What `tokendealer run` was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// The profile named on the command line.
    pub profile: Option<String>,
    /// The pot named on the command line.
    pub pot: Option<String>,
    /// How much the task may do.
    pub mode: RunMode,
    /// The task, as the user or the requesting assistant wrote it.
    pub task: String,
    /// The directory the task works in.
    pub cwd: PathBuf,
    /// Seconds the task may run; the configured limit when `None`.
    pub timeout_secs: Option<u64>,
    /// The model the client is told to use; its own choice when `None`.
    pub model: Option<String>,
}

/// The pot a task goes to, and the profile that allowed it.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen<'a> {
    /// The pot.
    pub pot: &'a Pot,
    /// The profile the task runs under.
    pub profile: String,
}

/// Decide where a task goes. Every refusal is [`crate::Error::Policy`] and
/// says what to do about it.
///
/// 1. With [`crate::dealer::DEPTH_ENV`] set the answer is no: a handed-over
///    task does not hand over again.
/// 2. A `request.mode` above `settings.max_mode` is refused.
/// 3. The profile. With a [`crate::dealer::calling_session`] it is that
///    session's profile, for the directory in its record, or for
///    `request.cwd` while the record has none; a session without a profile
///    gets no task. Without a calling session it is the profile of
///    `request.cwd`. In both cases `request.cwd`, looked at on its own, must
///    not resolve to a different profile. `request.profile` must name a
///    configured profile ([`crate::Error::Usage`] otherwise); it may confirm
///    the profile found, and it decides only when there is no calling session
///    and the directory has no profile. Without any profile the answer is no.
///    A pins file or session record that cannot be read is a refusal too.
/// 4. The pot. A named pot must exist ([`crate::Error::Usage`] otherwise),
///    allow the profile and be an executor. Otherwise it is
///    [`handover_pot`] on readings no older than this call.
/// 5. Every `require` entry of the pot must hold: the file, which must be
///    named by an absolute path or one that starts with `~`, is a regular
///    file and, read up to 1 MiB, contains the text.
pub fn choose<'a>(world: &World<'a>, request: &RunRequest) -> Result<Chosen<'a>> {
    choose_with(world, request, process::find_program)
}

/// [`choose`] with the lookup of programs handed in, so that a test can say
/// which clients are installed.
fn choose_with<'a>(
    world: &World<'a>,
    request: &RunRequest,
    find: ProgramFinder,
) -> Result<Chosen<'a>> {
    if dealer::handed_over(world.env) {
        return refuse(
            "this is a handed-over task, and a handed-over task does not hand over again; \
             do the work in this session"
                .to_string(),
        );
    }
    check_mode(world.config, request.mode)?;
    let profile = task_profile(world, request)?;
    let pot = match &request.pot {
        Some(id) => named_pot(world, id, &profile)?,
        // An age of zero makes every stored reading too old: the client's
        // files are looked at now, and a stored reading only serves where
        // they say nothing.
        None => handover_pot(world, &profile, find, |pots| {
            dealer::readings(world, pots, 0)
        })?,
    };
    Ok(Chosen { pot, profile })
}

/// A refusal: the one error [`choose`] gives for everything a rule forbids.
fn refuse<T>(reason: String) -> Result<T> {
    Err(Error::Policy(reason))
}

/// Step 2 of [`choose`]: a task may not ask for more than the configuration
/// allows any task.
fn check_mode(config: &Config, mode: RunMode) -> Result<()> {
    let max = config.settings.max_mode;
    if mode <= max {
        return Ok(());
    }
    let (mode, max) = (mode_name(mode), mode_name(max));
    refuse(format!(
        "the mode {mode} is above settings.max_mode, which is {max}; ask for {max}, or raise \
         max_mode in the configuration"
    ))
}

/// A mode as the command line and the configuration spell it.
pub(crate) fn mode_name(mode: RunMode) -> &'static str {
    match mode {
        RunMode::Read => "read",
        RunMode::Write => "write",
        RunMode::Full => "full",
    }
}

/// Step 3 of [`choose`]: the profile a task runs under.
fn task_profile(world: &World, request: &RunRequest) -> Result<String> {
    if let Some(named) = &request.profile {
        dealer::require_profile(world.config, named)?;
    }
    let here = certain(dealer::session_profile(world, None, &request.cwd))?;
    let caller = dealer::calling_session(world);
    let found = match &caller {
        Some((client, id)) => Some(caller_profile(world, *client, id, request, here.as_ref())?),
        None => here,
    };
    match (found, &request.profile) {
        (Some(found), Some(named)) if found.profile != *named => refuse(format!(
            "--profile {named} contradicts the profile {}, which {} gives; leave --profile out, \
             or start the task where {named} applies",
            found.profile,
            dealer::source_name(&found.source)
        )),
        (Some(found), _) => Ok(found.profile),
        (None, Some(named)) => Ok(named.clone()),
        (None, None) => refuse(format!(
            "no profile applies to the directory of the task; name one with --profile, or pin \
             one with: {} profile set <name>",
            world.program
        )),
    }
}

/// The profile of the session that asks for the task: that of the directory
/// its record names, or of the task's directory while the record names none.
/// `here` is the profile of the task's directory looked at on its own, which
/// must not be a different one: a session of one profile does not send a
/// task into a directory of another.
fn caller_profile(
    world: &World,
    client: ClientKind,
    id: &str,
    request: &RunRequest,
    here: Option<&Resolved>,
) -> Result<Resolved> {
    let record = certain(world.store.session(client, id))?;
    let seen_in = record.and_then(|record| record.cwd).map(PathBuf::from);
    let dir = seen_in.as_deref().unwrap_or(&request.cwd);
    let Some(profile) = certain(dealer::session_profile(world, Some((client, id)), dir))? else {
        return refuse(format!(
            "this {client} session has no profile, so it gets no task; set one with: \
             {} profile set <name> --client {client} --session {}",
            world.program,
            store::safe_name(id)
        ));
    };
    match here.filter(|here| here.profile != profile.profile) {
        Some(here) => refuse(format!(
            "the directory of the task has the profile {}, and the session that asks works \
             under {}; a task does not cross profiles, so start it from a session of {}",
            here.profile, profile.profile, here.profile
        )),
        None => Ok(profile),
    }
}

/// Turn state that cannot be read into a refusal. A damaged pins file or
/// session record may hold the pin that says "work", so nothing is handed
/// over until it is repaired. The error names the file and never quotes it.
fn certain<T>(read: Result<T>) -> Result<T> {
    read.map_err(|error| Error::Policy(format!("the profile cannot be told for certain: {error}")))
}

/// Steps 4 and 5 of [`choose`] for a pot named on the command line. Naming
/// it is what allows a metered pot, and it is taken whatever it has left.
fn named_pot<'a>(world: &World<'a>, id: &str, profile: &str) -> Result<&'a Pot> {
    let config: &'a Config = world.config;
    let pot = config.pot(id).ok_or_else(|| unknown_pot(config, id))?;
    if !pot.allows(profile) {
        return refuse(format!(
            "the pot {} is not for the profile {profile}; the pots of {profile} are: {}",
            pot.id,
            dealer::pot_ids(&config.pots_for(profile))
        ));
    }
    if !pot.executor {
        return refuse(format!(
            "the pot {} takes no tasks (executor = false); name another pot, or leave --pot out",
            pot.id
        ));
    }
    check_require(world, pot)?;
    Ok(pot)
}

/// The error for a pot id the configuration does not have.
fn unknown_pot(config: &Config, id: &str) -> Error {
    let all: Vec<&Pot> = config.pots.iter().collect();
    Error::Usage(format!(
        "{id:?} is not a pot; the configured pots are: {}",
        dealer::pot_ids(&all)
    ))
}

/// The pot a task of `profile` goes to when it names none, or the refusal
/// that says why none takes it.
///
/// This is the one rule for a hand-over. `run` goes by it, and so does the
/// hand-over line of the brief, which must never name a pot that `run` would
/// then refuse. It asks more of a pot than `tokendealer next` does, which
/// names the subscription to turn to ([`crate::rank::best`] of all pots of
/// the profile):
///
/// - the candidates are the pots of the profile that are executors, that
///   are flat unless `settings.run_metered` is on, and whose program `find`
///   finds;
/// - they are ranked on what `read` says of them, and the first usable one
///   is taken. When none is usable the refusal says when the next one
///   resets and names the pots that were left out and why;
/// - every `require` entry of the pot taken must hold, or the task is
///   refused: no other pot stands in for an account that is not signed in.
///
/// `read` is handed the candidates, so that a caller who reads usage afresh
/// reads it for those pots only.
pub fn handover_pot<'a>(
    world: &World<'a>,
    profile: &str,
    find: ProgramFinder,
    read: impl FnOnce(&[&Pot]) -> BTreeMap<String, Reading>,
) -> Result<&'a Pot> {
    let config: &'a Config = world.config;
    let mut candidates = Vec::new();
    let mut left_out = Vec::new();
    for pot in config.pots_for(profile) {
        match unfit(world, pot, find) {
            Some(why) => left_out.push(format!("{} ({why})", pot.id)),
            None => candidates.push(pot),
        }
    }
    let ranked = rank::rank(&candidates, &read(&candidates), world.now);
    let Some(best) = rank::best(&ranked) else {
        let unusable = ranked
            .iter()
            .map(|entry| format!("{} ({})", entry.pot.id, entry.reason));
        left_out.extend(unusable);
        return refuse(nothing_usable(profile, &ranked, &left_out, world.now));
    };
    check_require(world, best.pot)?;
    Ok(best.pot)
}

/// Why a pot of the profile is no candidate for a task that names no pot, or
/// `None` when it is one. The lookup on `PATH` comes last, so that a pot that
/// is out anyway costs no look at the disk.
fn unfit(world: &World, pot: &Pot, find: ProgramFinder) -> Option<String> {
    if !pot.executor {
        return Some("takes no tasks".to_string());
    }
    if pot.cost == Cost::Metered && !world.config.settings.run_metered {
        return Some("metered, and settings.run_metered is off".to_string());
    }
    let program = (world.clients)(pot.client).program();
    match find(program, world.env) {
        Some(_) => None,
        None => Some(format!("{program} is not on PATH")),
    }
}

/// The refusal for a profile none of whose pots can take a task now.
/// `ranked` holds the candidates, none of them usable, and `left_out` every
/// pot of the profile with the reason it was passed over.
fn nothing_usable(profile: &str, ranked: &[Ranked], left_out: &[String], now: Unix) -> String {
    if left_out.is_empty() {
        return no_pots(profile);
    }
    // Unusable pots are ranked by their reset, soonest first.
    let next = ranked
        .iter()
        .find_map(|entry| Some((&entry.pot.id, entry.resets_at?)));
    let reset = match next {
        Some((id, reset)) => format!(
            "the next one, {id}, resets in {}",
            time::human_duration(reset.saturating_sub(now))
        ),
        None => "no reset is known".to_string(),
    };
    format!(
        "no pot of the profile {profile} can take a task now; {reset}. Left out: {}. Wait for \
         the reset, or name a pot with --pot",
        left_out.join("; ")
    )
}

/// What is wrong with a profile that has no pot at all, for `run` and for
/// `next` alike.
pub(crate) fn no_pots(profile: &str) -> String {
    format!("the profile {profile} has no pots; give it one in the configuration")
}

/// Step 5 of [`choose`]: every `require` entry of the pot must hold. This is
/// how a pot proves it is signed in to the account it is meant for. `doctor`
/// asks the same question for every pot, without handing anything over.
pub(crate) fn check_require(world: &World, pot: &Pot) -> Result<()> {
    let fault = pot
        .require
        .iter()
        .find_map(|entry| Some((entry, require_fault(entry, &world.dirs.home)?)));
    match fault {
        // The file is named as the configuration names it; what it holds and
        // what it should hold stay out of the message.
        Some((entry, fault)) => refuse(format!(
            "the pot {} requires the file {}, {fault}; sign the client in to the account the \
             pot is meant for, or correct the require entry",
            pot.id, entry.file
        )),
        None => Ok(()),
    }
}

/// What is wrong with a `require` entry, or `None` when it holds.
fn require_fault(entry: &Require, home: &Path) -> Option<&'static str> {
    let path = paths::expand_tilde(&entry.file, home);
    // A relative path would name another file in every directory a task is
    // started from, and one the assistant can write.
    if !path.is_absolute() {
        return Some("which is not an absolute path");
    }
    // A pipe or a device in place of the file could block for good.
    if !fs::metadata(&path).is_ok_and(|meta| meta.is_file()) {
        return Some("which is not there as a regular file");
    }
    let text = entry.contains.as_ref()?;
    (!file_contains(&path, text)).then_some("which does not hold the text the entry asks for")
}

/// Whether the first [`MAX_REQUIRE_BYTES`] of a file contain `text`. A file
/// that cannot be read contains nothing.
fn file_contains(path: &Path, text: &str) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_REQUIRE_BYTES)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return false;
    }
    // The search is on bytes, so that a file that is not UTF-8 all the way
    // through can still prove its account.
    let needle = text.as_bytes();
    needle.is_empty() || bytes.windows(needle.len()).any(|part| part == needle)
}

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
fn plan_with(world: &World, chosen: &Chosen, request: &RunRequest, covers: Covers) -> ExecPlan {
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

/// Refuse a `--model` that cannot be meant for the chosen pot: a name with
/// characters no model name has, a pot whose `args` already pick a model,
/// and, where the models of the pot were listed by `tokendealer models` or
/// are known to its adapter, a name that is not among them. Claude Code also
/// takes full model names that nothing lists, so there only the characters
/// are checked.
pub fn check_model(world: &World, chosen: &Chosen, request: &RunRequest) -> Result<()> {
    let Some(model) = request.model.as_deref() else {
        return Ok(());
    };
    let plain = |c: char| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@' | '[' | ']')
    };
    // A name that starts with `-` would be read by the client as a flag.
    let starts_well = model
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    if !starts_well || model.len() > MAX_MODEL_CHARS || !model.chars().all(plain) {
        return Err(Error::Usage(format!(
            "{model:?} is not a model name: up to {MAX_MODEL_CHARS} letters, digits and \
             . _ - : / @ [ ], starting with a letter or a digit"
        )));
    }
    let pot = chosen.pot;
    if pot
        .args
        .iter()
        .any(|arg| arg == "--model" || arg.starts_with("--model="))
    {
        return Err(Error::Usage(format!(
            "the pot {} picks its model in its args; leave out --model or take it out of args",
            pot.id
        )));
    }
    if pot.client == ClientKind::ClaudeCode {
        return Ok(());
    }
    let known = models_of(world, pot);
    if known.is_empty() || known.iter().any(|known| known.id == model) {
        return Ok(());
    }
    let ids: Vec<&str> = known.iter().map(|known| known.id.as_str()).collect();
    Err(Error::Usage(format!(
        "{} does not offer the model {model}; it offers {} (as listed when \
         `tokendealer models` last ran; run it again if the client has new ones)",
        pot.id,
        ids.join(", ")
    )))
}

/// The longest model name `--model` takes.
const MAX_MODEL_CHARS: usize = 100;

/// The store key under which `tokendealer models` keeps what a pot offers.
pub fn models_key(pot_id: &str) -> String {
    format!("models/{}.json", crate::store::safe_name(pot_id))
}

/// What `tokendealer models` stored for a pot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelList {
    /// When the client printed the list.
    pub observed_at: Unix,
    /// The models, in the client's order.
    pub models: Vec<Model>,
}

/// The models a pot offers as far as this machine knows: the list
/// `tokendealer models` stored, else what the adapter knows without asking.
/// A stored list that cannot be read counts as none.
pub fn models_of(world: &World, pot: &Pot) -> Vec<Model> {
    let stored: Option<ModelList> = world.store.read(&models_key(&pot.id)).ok().flatten();
    match stored {
        Some(list) if !list.models.is_empty() => list.models,
        _ => (world.clients)(pot.client).known_models(),
    }
}

/// Ask each named pot, or every pot when `pot_ids` is empty, which models
/// its client offers: the adapter's models command, run like a usage
/// command with the pot's environment and [`USAGE_TIMEOUT_SECS`], and its
/// answer stored under [`models_key`]. A client without such a command
/// answers with what its adapter knows, and nothing is stored. A failure of
/// one pot does not stop the others; an unknown pot id is
/// [`crate::Error::Usage`], and then nothing is started.
pub fn models(world: &World, pot_ids: &[String]) -> Result<Vec<(String, Result<Vec<Model>>)>> {
    let pots = pots_to_refresh(world.config, pot_ids)?;
    let asked = pots.into_iter().map(|pot| {
        let adapter = (world.clients)(pot.client);
        let answer = match adapter.models_command(pot, &world.dirs.home) {
            Some(command) => ask_models(world, pot, command),
            None => Ok(adapter.known_models()),
        };
        (pot.id.clone(), answer)
    });
    Ok(asked.collect())
}

/// Run the models command of one pot and store the list it printed. A
/// client that printed no model is an error: an empty list would read as
/// "nothing to choose from".
fn ask_models(world: &World, pot: &Pot, command: ExecPlan) -> Result<Vec<Model>> {
    let plan = usage_plan(world, pot, command)?;
    let output = process::capture(&plan, &world.dirs.home, USAGE_TIMEOUT_SECS, world.env)?;
    let models = (world.clients)(pot.client).parse_models(&process::strip_ansi(&output));
    if models.is_empty() {
        return Err(Error::Client(format!(
            "{} printed no model list that could be read",
            plan.program
        )));
    }
    let list = ModelList {
        observed_at: world.now,
        models: models.clone(),
    };
    world.store.write(&models_key(&pot.id), &list)?;
    Ok(models)
}

/// Complete the environment of a command that `pot`'s adapter planned; the
/// rule is spelled out at [`plan`]. A task and a usage command get the same
/// environment through this one function.
fn with_environment(world: &World, pot: &Pot, command: ExecPlan, covers: Covers) -> ExecPlan {
    let home = &world.dirs.home;
    // The pot is defined by these variables being absent, so no `env_pass`
    // entry may let one of them through. Nor may it let through what lifts
    // a mode or names the calling session, which no task may have.
    let unset = pot.when_env.iter().filter(|(_, value)| value.is_empty());
    let unset: Vec<String> = unset.map(|(name, _)| name.clone()).collect();
    let always = clients::always_absent(world.clients);
    let always: Vec<String> = always.into_iter().map(str::to_string).collect();
    let absent: Vec<&String> = command
        .env_remove
        .iter()
        .chain(&unset)
        .chain(&always)
        .collect();
    let mut env_keep = command.env_keep;
    for entry in kept(pot, &absent, covers) {
        push_once(&mut env_keep, entry);
    }
    let mut env_remove = command.env_remove;
    for entry in cleared(world).into_iter().chain(unset) {
        push_once(&mut env_remove, entry);
    }
    let set = pot.when_env.iter().filter(|(_, value)| !value.is_empty());
    let mut env: BTreeMap<String, String> = set
        .map(|(name, value)| (name.clone(), paths::home_text(value, home)))
        .collect();
    env.extend(command.env);
    env.extend(clients::pot_env(pot, home));
    env.insert(DEPTH_ENV.to_string(), "1".to_string());
    ExecPlan {
        env,
        env_remove,
        env_keep,
        ..command
    }
}

/// The `env_pass` entries of a pot that its plan keeps: all but those that
/// could spare one of the `absent` entries, which have to stay removed
/// whatever `env_pass` says. Two entries can meet in a variable when either
/// covers the other read as a name: `AWS_*` and `AWS_PROFILE`, or `AWS_*`
/// and `AWS_SESSION_*`.
fn kept(pot: &Pot, absent: &[&String], covers: Covers) -> Vec<String> {
    let meets = |pass: &String, entry: &String| covers(pass, entry) || covers(entry, pass);
    let spares_absent = |pass: &String| absent.iter().any(|entry| meets(pass, entry));
    let passed = pot.env_pass.iter().filter(|pass| !spares_absent(pass));
    passed.cloned().collect()
}

/// Every variable a handed-over task starts without: what selects an account
/// or names a session in any client, what lifts the limits of a mode, what a
/// session hands to the programs it starts besides its id, and what the
/// configuration adds. The
/// variables of all clients are taken, because a token of one client's
/// account is as much out of place in another client as in the wrong pot.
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

/// What `run --dry-run` prints: the pot and profile, the program with its
/// arguments, and the names of the variables the program would get and lose.
/// Never the prompt, and never the value of a variable.
///
/// Four lines: `pot: <id> (profile <name>)`, `runs: <program> <arguments>`,
/// `sets: <names>` and `removes: <entries>`, and a fifth, `keeps: <entries>`,
/// when the plan spares something from what it removes. The entries are those
/// of the plan, a prefix such as `AWS_*` included: which variables a prefix
/// means is only known where the program is started. What the plan holds for
/// standard input is never looked at, and every adapter hands the prompt over
/// there.
pub fn describe(chosen: &Chosen, plan: &ExecPlan) -> String {
    let words: Vec<String> = std::iter::once(&plan.program)
        .chain(&plan.args)
        .map(|word| shown_word(word))
        .collect();
    let sets: Vec<&str> = plan.env.keys().map(String::as_str).collect();
    let removes: Vec<&str> = plan.env_remove.iter().map(String::as_str).collect();
    let keeps: Vec<&str> = plan.env_keep.iter().map(String::as_str).collect();
    let lines = [
        Some(format!(
            "pot: {} (profile {})",
            chosen.pot.id, chosen.profile
        )),
        Some(format!("runs: {}", words.join(" "))),
        Some(format!("sets: {}", names(&sets))),
        Some(format!("removes: {}", names(&removes))),
        // A line that said `keeps: none` on every run would be noise: most
        // pots pass nothing on.
        (!keeps.is_empty()).then(|| format!("keeps: {}", names(&keeps))),
    ];
    lines.into_iter().flatten().collect::<Vec<_>>().join("\n")
}

/// One word of a command for people: as it is, or in quotes with escapes
/// when it is empty or holds a space, a quote or a control character, so
/// that the words can still be told apart.
fn shown_word(word: &str) -> String {
    let plain = |c: char| !c.is_whitespace() && !c.is_control() && !matches!(c, '"' | '\\');
    if !word.is_empty() && word.chars().all(plain) {
        word.to_string()
    } else {
        format!("{word:?}")
    }
}

/// Names as a list for people; `none` when there are none.
fn names(names: &[&str]) -> String {
    if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    }
}

/// Whether the client of the chosen pot can be started: its program is on
/// `PATH`. A pot named with `--pot` is taken without this look, and [`run`]
/// then fails as it starts the program, with this very error, so a dry run
/// asks here and fails the same way instead of describing a start that
/// cannot happen. A [`crate::Error::Client`], exit code 5, when it is not.
pub fn check_installed(world: &World, chosen: &Chosen) -> Result<()> {
    check_installed_with(world, chosen, process::find_program)
}

/// [`check_installed`] with the lookup of programs handed in.
fn check_installed_with(world: &World, chosen: &Chosen, find: ProgramFinder) -> Result<()> {
    let program = (world.clients)(chosen.pot.client).program();
    match find(program, world.env) {
        Some(_) => Ok(()),
        None => Err(Error::Client(format!("{program} is not on PATH"))),
    }
}

/// Hand over a task and wait for it: [`choose`], [`plan`], then
/// [`crate::process::run_to_end`] in the directory of the request after
/// [`crate::paths::resolve_dir`]. Returns the client's exit code. The time
/// limit is `request.timeout_secs`, at most `settings.run_timeout_secs`.
/// Nothing is printed here: what would be started is [`describe`]d by the
/// caller that was asked for a dry run, which then does not call this.
pub fn run(world: &World, request: &RunRequest) -> Result<i32> {
    let chosen = choose(world, request)?;
    check_model(world, &chosen, request)?;
    let plan = plan(world, &chosen, request);
    let limit = time_limit(request.timeout_secs, world.config.settings.run_timeout_secs);
    // The directory is resolved the way `choose` resolved it, so that the
    // task starts in the directory its profile was decided for.
    let cwd = dealer::resolved_dir(&request.cwd);
    process::run_to_end(&plan, &cwd, limit, world.env)
}

/// The seconds a task may run: what was asked for, but never more than the
/// configuration allows.
fn time_limit(asked: Option<u64>, max: u64) -> u64 {
    asked.map_or(max, |asked| asked.min(max))
}

/// Ask clients for authoritative usage and store what they say.
///
/// For each named pot, or every pot when `pot_ids` is empty, the adapter's
/// usage command is run through [`crate::process::capture`] in the home
/// directory, with the environment a handed-over task of that pot would get
/// and a time limit of [`USAGE_TIMEOUT_SECS`]; its output is cleaned with
/// [`crate::process::strip_ansi`] and given to the adapter. A pot whose
/// `require` does not hold is reported as failed and not started. The result
/// lists every pot that has a usage command with what came of it; a failure
/// of one pot does not stop the others. An unknown pot id is
/// [`crate::Error::Usage`], and then nothing is started at all.
pub fn refresh(
    world: &World,
    pot_ids: &[String],
) -> Result<Vec<(String, Result<Option<Reading>>)>> {
    let pots = pots_to_refresh(world.config, pot_ids)?;
    let asked = pots.into_iter().filter_map(|pot| {
        let adapter = (world.clients)(pot.client);
        let command = adapter.usage_command(pot, &world.dirs.home)?;
        Some((pot.id.clone(), ask_usage(world, pot, command)))
    });
    Ok(asked.collect())
}

/// The pots `refresh` was asked about, in the order they were named: all of
/// them when none is named.
fn pots_to_refresh<'a>(config: &'a Config, pot_ids: &[String]) -> Result<Vec<&'a Pot>> {
    if pot_ids.is_empty() {
        return Ok(config.pots.iter().collect());
    }
    pot_ids
        .iter()
        .map(|id| config.pot(id).ok_or_else(|| unknown_pot(config, id)))
        .collect()
}

/// Run the usage command of one pot and store the reading that follows from
/// what it printed.
fn ask_usage(world: &World, pot: &Pot, command: ExecPlan) -> Result<Option<Reading>> {
    let plan = usage_plan(world, pot, command)?;
    let output = process::capture(&plan, &world.dirs.home, USAGE_TIMEOUT_SECS, world.env)?;
    let clean = process::strip_ansi(&output);
    let adapter = (world.clients)(pot.client);
    let reading = adapter.absorb_usage(pot, &clean, &dealer::source_ctx(world))?;
    Ok(reading.map(|reading| dealer::keep_reading(world, pot, reading)))
}

/// What is started for the usage `command` of a pot: the command with the
/// environment a handed-over task of that pot gets, so that it asks the
/// account the pot is for and no other, and its hooks stay silent. A pot
/// whose `require` does not hold gets no plan: asking an account that is not
/// the pot's would store its usage under the pot's name.
fn usage_plan(world: &World, pot: &Pot, command: ExecPlan) -> Result<ExecPlan> {
    check_require(world, pot)?;
    Ok(with_environment(world, pot, command, process::covers))
}

#[cfg(test)]
mod tests;
