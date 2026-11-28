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
mod tests {
    use super::*;
    use crate::dealer::fixtures::{
        ADAPTER_ENV, ADAPTER_REMOVES, CLAUDE_ACCOUNT_ENV, CLAUDE_DIR_ENV, CLAUDE_EXTRA_ENV,
        CLAUDE_SESSION_ENV, COPILOT_ACCOUNT_ENV, COPILOT_ALLOW_ENV, KIRO_ACCOUNT_ENV,
        KIRO_SESSION_ENV, Machine, reading, window,
    };
    use crate::store::Session;

    /// The pots of the invented user: a flat one and a metered one for work,
    /// and one for private.
    const POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]
reserve_percent = 10

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
cost = "metered"
when_env = { EXAMPLE_BACKEND = "1" }

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
when_env = { EXAMPLE_BACKEND = "" }
"#;

    /// The id of the session a command is started from.
    const SESSION: &str = "example-session-1";

    /// The task that is handed over.
    const TASK: &str = "Summarise the README.";

    /// Three days and two hours in seconds, which reads `3d 2h`.
    const IN_3D_2H: i64 = 3 * 86_400 + 2 * 3_600;

    /// A lookup that finds every client installed.
    fn all_installed(name: &str, _env: Env) -> Option<PathBuf> {
        Some(Path::new("/opt/example/bin").join(name))
    }

    /// A lookup on a machine where the Kiro stand-in is not installed.
    fn kiro_missing(name: &str, env: Env) -> Option<PathBuf> {
        all_installed(name, env).filter(|_| name != "example-kiro")
    }

    /// The rule of [`crate::process::covers`], for the tests of the
    /// environment: a name, or a prefix that ends in `*`.
    fn covers(entry: &str, variable: &str) -> bool {
        match entry.strip_suffix('*') {
            Some(prefix) => variable.starts_with(prefix),
            None => entry == variable,
        }
    }

    /// A machine with the [`POTS`] and default settings.
    fn machine() -> Machine {
        Machine::new("", POTS)
    }

    /// A request to hand [`TASK`] over from `cwd`, with nothing else asked.
    fn request(cwd: &Path) -> RunRequest {
        RunRequest {
            profile: None,
            pot: None,
            mode: RunMode::Read,
            task: TASK.to_string(),
            cwd: cwd.to_path_buf(),
            timeout_secs: None,
            model: None,
        }
    }

    /// The pot and the profile [`choose`] decides on, with `find` saying
    /// which clients are installed.
    fn chosen_with(
        machine: &Machine,
        request: &RunRequest,
        find: ProgramFinder,
    ) -> Result<(String, String)> {
        machine.with(|world| {
            let chosen = choose_with(world, request, find)?;
            Ok((chosen.pot.id.clone(), chosen.profile))
        })
    }

    /// The pot and the profile [`choose`] decides on when every client is
    /// installed.
    fn chosen(machine: &Machine, request: &RunRequest) -> Result<(String, String)> {
        chosen_with(machine, request, all_installed)
    }

    /// The decision for `pot` under `profile`.
    fn goes_to(pot: &str, profile: &str) -> (String, String) {
        (pot.to_string(), profile.to_string())
    }

    /// The text of a refusal; panics when the task was allowed or the error
    /// is of another kind.
    fn refusal(result: Result<(String, String)>) -> String {
        match result {
            Err(Error::Policy(reason)) => reason,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    /// Make this command one that is started from the Kiro session
    /// [`SESSION`], whose record is changed by `change`.
    fn called_from_session(machine: &mut Machine, change: impl FnOnce(&mut Session)) {
        machine.set(KIRO_SESSION_ENV, SESSION);
        machine
            .store
            .update_session(ClientKind::Kiro, SESSION, change)
            .unwrap();
    }

    /// A directory the way a session record holds it.
    fn recorded(dir: &Path) -> Option<String> {
        Some(paths::normalize(&dealer::resolved_dir(dir)))
    }

    /// Put text that is no JSON where a state file should be.
    fn damage(machine: &Machine, key: &str) {
        let file = machine.dirs.state_dir.join(key);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "{ not json").unwrap();
    }

    /// Let the Kiro stand-in report that `kiro-work` has used `used` of a
    /// month that ends in three days and two hours.
    fn kiro_has_used(machine: &Machine, used: f64) {
        let month = window("month", used, IN_3D_2H);
        machine.client_says("kiro-work", &reading("kiro-work", 0, vec![month]));
    }

    #[test]
    fn without_a_calling_session_the_directory_of_the_task_gives_the_profile() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let decision = chosen(&machine, &request(&repo)).unwrap();
        assert_eq!(decision, goes_to("kiro-work", "work"));
    }

    #[test]
    fn a_handed_over_task_does_not_hand_over_again() {
        let mut machine = machine();
        machine.set(DEPTH_ENV, "1");
        let repo = machine.dir("work/repo");
        let reason = refusal(chosen(&machine, &request(&repo)));
        assert!(reason.starts_with("this is a handed-over task"));
    }

    #[test]
    fn a_mode_above_max_mode_is_refused() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let write = RunRequest {
            mode: RunMode::Write,
            ..request(&repo)
        };
        let reason = refusal(chosen(&machine, &write));
        assert!(reason.starts_with("the mode write is above settings.max_mode, which is read"));
    }

    #[test]
    fn a_mode_up_to_max_mode_is_allowed() {
        let machine = Machine::new("max_mode = \"write\"", POTS);
        let repo = machine.dir("work/repo");
        let write = RunRequest {
            mode: RunMode::Write,
            ..request(&repo)
        };
        assert!(chosen(&machine, &write).is_ok());
    }

    #[test]
    fn a_profile_flag_must_name_a_configured_profile() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let hobby = RunRequest {
            profile: Some("hobby".to_string()),
            ..request(&repo)
        };
        assert!(matches!(chosen(&machine, &hobby), Err(Error::Usage(_))));
    }

    #[test]
    fn without_any_profile_the_task_goes_nowhere() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let reason = refusal(chosen(&machine, &request(&elsewhere)));
        assert!(reason.starts_with("no profile applies to the directory of the task"));
    }

    #[test]
    fn a_profile_flag_decides_where_no_session_and_no_directory_does() {
        let machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let private = RunRequest {
            profile: Some("private".to_string()),
            ..request(&elsewhere)
        };
        let decision = chosen(&machine, &private).unwrap();
        assert_eq!(decision, goes_to("claude-private", "private"));
    }

    #[test]
    fn a_profile_flag_may_confirm_the_profile_of_the_directory() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let work = RunRequest {
            profile: Some("work".to_string()),
            ..request(&repo)
        };
        assert_eq!(
            chosen(&machine, &work).unwrap(),
            goes_to("kiro-work", "work")
        );
    }

    #[test]
    fn a_profile_flag_that_contradicts_the_directory_is_refused() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let private = RunRequest {
            profile: Some("private".to_string()),
            ..request(&repo)
        };
        let reason = refusal(chosen(&machine, &private));
        let expected = "--profile private contradicts the profile work, which the paths rule \
                        \"~/work/*\" gives";
        assert!(reason.starts_with(expected));
    }

    #[test]
    fn a_calling_session_runs_under_the_profile_of_the_directory_in_its_record() {
        let mut machine = machine();
        let repo = machine.dir("work/repo");
        let elsewhere = machine.dir("elsewhere");
        called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
        let decision = chosen(&machine, &request(&elsewhere)).unwrap();
        assert_eq!(decision, goes_to("kiro-work", "work"));
    }

    #[test]
    fn a_calling_session_whose_record_has_no_directory_is_judged_by_the_tasks_directory() {
        let mut machine = machine();
        let repo = machine.dir("work/repo");
        machine.set(KIRO_SESSION_ENV, SESSION);
        let decision = chosen(&machine, &request(&repo)).unwrap();
        assert_eq!(decision, goes_to("kiro-work", "work"));
    }

    #[test]
    fn a_calling_session_runs_under_its_pin_where_the_directory_has_no_profile() {
        let mut machine = machine();
        let elsewhere = machine.dir("elsewhere");
        called_from_session(&mut machine, |record| {
            record.pinned_profile = Some("work".to_string());
            record.cwd = recorded(&elsewhere);
        });
        let decision = chosen(&machine, &request(&elsewhere)).unwrap();
        assert_eq!(decision, goes_to("kiro-work", "work"));
    }

    #[test]
    fn a_calling_session_without_a_profile_gets_no_task() {
        let mut machine = machine();
        let elsewhere = machine.dir("elsewhere");
        machine.set(KIRO_SESSION_ENV, SESSION);
        let reason = refusal(chosen(&machine, &request(&elsewhere)));
        let expected = "this kiro session has no profile, so it gets no task; set one with: \
                        tokendealer profile set <name> --client kiro --session example-session-1";
        assert_eq!(reason, expected);
    }

    #[test]
    fn a_profile_flag_does_not_decide_for_a_calling_session() {
        let mut machine = machine();
        let elsewhere = machine.dir("elsewhere");
        machine.set(KIRO_SESSION_ENV, SESSION);
        let private = RunRequest {
            profile: Some("private".to_string()),
            ..request(&elsewhere)
        };
        let reason = refusal(chosen(&machine, &private));
        assert!(reason.starts_with("this kiro session has no profile"));
    }

    #[test]
    fn a_calling_session_cannot_send_a_task_into_a_directory_of_another_profile() {
        let mut machine = machine();
        let repo = machine.dir("work/repo");
        let notes = machine.dir("src/notes");
        called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
        let reason = refusal(chosen(&machine, &request(&notes)));
        let expected = "the directory of the task has the profile private, and the session that \
                        asks works under work";
        assert!(reason.starts_with(expected));
    }

    #[test]
    fn a_session_in_a_work_repository_cannot_run_as_private_from_a_directory_without_rules() {
        let mut machine = machine();
        let repo = machine.dir("work/repo");
        let elsewhere = machine.dir("elsewhere");
        called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
        let private = RunRequest {
            profile: Some("private".to_string()),
            ..request(&elsewhere)
        };
        let reason = refusal(chosen(&machine, &private));
        assert!(reason.starts_with("--profile private contradicts the profile work"));
    }

    #[test]
    fn pins_that_cannot_be_read_are_a_refusal() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        damage(&machine, store::PINS);
        let reason = refusal(chosen(&machine, &request(&repo)));
        assert!(reason.starts_with("the profile cannot be told for certain"));
    }

    #[test]
    fn a_session_record_that_cannot_be_read_is_a_refusal() {
        let mut machine = machine();
        let repo = machine.dir("work/repo");
        machine.set(KIRO_SESSION_ENV, SESSION);
        damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
        let reason = refusal(chosen(&machine, &request(&repo)));
        assert!(reason.starts_with("the profile cannot be told for certain"));
    }

    /// A request from `cwd` that names a pot.
    fn request_for_pot(cwd: &Path, pot: &str) -> RunRequest {
        RunRequest {
            pot: Some(pot.to_string()),
            ..request(cwd)
        }
    }

    #[test]
    fn a_named_pot_must_exist() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let result = chosen(&machine, &request_for_pot(&repo, "kiro-hobby"));
        assert!(matches!(result, Err(Error::Usage(_))));
    }

    #[test]
    fn a_named_pot_must_allow_the_profile() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let reason = refusal(chosen(&machine, &request_for_pot(&repo, "claude-private")));
        let expected = "the pot claude-private is not for the profile work; the pots of work \
                        are: kiro-work, claude-work";
        assert_eq!(reason, expected);
    }

    /// The [`POTS`] with `kiro-work` closed to tasks.
    fn pots_without_kiro_executor() -> String {
        POTS.replacen("reserve_percent = 10", "executor = false", 1)
    }

    #[test]
    fn a_named_pot_must_be_an_executor() {
        let machine = Machine::new("", &pots_without_kiro_executor());
        let repo = machine.dir("work/repo");
        let reason = refusal(chosen(&machine, &request_for_pot(&repo, "kiro-work")));
        assert!(reason.starts_with("the pot kiro-work takes no tasks"));
    }

    #[test]
    fn a_named_pot_may_be_metered() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let decision = chosen(&machine, &request_for_pot(&repo, "claude-work")).unwrap();
        assert_eq!(decision, goes_to("claude-work", "work"));
    }

    #[test]
    fn a_named_pot_is_taken_whatever_it_has_left() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        kiro_has_used(&machine, 1.0);
        let decision = chosen(&machine, &request_for_pot(&repo, "kiro-work")).unwrap();
        assert_eq!(decision, goes_to("kiro-work", "work"));
    }

    #[test]
    fn a_flat_pot_at_its_reserve_is_not_passed_over_for_a_metered_one() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        // 90% used leaves exactly the 10% reserve.
        kiro_has_used(&machine, 0.9);
        let reason = refusal(chosen(&machine, &request(&repo)));
        let expected = "no pot of the profile work can take a task now; the next one, kiro-work, \
                        resets in 3d 2h. Left out: claude-work (metered, and \
                        settings.run_metered is off); kiro-work (only the 10% reserve is left). \
                        Wait for the reset, or name a pot with --pot";
        assert_eq!(reason, expected);
    }

    #[test]
    fn with_run_metered_a_metered_pot_takes_over_from_a_flat_one_at_its_reserve() {
        let machine = Machine::new("run_metered = true", POTS);
        let repo = machine.dir("work/repo");
        kiro_has_used(&machine, 0.9);
        let decision = chosen(&machine, &request(&repo)).unwrap();
        assert_eq!(decision, goes_to("claude-work", "work"));
    }

    #[test]
    fn a_flat_pot_goes_before_a_metered_one_even_with_run_metered() {
        let machine = Machine::new("run_metered = true", POTS);
        let repo = machine.dir("work/repo");
        let decision = chosen(&machine, &request(&repo)).unwrap();
        assert_eq!(decision, goes_to("kiro-work", "work"));
    }

    #[test]
    fn a_pot_whose_program_is_not_on_path_is_left_out() {
        let machine = Machine::new("run_metered = true", POTS);
        let repo = machine.dir("work/repo");
        let decision = chosen_with(&machine, &request(&repo), kiro_missing).unwrap();
        assert_eq!(decision, goes_to("claude-work", "work"));
    }

    #[test]
    fn a_named_pot_whose_program_is_not_on_path_cannot_be_started() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let named = RunRequest {
            pot: Some("kiro-work".to_string()),
            ..request(&repo)
        };
        let checked = |find: ProgramFinder| {
            machine.with(|world| {
                let chosen = choose_with(world, &named, find)?;
                check_installed_with(world, &chosen, find)
            })
        };
        assert!(checked(all_installed).is_ok());
        match checked(kiro_missing) {
            Err(error @ Error::Client(_)) => {
                assert_eq!(error.to_string(), "client: example-kiro is not on PATH");
                assert_eq!(error.exit_code(), 5);
            }
            other => panic!("expected a client error, got {other:?}"),
        }
    }

    #[test]
    fn a_pot_left_out_for_its_program_is_named_when_nothing_else_is_left() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let reason = refusal(chosen_with(&machine, &request(&repo), kiro_missing));
        let expected = "no pot of the profile work can take a task now; no reset is known. Left \
                        out: kiro-work (example-kiro is not on PATH); claude-work (metered, and \
                        settings.run_metered is off). Wait for the reset, or name a pot with \
                        --pot";
        assert_eq!(reason, expected);
    }

    #[test]
    fn a_pot_that_takes_no_tasks_is_left_out_when_none_is_named() {
        let machine = Machine::new("", &pots_without_kiro_executor());
        let repo = machine.dir("work/repo");
        let reason = refusal(chosen(&machine, &request(&repo)));
        assert!(reason.contains("Left out: kiro-work (takes no tasks);"));
    }

    #[test]
    fn candidates_are_ranked_on_what_the_clients_say_now() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        // A second old, and still too old to decide where a task goes.
        let stored = reading("kiro-work", 1, vec![window("month", 0.5, IN_3D_2H)]);
        machine.store.put_reading(&stored).unwrap();
        kiro_has_used(&machine, 1.0);
        let reason = refusal(chosen(&machine, &request(&repo)));
        assert!(reason.contains("kiro-work (empty until the reset in 3d 2h)"));
    }

    /// The [`POTS`] with a `require` entry on `kiro-work`.
    fn pots_with_proof(entry: &str) -> String {
        let require = format!("reserve_percent = 10\nrequire = [{entry}]");
        POTS.replacen("reserve_percent = 10", &require, 1)
    }

    /// A `require` entry for the account file of the Kiro stand-in.
    const PROOF: &str = "{ file = \"~/.example-kiro/account.json\", contains = \
                         \"example-work-login\" }";

    /// A machine whose `kiro-work` pot has the [`PROOF`] entry, and the
    /// directory the account file belongs in.
    fn machine_with_proof() -> (Machine, PathBuf) {
        let machine = Machine::new("", &pots_with_proof(PROOF));
        let dir = machine.dir(".example-kiro");
        (machine, dir)
    }

    #[test]
    fn a_pot_whose_required_file_holds_its_text_takes_the_task() {
        let (machine, dir) = machine_with_proof();
        let account = "{\"login\": \"example-work-login\"}";
        fs::write(dir.join("account.json"), account).unwrap();
        let repo = machine.dir("work/repo");
        let decision = chosen(&machine, &request(&repo)).unwrap();
        assert_eq!(decision, goes_to("kiro-work", "work"));
    }

    #[test]
    fn a_pot_whose_required_file_is_missing_gets_no_task() {
        let (machine, _dir) = machine_with_proof();
        let repo = machine.dir("work/repo");
        let reason = refusal(chosen(&machine, &request(&repo)));
        let expected = "the pot kiro-work requires the file ~/.example-kiro/account.json, which \
                        is not there as a regular file; sign the client in to the account the \
                        pot is meant for, or correct the require entry";
        assert_eq!(reason, expected);
    }

    #[test]
    fn a_directory_in_place_of_a_required_file_does_not_hold() {
        let (machine, dir) = machine_with_proof();
        fs::create_dir(dir.join("account.json")).unwrap();
        let repo = machine.dir("work/repo");
        let reason = refusal(chosen(&machine, &request(&repo)));
        assert!(reason.contains("which is not there as a regular file"));
    }

    #[test]
    fn a_required_file_without_its_text_does_not_hold() {
        let (machine, dir) = machine_with_proof();
        let account = "{\"login\": \"example-user\"}";
        fs::write(dir.join("account.json"), account).unwrap();
        let repo = machine.dir("work/repo");
        let reason = refusal(chosen(&machine, &request(&repo)));
        assert!(reason.contains("which does not hold the text the entry asks for"));
        assert!(!reason.contains("example-work-login"));
    }

    #[test]
    fn a_required_file_is_searched_up_to_one_mebibyte() {
        let (machine, dir) = machine_with_proof();
        let filler = " ".repeat(usize::try_from(MAX_REQUIRE_BYTES).unwrap());
        fs::write(dir.join("account.json"), filler + "example-work-login").unwrap();
        let repo = machine.dir("work/repo");
        let reason = refusal(chosen(&machine, &request(&repo)));
        assert!(reason.contains("which does not hold the text the entry asks for"));
    }

    #[test]
    fn a_required_file_without_a_text_only_has_to_be_there() {
        let entry = "{ file = \"~/.example-kiro/account.json\" }";
        let machine = Machine::new("", &pots_with_proof(entry));
        fs::write(machine.dir(".example-kiro").join("account.json"), "{}").unwrap();
        let repo = machine.dir("work/repo");
        assert!(chosen(&machine, &request(&repo)).is_ok());
    }

    #[test]
    fn a_required_file_named_by_a_relative_path_does_not_hold() {
        // The tests run in the directory of the crate, where this file is.
        let entry = Require {
            file: "Cargo.toml".to_string(),
            contains: None,
        };
        assert!(Path::new(&entry.file).is_file());
        let fault = require_fault(&entry, Path::new("/home/example-user"));
        assert_eq!(fault, Some("which is not an absolute path"));
    }

    /// Pots whose variables exercise every part of the environment rule.
    const ENV_POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[pot.when_env]
EXAMPLE_BACKEND = "1"
EXAMPLE_REGION = ""
EXAMPLE_DIR = "~/.example-work"
EXAMPLE_SET_BY = "when_env"

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_CLOUD_REGION = "" }
env = { EXAMPLE_SET_BY = "pot", EXAMPLE_HOME = "~/.example-work" }
env_pass = ["EXAMPLE_KIRO_ACCOUNT", "EXAMPLE_CLOUD_*"]
args = ["--settings", "~/.example-work/settings.json"]
"#;

    /// What the configuration of [`env_machine`] clears for every task.
    const ENV_SETTINGS: &str = "env_clear = [\"EXAMPLE_CLOUD_*\", \"EXAMPLE_PROXY\"]";

    /// A machine with the [`ENV_POTS`] and the [`ENV_SETTINGS`].
    fn env_machine() -> Machine {
        Machine::new(ENV_SETTINGS, ENV_POTS)
    }

    /// The plan for handing `request` to the pot `pot_id`.
    fn planned(machine: &Machine, pot_id: &str, request: &RunRequest) -> ExecPlan {
        machine.with(|world| {
            let chosen = Chosen {
                pot: world.config.pot(pot_id).unwrap(),
                profile: "work".to_string(),
            };
            plan_with(world, &chosen, request, covers)
        })
    }

    /// Whether `check_model` lets `model` through for the pot `pot_id`.
    fn model_check(machine: &Machine, pot_id: &str, model: &str) -> Result<()> {
        let repo = machine.dir("work/repo");
        let request = RunRequest {
            model: Some(model.to_string()),
            ..request(&repo)
        };
        machine.with(|world| {
            let chosen = Chosen {
                pot: world.config.pot(pot_id).unwrap(),
                profile: "work".to_string(),
            };
            check_model(world, &chosen, &request)
        })
    }

    #[test]
    fn a_model_goes_last_on_the_command_line() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let asked = RunRequest {
            model: Some("claude-sonnet-5.5".to_string()),
            ..request(&repo)
        };
        let plan = planned(&machine, "kiro-work", &asked);
        assert_eq!(
            plan.args[plan.args.len() - 2..],
            ["--model", "claude-sonnet-5.5"]
        );
        let without = planned(&machine, "kiro-work", &request(&repo));
        assert!(!without.args.iter().any(|arg| arg == "--model"));
    }

    #[test]
    fn a_model_that_a_stored_list_does_not_name_is_refused() {
        let machine = machine();
        // Nothing stored yet: the pot's models are not known, so any name goes.
        assert!(model_check(&machine, "kiro-work", "example-model").is_ok());
        let list = ModelList {
            observed_at: 1,
            models: vec![Model {
                id: "auto".to_string(),
                note: Some("default".to_string()),
            }],
        };
        machine
            .store
            .write(&models_key("kiro-work"), &list)
            .unwrap();
        assert!(model_check(&machine, "kiro-work", "auto").is_ok());
        let refused = model_check(&machine, "kiro-work", "example-model").unwrap_err();
        assert!(
            refused
                .to_string()
                .starts_with("kiro-work does not offer the model example-model; it offers auto"),
            "{refused}"
        );
        // Claude Code takes full names nothing lists, so only the form counts.
        assert!(model_check(&machine, "claude-work", "claude-example-9").is_ok());
        // A full name as Claude Code takes it on Vertex AI.
        assert!(model_check(&machine, "claude-work", "claude-example-4-5@20251001").is_ok());
    }

    #[test]
    fn a_model_is_refused_for_a_pot_whose_args_pick_one() {
        let pots = POTS.replace(
            "reserve_percent = 10",
            "reserve_percent = 10\nargs = [\"--model\", \"auto\"]",
        );
        let machine = Machine::new("", &pots);
        let refused = model_check(&machine, "kiro-work", "auto").unwrap_err();
        assert!(
            refused.to_string().contains("picks its model in its args"),
            "{refused}"
        );
    }

    #[test]
    fn a_model_name_with_characters_no_model_has_is_refused() {
        let machine = machine();
        for bad in [
            "",
            "a b",
            "x;rm",
            "--trust-all-tools",
            "-p",
            &"m".repeat(101),
        ] {
            let refused = model_check(&machine, "claude-work", bad).unwrap_err();
            assert_eq!(refused.exit_code(), 2, "{bad:?}");
        }
    }

    /// The plan for handing [`TASK`] to the pot `pot_id` of [`env_machine`].
    fn env_plan(pot_id: &str) -> ExecPlan {
        let machine = env_machine();
        let repo = machine.dir("work/repo");
        planned(&machine, pot_id, &request(&repo))
    }

    /// Whether a plan removes this entry.
    fn removes(plan: &ExecPlan, entry: &str) -> bool {
        plan.env_remove.iter().any(|removed| removed == entry)
    }

    /// The value a plan sets a variable to.
    fn set_to<'a>(plan: &'a ExecPlan, name: &str) -> Option<&'a str> {
        plan.env.get(name).map(String::as_str)
    }

    #[test]
    fn the_account_variables_of_every_client_are_removed() {
        let plan = env_plan("kiro-work");
        let accounts = [
            CLAUDE_ACCOUNT_ENV,
            CLAUDE_DIR_ENV,
            KIRO_ACCOUNT_ENV,
            COPILOT_ACCOUNT_ENV,
        ];
        assert!(accounts.iter().all(|name| removes(&plan, name)));
    }

    #[test]
    fn the_session_variables_of_every_client_are_removed() {
        let plan = env_plan("kiro-work");
        assert!(removes(&plan, CLAUDE_SESSION_ENV));
        assert!(removes(&plan, KIRO_SESSION_ENV));
    }

    #[test]
    fn what_the_configuration_clears_is_removed() {
        let plan = env_plan("kiro-work");
        assert!(removes(&plan, "EXAMPLE_CLOUD_*"));
        assert!(removes(&plan, "EXAMPLE_PROXY"));
    }

    #[test]
    fn what_the_adapter_removes_stays_removed() {
        assert!(removes(&env_plan("kiro-work"), ADAPTER_REMOVES));
    }

    #[test]
    fn no_entry_is_removed_twice() {
        let plan = env_plan("kiro-work");
        let mut unique = plan.env_remove.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(plan.env_remove.len(), unique.len());
    }

    /// Whether a plan keeps this entry.
    fn keeps(plan: &ExecPlan, entry: &str) -> bool {
        plan.env_keep.iter().any(|kept| kept == entry)
    }

    #[test]
    fn every_removal_is_planned_whatever_env_pass_says() {
        let plan = env_plan("claude-work");
        assert!(removes(&plan, KIRO_ACCOUNT_ENV));
        assert!(removes(&plan, "EXAMPLE_CLOUD_*"));
    }

    #[test]
    fn what_a_session_hands_to_its_programs_is_removed_for_every_pot() {
        assert!(removes(&env_plan("claude-work"), CLAUDE_EXTRA_ENV));
        assert!(removes(&env_plan("kiro-work"), CLAUDE_EXTRA_ENV));
    }

    #[test]
    fn an_env_pass_entry_is_kept() {
        assert!(keeps(&env_plan("claude-work"), KIRO_ACCOUNT_ENV));
    }

    #[test]
    fn a_pot_without_env_pass_keeps_nothing() {
        assert_eq!(env_plan("kiro-work").env_keep, Vec::<String>::new());
    }

    /// A machine with default settings, which clear `AWS_*`, and one pot
    /// with these lines of its own.
    fn machine_with_pot(lines: &str) -> Machine {
        let pot = format!(
            "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n{lines}"
        );
        Machine::new("", &pot)
    }

    /// The plan for handing [`TASK`] to the one pot of [`machine_with_pot`].
    fn plan_of_pot(lines: &str) -> ExecPlan {
        let machine = machine_with_pot(lines);
        let repo = machine.dir("work/repo");
        planned(&machine, "kiro-work", &request(&repo))
    }

    #[test]
    fn a_single_name_in_env_pass_is_kept_while_its_prefix_is_still_removed() {
        let plan = plan_of_pot("env_pass = [\"AWS_PROFILE\"]");
        assert!(removes(&plan, "AWS_*"));
        assert_eq!(plan.env_keep, ["AWS_PROFILE"]);
    }

    #[test]
    fn an_env_pass_name_that_when_env_wants_unset_is_not_kept() {
        let plan = plan_of_pot(
            "env_pass = [\"AWS_PROFILE\", \"AWS_REGION\"]\nwhen_env = { AWS_PROFILE = \"\" }",
        );
        assert_eq!(plan.env_keep, ["AWS_REGION"]);
    }

    #[test]
    fn an_env_pass_prefix_that_covers_what_when_env_wants_unset_is_not_kept() {
        let plan = env_plan("claude-work");
        assert!(!keeps(&plan, "EXAMPLE_CLOUD_*"));
    }

    #[test]
    fn an_env_pass_entry_that_meets_what_the_adapter_removes_is_not_kept() {
        for pass in [
            ADAPTER_REMOVES,
            "EXAMPLE_REMOVED_*",
            "EXAMPLE_REMOVED_BY_ADAPTER*",
        ] {
            let plan = plan_of_pot(&format!("env_pass = [\"{pass}\", \"AWS_PROFILE\"]"));
            assert_eq!(plan.env_keep, ["AWS_PROFILE"], "{pass}");
        }
    }

    #[test]
    fn an_env_pass_entry_that_only_shares_a_start_with_an_absent_variable_is_kept() {
        let plan = plan_of_pot("env_pass = [\"AWS_PROFILE_*\"]\nwhen_env = { AWS_PROFILE = \"\" }");
        assert_eq!(plan.env_keep, ["AWS_PROFILE_*"]);
    }

    #[test]
    fn an_env_pass_entry_that_meets_a_session_or_mode_variable_is_not_kept() {
        for pass in [
            CLAUDE_EXTRA_ENV,
            CLAUDE_SESSION_ENV,
            KIRO_SESSION_ENV,
            COPILOT_ALLOW_ENV,
            "EXAMPLE_COPILOT_*",
        ] {
            let plan = plan_of_pot(&format!("env_pass = [\"{pass}\", \"AWS_PROFILE\"]"));
            assert_eq!(plan.env_keep, ["AWS_PROFILE"], "{pass}");
            assert!(pass.ends_with('*') || removes(&plan, pass), "{pass}");
        }
    }

    #[test]
    fn an_env_pass_entry_is_kept_once() {
        let plan = plan_of_pot("env_pass = [\"AWS_PROFILE\", \"AWS_PROFILE\"]");
        assert_eq!(plan.env_keep, ["AWS_PROFILE"]);
    }

    #[test]
    fn a_when_env_value_is_set_for_the_task() {
        assert_eq!(set_to(&env_plan("kiro-work"), "EXAMPLE_BACKEND"), Some("1"));
    }

    #[test]
    fn an_empty_when_env_value_is_removed_and_not_set() {
        let plan = env_plan("kiro-work");
        assert!(removes(&plan, "EXAMPLE_REGION"));
        assert_eq!(set_to(&plan, "EXAMPLE_REGION"), None);
    }

    #[test]
    fn an_empty_when_env_value_stays_removed_whatever_env_pass_says() {
        let plan = env_plan("claude-work");
        assert!(removes(&plan, "EXAMPLE_CLOUD_REGION"));
        let spared = |kept: &String| covers(kept, "EXAMPLE_CLOUD_REGION");
        assert!(!plan.env_keep.iter().any(spared));
    }

    #[test]
    fn a_tilde_in_a_when_env_value_is_the_home_directory() {
        let machine = env_machine();
        let repo = machine.dir("work/repo");
        let plan = planned(&machine, "kiro-work", &request(&repo));
        let expected = machine.dirs.home.join(".example-work");
        assert_eq!(
            set_to(&plan, "EXAMPLE_DIR"),
            Some(&*expected.to_string_lossy())
        );
    }

    #[test]
    fn a_tilde_in_a_value_of_the_pots_env_is_the_home_directory() {
        let machine = env_machine();
        let repo = machine.dir("work/repo");
        let plan = planned(&machine, "claude-work", &request(&repo));
        let expected = machine.dirs.home.join(".example-work");
        assert_eq!(
            set_to(&plan, "EXAMPLE_HOME"),
            Some(&*expected.to_string_lossy())
        );
    }

    #[test]
    fn what_the_adapter_sets_goes_over_when_env() {
        assert_eq!(set_to(&env_plan("kiro-work"), ADAPTER_ENV), Some("adapter"));
    }

    #[test]
    fn the_pots_env_goes_over_what_the_adapter_sets() {
        assert_eq!(set_to(&env_plan("claude-work"), ADAPTER_ENV), Some("pot"));
    }

    #[test]
    fn the_depth_marker_is_set_last_and_to_one() {
        // The stand-in sets the marker to a value of its own.
        assert_eq!(set_to(&env_plan("kiro-work"), DEPTH_ENV), Some("1"));
    }

    #[test]
    fn program_and_arguments_are_those_of_the_adapter() {
        let machine = env_machine();
        let repo = machine.dir("work/repo");
        let plan = planned(&machine, "claude-work", &request(&repo));
        let settings = machine.dirs.home.join(".example-work/settings.json");
        let args = ["--mode=Read", "--settings", &*settings.to_string_lossy()];
        assert_eq!(plan.program, "example-claude");
        assert_eq!(plan.args, args);
    }

    /// The default template around `task`, for a task in `cwd` that is told
    /// `access`.
    fn wrapped(task: &str, cwd: &Path, access: &str) -> String {
        let cwd = dealer::resolved_dir(cwd);
        // The task goes in last, so that braces in it are not read again.
        config::DEFAULT_TEMPLATE
            .replace("{cwd}", &cwd.to_string_lossy())
            .replace("{access}", access)
            .replace("{task}", task)
    }

    #[test]
    fn the_task_is_wrapped_in_the_template() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let plan = planned(&machine, "kiro-work", &request(&repo));
        let expected = wrapped(TASK, &repo, config::TEXT_ACCESS_READ);
        assert_eq!(plan.stdin, Some(expected));
    }

    #[test]
    fn placeholders_inside_the_task_arrive_as_they_were_written() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let task = "Explain what {cwd} and {access} stand for in a {task} template.";
        let literal = RunRequest {
            task: task.to_string(),
            ..request(&repo)
        };
        let plan = planned(&machine, "kiro-work", &literal);
        let expected = wrapped(task, &repo, config::TEXT_ACCESS_READ);
        assert_eq!(plan.stdin, Some(expected));
    }

    #[test]
    fn the_directory_in_the_template_is_the_resolved_one() {
        let machine = machine();
        let repo = machine.dir("work/repo");
        let roundabout = repo.join("../repo");
        let plan = planned(&machine, "kiro-work", &request(&roundabout));
        let line = format!(
            "Working directory: {}\n",
            dealer::resolved_dir(&repo).display()
        );
        assert!(plan.stdin.unwrap().contains(&line));
    }

    /// The line of the default template that tells a task of `mode` its
    /// access, on a machine with these settings.
    fn access_line(settings: &str, mode: RunMode) -> String {
        let machine = Machine::new(settings, POTS);
        let repo = machine.dir("work/repo");
        let request = RunRequest {
            mode,
            ..request(&repo)
        };
        let prompt = planned(&machine, "kiro-work", &request).stdin.unwrap();
        let line = prompt.lines().find(|line| line.starts_with("Access: "));
        line.unwrap().to_string()
    }

    #[test]
    fn a_reading_task_is_told_that_it_may_only_read() {
        let expected = "Access: read-only. Do not change files and do not run commands.";
        assert_eq!(access_line("", RunMode::Read), expected);
    }

    #[test]
    fn a_writing_task_is_told_that_it_may_edit_files() {
        let expected = "Access: you may create and edit files here. Do not delete files and do \
                        not run commands.";
        assert_eq!(access_line("", RunMode::Write), expected);
    }

    #[test]
    fn a_task_without_limits_is_told_so() {
        let expected = "Access: full. You may change files and run commands.";
        assert_eq!(access_line("", RunMode::Full), expected);
    }

    #[test]
    fn changed_access_texts_are_used() {
        let settings = "texts = { access_read = \"look\", access_write = \"edit\", access_full \
                        = \"anything\" }";
        let lines =
            [RunMode::Read, RunMode::Write, RunMode::Full].map(|mode| access_line(settings, mode));
        assert_eq!(lines, ["Access: look", "Access: edit", "Access: anything"]);
    }

    #[test]
    fn a_changed_template_is_used() {
        let machine = Machine::new("template = \"{access} | {task}\"", POTS);
        let repo = machine.dir("work/repo");
        let plan = planned(&machine, "kiro-work", &request(&repo));
        let expected = format!("{} | {TASK}", config::TEXT_ACCESS_READ);
        assert_eq!(plan.stdin, Some(expected));
    }

    /// A plan as an adapter and [`plan`] would leave it, with a prompt and
    /// values that must not be shown.
    fn plan_to_describe() -> ExecPlan {
        let env = [
            ("EXAMPLE_HOME", "/home/example-user/.example-work"),
            (DEPTH_ENV, "1"),
        ];
        ExecPlan {
            program: "example-kiro".to_string(),
            args: ["chat", "--trust-tools=fs_read", "two words", ""]
                .map(str::to_string)
                .to_vec(),
            stdin: Some(TASK.to_string()),
            env: env
                .into_iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            env_remove: vec!["EXAMPLE_CLOUD_*".to_string(), KIRO_ACCOUNT_ENV.to_string()],
            env_keep: Vec::new(),
        }
    }

    /// What `run --dry-run` prints for `plan` on its way to `kiro-work`.
    fn described(plan: &ExecPlan) -> String {
        let machine = machine();
        let chosen = Chosen {
            pot: machine.config.pot("kiro-work").unwrap(),
            profile: "work".to_string(),
        };
        describe(&chosen, plan)
    }

    #[test]
    fn a_dry_run_shows_pot_profile_command_and_the_names_of_the_variables() {
        let expected = "\
pot: kiro-work (profile work)
runs: example-kiro chat --trust-tools=fs_read \"two words\" \"\"
sets: EXAMPLE_HOME, TOKENDEALER_DEPTH
removes: EXAMPLE_CLOUD_*, EXAMPLE_KIRO_ACCOUNT";
        assert_eq!(described(&plan_to_describe()), expected);
    }

    #[test]
    fn a_dry_run_names_what_the_plan_keeps_on_a_line_of_its_own() {
        let plan = ExecPlan {
            env_keep: vec![
                "EXAMPLE_CLOUD_PROFILE".to_string(),
                "EXAMPLE_PROXY_*".to_string(),
            ],
            ..plan_to_describe()
        };
        let expected = format!(
            "{}\nkeeps: EXAMPLE_CLOUD_PROFILE, EXAMPLE_PROXY_*",
            described(&plan_to_describe())
        );
        assert_eq!(described(&plan), expected);
    }

    #[test]
    fn a_dry_run_never_shows_the_prompt() {
        assert!(!described(&plan_to_describe()).contains(TASK));
    }

    #[test]
    fn a_dry_run_never_shows_the_value_of_a_variable() {
        assert!(!described(&plan_to_describe()).contains(".example-work"));
    }

    #[test]
    fn a_dry_run_says_so_when_no_variable_is_set_or_removed() {
        let bare = ExecPlan {
            program: "example-kiro".to_string(),
            ..ExecPlan::default()
        };
        let expected =
            "pot: kiro-work (profile work)\nruns: example-kiro\nsets: none\nremoves: none";
        assert_eq!(described(&bare), expected);
    }

    #[test]
    fn a_task_runs_for_the_configured_time_when_none_is_asked_for() {
        assert_eq!(time_limit(None, 900), 900);
    }

    #[test]
    fn a_task_may_ask_for_less_time_than_is_configured() {
        assert_eq!(time_limit(Some(60), 900), 60);
    }

    #[test]
    fn a_task_never_runs_longer_than_is_configured() {
        assert_eq!(time_limit(Some(5_000), 900), 900);
    }

    #[test]
    fn a_task_that_is_refused_is_not_run() {
        let mut machine = machine();
        machine.set(DEPTH_ENV, "1");
        let repo = machine.dir("work/repo");
        let result = machine.with(|world| run(world, &request(&repo)));
        assert!(matches!(result, Err(Error::Policy(_))));
    }

    /// The [`POTS`] and a Copilot pot, whose stand-in has a usage command,
    /// with a proof of its account that is not in place.
    fn pots_with_copilot() -> String {
        let copilot = r#"
[[pot]]
id = "copilot-work"
client = "copilot"
profiles = ["work"]
require = [{ file = "~/.example-copilot/config.json", contains = "example-work-login" }]
"#;
        format!("{POTS}{copilot}")
    }

    /// What [`refresh`] reports for these pot ids: each pot with whether its
    /// usage could be asked for.
    fn refreshed(machine: &Machine, ids: &[&str]) -> Result<Vec<(String, bool)>> {
        let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
        let results = machine.with(|world| refresh(world, &ids))?;
        Ok(results
            .into_iter()
            .map(|(pot, result)| (pot, result.is_ok()))
            .collect())
    }

    #[test]
    fn refreshing_an_unknown_pot_is_a_usage_error() {
        let result = refreshed(&machine(), &["kiro-hobby"]);
        assert!(matches!(result, Err(Error::Usage(_))));
    }

    #[test]
    fn a_pot_without_a_usage_command_is_not_listed() {
        assert_eq!(refreshed(&machine(), &["kiro-work"]).unwrap(), []);
    }

    #[test]
    fn a_pot_whose_require_does_not_hold_is_reported_as_failed_and_not_started() {
        let machine = Machine::new("", &pots_with_copilot());
        // Asking every pot: the two without a usage command drop out, and
        // the one that has one fails before anything is started.
        let expected = [("copilot-work".to_string(), false)];
        assert_eq!(refreshed(&machine, &[]).unwrap(), expected);
    }

    #[test]
    fn a_refresh_is_refused_by_the_require_rule_before_any_client_is_looked_for() {
        let machine = Machine::new("", &pots_with_copilot());
        let ids = ["copilot-work".to_string()];
        let results = machine.with(|world| refresh(world, &ids)).unwrap();
        let reasons: Vec<String> = results
            .into_iter()
            .map(|(_, result)| refusal(result.map(|_| (String::new(), String::new()))))
            .collect();
        // Without the rule the stand-in would be looked for on `PATH`, and
        // the failure would be that of a client that is not installed.
        assert_eq!(reasons.len(), 1);
        assert!(
            reasons[0].starts_with(
                "the pot copilot-work requires the file ~/.example-copilot/config.json"
            ),
            "{reasons:?}"
        );
    }

    /// The plan [`usage_plan`] makes for the usage command of the Copilot
    /// stand-in, on a machine where the proof of its account is in place.
    fn copilot_usage_plan() -> ExecPlan {
        let machine = Machine::new("", &pots_with_copilot());
        let proof = machine.dir(".example-copilot").join("config.json");
        fs::write(proof, "{ \"login\": \"example-work-login\" }").unwrap();
        machine.with(|world| {
            let pot = world.config.pot("copilot-work").unwrap();
            let adapter = (world.clients)(pot.client);
            let command = adapter.usage_command(pot, &world.dirs.home).unwrap();
            usage_plan(world, pot, command).unwrap()
        })
    }

    #[test]
    fn a_usage_command_is_marked_as_a_handed_over_task() {
        let plan = copilot_usage_plan();
        assert_eq!(plan.env.get(DEPTH_ENV).map(String::as_str), Some("1"));
    }

    #[test]
    fn a_usage_command_starts_without_the_account_variables_of_any_client() {
        let plan = copilot_usage_plan();
        for name in [COPILOT_ACCOUNT_ENV, KIRO_ACCOUNT_ENV, CLAUDE_ACCOUNT_ENV] {
            assert!(
                plan.env_remove.contains(&name.to_string()),
                "{name}: {:?}",
                plan.env_remove
            );
        }
    }

    #[test]
    fn a_calling_session_without_a_profile_gets_no_task_for_a_directory_that_has_one() {
        let mut machine = machine();
        let elsewhere = machine.dir("elsewhere");
        let repo = machine.dir("work/repo");
        // The session was last seen where no rule and no pin gives a
        // profile; the task is asked for in a directory of `work`.
        called_from_session(&mut machine, |record| record.cwd = recorded(&elsewhere));
        let reason = refusal(chosen(&machine, &request(&repo)));
        assert!(
            reason.starts_with("this kiro session has no profile, so it gets no task"),
            "{reason}"
        );
    }
}
