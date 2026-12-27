//! Offloading a task that holds no work data to a pot of another profile.
//!
//! A session of a profile in `[offload].from` may hand a text-only task to
//! `[offload].pot` with `tokendealer run --offload --data-free`. The task is
//! scanned in memory, the quota and the day's limits are checked, and the
//! client is started in an empty directory of its own with a fixed set of
//! flags: none of the user's setup, no shell, no network tool, no file
//! outside that directory. Its answer and the files it made come back on
//! standard output in a frame marked as untrusted, and the caller reviews
//! them. Nothing is ever written into the caller's directory.
//!
//! This is a guard rail. The scan cannot tell that a text holds no work
//! data, and the isolation rests on the client honouring its flags; see
//! `docs/adr/0009-isolated-offload-to-a-private-pot.md` and
//! `docs/guarantees-and-limits.md`.

mod charset;
mod gate;
pub(crate) mod log;
mod markers;
mod plan;
mod program;
mod result;
mod scan;
mod scratch;
mod views;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::clients::{ExecPlan, RunMode};
use crate::config::{Config, Offload, Pot};
use crate::dealer::{self, World};
use crate::error::{Error, Result};
use crate::exec;
use crate::process;

use self::gate::{Caller, plain_refusal};
use self::log::Entry;
pub use self::log::OFFLOAD_LOG;
use self::scan::Words;

/// The exit code of an offload whose client failed or said its answer is an
/// error: the answer is not printed.
pub const CLIENT_FAILED_EXIT: i32 = 5;

/// What `tokendealer run --offload` was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffloadRequest {
    /// The pot named on the command line; must be the offload's.
    pub pot: Option<String>,
    /// The profile named on the command line; refused.
    pub profile: Option<String>,
    /// `read` or `write`.
    pub mode: RunMode,
    /// The task.
    pub task: String,
    /// The directory of the session that asks.
    pub cwd: PathBuf,
    /// Seconds the run may take, at most `[offload].timeout_secs`.
    pub timeout_secs: Option<u64>,
    /// The model the client is told to use.
    pub model: Option<String>,
    /// Whether the caller stated that the task holds no work data.
    pub data_free: bool,
    /// Whether the run's directory is kept for a week instead of
    /// `[offload].keep_hours`.
    pub keep: bool,
}

/// What an offload printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The exit code.
    pub code: i32,
    /// The framed answer, or nothing when the client failed.
    pub stdout: String,
    /// A line for standard error when the client failed.
    pub stderr: Option<String>,
}

/// Offload a task; see the module. Every refusal is [`Error::Policy`] in
/// the wording of `settings.texts.offload_refused`; from the moment the
/// calling session is known each one is logged with its gate, and three in
/// an hour lock the offload for the rest of that hour.
pub fn run(world: &World, request: &OffloadRequest) -> Result<Outcome> {
    let unix = cfg!(any(target_os = "macos", target_os = "linux"));
    let (offload, caller) = gate::admit(world, request, unix)?;
    let refuse = |gate: &str, reason: &str| refusal(world, offload, &caller, request, gate, reason);
    let pot = world
        .config
        .pot(&offload.pot)
        .ok_or_else(|| refuse("pot", "offload.pot is not a pot"))?;
    let (allowed, caller_max) =
        project_limits(world, request).map_err(|error| refuse("project", &error.to_string()))?;
    gate::check_request(offload, request, caller_max, allowed)
        .map_err(|(gate, reason)| refuse(gate, &reason))?;
    let counted = || {
        log::entries(world.store)
            .map(|entries| log::counts(&entries, world.now))
            .map_err(|error| refuse("log", &error.to_string()))
    };
    let counts = counted()?;
    gate::check_limits(offload, &counts).map_err(|(gate, reason)| refuse(gate, &reason))?;
    let findings = scan::scan(&request.task, &words(offload));
    if !findings.is_empty() {
        let rules = scan::described(&findings);
        return Err(refuse(
            &rules,
            &format!("the scan found {rules}; the content is not shown"),
        ));
    }
    let reading = dealer::stored_reading(world, pot);
    gate::check_quota(offload, pot, reading.as_ref(), counts.last_run(), world.now)
        .map_err(|(gate, reason)| refuse(gate, &reason))?;
    exec::check_require(world, pot).map_err(|error| refuse("require", &error.to_string()))?;
    let environment = |plan: ExecPlan| environment(world, pot, plan);
    let program = program::resolve(
        &offload.program,
        &world.dirs.home,
        world.env,
        world.store,
        &environment,
    )
    .map_err(|error| refuse("program", &error.to_string()))?;
    let scratch =
        prepare(world, offload, request).map_err(|error| refuse("scratch", &error.to_string()))?;
    // The lock of the root is held from here to the end of the run, so no
    // other offload can start in between: the limits and the reading are
    // judged again on what the log holds now.
    let counts = counted()?;
    gate::check_limits(offload, &counts).map_err(|(gate, reason)| refuse(gate, &reason))?;
    let reading = dealer::stored_reading(world, pot);
    let left = gate::check_quota(offload, pot, reading.as_ref(), counts.last_run(), world.now)
        .map_err(|(gate, reason)| refuse(gate, &reason))?;
    let mut start = entry(world, "start", &caller, request, offload);
    start.id = Some(scratch.id.clone());
    start.reading_left_percent = Some(left);
    start.reading_age_s = reading.map(|reading| world.now.saturating_sub(reading.observed_at));
    start.claude_version = Some(program.version.clone());
    log::write(world.store, &start)?;
    let started = Instant::now();
    let finished = execute(world, offload, pot, request, &program, &scratch);
    let elapsed = i64::try_from(started.elapsed().as_secs()).unwrap_or(i64::MAX);
    let mut end = Entry {
        ts: Entry::new("end", world.now.saturating_add(elapsed)).ts,
        ..entry(world, "end", &caller, request, offload)
    };
    end.id = Some(scratch.id.clone());
    end.duration_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
    let outcome = match finished {
        Ok((outcome, report)) => {
            report.fill(&mut end);
            end.exit = Some(outcome.code);
            outcome
        }
        Err(error) => {
            end.exit = Some(error.exit_code());
            let _ = log::write(world.store, &end);
            return Err(error);
        }
    };
    // The run has happened; a line that cannot be added now changes nothing
    // about it, and the next run refuses if the log stays unwritable.
    let _ = log::write(world.store, &end);
    Ok(outcome)
}

/// What the project files allow the offload: whether it may run at all,
/// and the most it may do. Both the directory the command starts in and the
/// directory the calling session was last seen in count, as for a
/// hand-over, so that a shell call from elsewhere cannot leave a project's
/// limit behind; the lower limit of the two holds. The global `max_mode` is
/// the limit of hand-overs and the offload has its own, so only a
/// `max_mode` that a project file sets itself lowers it.
fn project_limits(world: &World, request: &OffloadRequest) -> Result<(bool, RunMode)> {
    let here = dealer::resolved_dir(&request.cwd);
    let mut dirs = vec![here.clone()];
    if let Some((client, id)) = dealer::calling_session(world) {
        let record = world.store.session(client, &id)?;
        if let Some(seen) = record.and_then(|record| record.cwd) {
            let seen = dealer::resolved_dir(Path::new(&seen));
            if seen != here {
                dirs.push(seen);
            }
        }
    }
    let mut allowed = true;
    let mut most = RunMode::Write;
    for dir in &dirs {
        let project = dealer::project_for_run_in(world, dir)?;
        allowed &= project.config.settings.offload;
        if let Some(mode) = project
            .config
            .project
            .as_ref()
            .and_then(|scope| scope.max_mode)
        {
            most = most.min(mode);
        }
    }
    Ok((allowed, most))
}

/// Log a refusal and make its error. The text of the task never goes into
/// the log; `gate` names the check, or the scan's rules and their counts.
fn refusal(
    world: &World,
    offload: &Offload,
    caller: &Caller,
    request: &OffloadRequest,
    gate: &str,
    reason: &str,
) -> Error {
    let mut line = entry(world, "refused", caller, request, offload);
    line.rule = Some(gate.to_string());
    // A refusal that cannot be logged is still a refusal.
    let _ = log::write(world.store, &line);
    plain_refusal(world, reason)
}

/// The fields every log line of a run shares.
fn entry(
    world: &World,
    event: &str,
    caller: &Caller,
    request: &OffloadRequest,
    offload: &Offload,
) -> Entry {
    Entry {
        client: Some(caller.client.as_str().to_string()),
        session: Some(caller.session.clone()),
        profile: Some(caller.profile.clone()),
        caller_pot: Some(caller.pot.clone().unwrap_or_else(|| "none".to_string())),
        pot: Some(offload.pot.clone()),
        mode: Some(request.mode.as_str().to_string()),
        task_bytes: Some(request.task.len()),
        ..Entry::new(event, world.now)
    }
}

/// The words and limits the scan is given.
fn words(offload: &Offload) -> Words<'_> {
    Words {
        hosts: &offload.hosts,
        ticket_prefixes: &offload.ticket_prefixes,
        markers: &offload.markers,
        collected: &offload.collected_markers,
        max_task_bytes: offload.max_task_bytes,
        max_code_lines: offload.max_code_lines,
    }
}

/// Variables an offload's client never inherits, on top of what every
/// hand-over clears: everything of Claude Code and of its accounts.
const OFFLOAD_CLEARED: [&str; 6] = [
    "CLAUDE_*",
    "CLAUDECODE",
    "ANTHROPIC_*",
    "AWS_*",
    "GOOGLE_*",
    "OTEL_*",
];

/// The environment of the offload's client: that of a hand-over to `pot`,
/// whose clearing of accounts and sessions holds here too, with nothing
/// kept on the pot's word and the variables of [`plan::OFFLOAD_ENV`] on top.
fn environment(world: &World, pot: &Pot, plan: ExecPlan) -> ExecPlan {
    let adapter = (world.clients)(pot.client);
    let base = adapter.exec_plan(pot, RunMode::Read, "", &world.dirs.home);
    let with_account = ExecPlan {
        env: base.env,
        env_remove: base.env_remove,
        ..plan
    };
    let mut planned = exec::with_environment(world, pot, with_account);
    planned.env_keep.clear();
    // The calling session's own switches stay behind as well: a variable
    // that forces session persistence, picks a model or names the session
    // would reach past the flags. The pot's own variables, set below the
    // removal, still apply.
    for prefix in OFFLOAD_CLEARED {
        if !planned.env_remove.iter().any(|entry| entry == prefix) {
            planned.env_remove.push((*prefix).to_string());
        }
    }
    for (name, value) in plan::OFFLOAD_ENV {
        planned.env.insert(name.to_string(), value.to_string());
    }
    planned
}

/// Make the run's directory, check that no profile reaches it, sweep the
/// old ones and write the settings file.
fn prepare(world: &World, offload: &Offload, request: &OffloadRequest) -> Result<scratch::Scratch> {
    let home = &world.dirs.home;
    let owner = scratch::user_id(home)
        .ok_or_else(|| Error::Policy("offload: the user id cannot be told".to_string()))?;
    let root = scratch::root(&offload.dir, home, world.env);
    let scratch = scratch::prepare(&root, owner, request.keep)?;
    let keep = Duration::from_secs(u64::from(offload.keep_hours) * 3600);
    // Old directories go first; the lock of the root is held, so none of
    // them is in use. One that cannot be removed waits for the next run.
    let _ = scratch::sweep(&root, owner, keep, false);
    check_no_profile(world, &scratch.work)?;
    scratch::write_private(&scratch.settings, plan::SETTINGS.as_bytes())?;
    Ok(scratch)
}

/// Refuse a run's directory that any rule, pin, project file, default or
/// remote gives a profile. The calling session's own pin is not asked: it
/// holds for every directory the session looks at, and would refuse them
/// all.
fn check_no_profile(world: &World, work: &std::path::Path) -> Result<()> {
    let dir = dealer::resolved_dir(work);
    let project = dealer::effective_in(world, &dir);
    let profile = dealer::profile_under(world, &project.config, None, &dir)?;
    let remotes = crate::git::remotes(&dir, &dealer::resolved_home_of(&world.dirs.home));
    if project.config.project.is_some() || profile.is_some() || !remotes.is_empty() {
        return Err(Error::Policy(
            "offload: the run's directory has a profile or a repository around it; set \
             offload.dir to a directory outside every rule"
                .to_string(),
        ));
    }
    Ok(())
}

/// What a finished run adds to its log line.
#[derive(Debug, Clone, Copy, Default)]
struct Report {
    /// Whether the client said its answer is an error.
    is_error: bool,
    /// Files handed back, skipped, and their bytes.
    files: (usize, usize, usize),
    /// Bytes printed.
    output: usize,
    /// The client's cost estimate.
    cost: Option<f64>,
}

impl Report {
    /// Put the report into the end line of the log.
    fn fill(self, entry: &mut Entry) {
        entry.is_error = Some(self.is_error);
        entry.files_n = Some(self.files.0);
        entry.files_skipped_n = Some(self.files.1);
        entry.files_bytes = Some(self.files.2);
        entry.output_bytes = Some(self.output);
        entry.cost_usd = self.cost;
    }
}

/// Start the client in the run's directory, wait for it within the limits,
/// and frame what it handed back.
fn execute(
    world: &World,
    offload: &Offload,
    pot: &Pot,
    request: &OffloadRequest,
    program: &program::Program,
    scratch: &scratch::Scratch,
) -> Result<(Outcome, Report)> {
    let inputs = plan::Inputs {
        program: &program.path,
        settings: &scratch.settings,
        task: &request.task,
        budget_usd: offload.budget_usd,
        model: request.model.as_deref(),
    };
    let plan = environment(world, pot, plan::offload_plan(request.mode, &inputs));
    let limit = request.timeout_secs.map_or(offload.timeout_secs, |asked| {
        asked.min(offload.timeout_secs)
    });
    let captured = process::capture_all(
        &plan,
        &scratch.work,
        limit,
        world.env,
        offload.max_output_bytes,
    )?;
    let parsed = result::parse(&captured.stdout);
    let cost = parsed.as_ref().and_then(|parsed| parsed.total_cost_usd);
    let failed = |why: String| {
        let report = Report {
            is_error: true,
            cost,
            ..Report::default()
        };
        let outcome = Outcome {
            code: if captured.code == process::TIMEOUT_EXIT {
                process::TIMEOUT_EXIT
            } else {
                CLIENT_FAILED_EXIT
            },
            stdout: String::new(),
            stderr: Some(why),
        };
        Ok((outcome, report))
    };
    if captured.code == process::TIMEOUT_EXIT {
        return failed("the offloaded task ran out of time; nothing is shown".to_string());
    }
    if captured.cut {
        return failed("the offloaded task printed more than offload.max_output_bytes".to_string());
    }
    let Some(parsed) = parsed.filter(|parsed| !parsed.is_error && captured.code == 0) else {
        let errors = result::scrub_errors(&captured.stderr);
        return failed(format!(
            "the offloaded task failed (exit code {}); nothing is shown{}",
            captured.code,
            if errors.is_empty() {
                String::new()
            } else {
                format!(": {errors}")
            }
        ));
    };
    let answer = parsed.result.unwrap_or_default();
    let used = answer.len();
    let caps = result::Caps {
        files: usize::try_from(offload.max_files).unwrap_or(usize::MAX),
        bytes: usize::try_from(offload.max_output_bytes)
            .unwrap_or(usize::MAX)
            .saturating_sub(used),
    };
    let collected = result::collect(&scratch.work, caps);
    let mut boundary = scratch::random_hex(12)?;
    while result::boundary_clashes(&boundary, &answer, &collected) {
        boundary = scratch::random_hex(12)?;
    }
    let stdout = result::frame(&boundary, &answer, &collected);
    let report = Report {
        is_error: false,
        files: (collected.files.len(), collected.skipped, collected.bytes()),
        output: stdout.len(),
        cost,
    };
    Ok((
        Outcome {
            code: 0,
            stdout,
            stderr: None,
        },
        report,
    ))
}

/// `tokendealer offload clean`: remove the finished runs' directories, the
/// ones past their time, or with `all` every one that is not in use.
/// Returns how many were removed.
pub fn clean(world: &World, all: bool) -> Result<usize> {
    let offload = world.config.offload.clone().unwrap_or_default();
    let home = &world.dirs.home;
    let owner = scratch::user_id(home)
        .ok_or_else(|| Error::Policy("offload: the user id cannot be told".to_string()))?;
    let root = scratch::root(&offload.dir, home, world.env);
    let Some(_lock) = scratch::lock_for_clean(&root, owner)? else {
        return Ok(0);
    };
    let keep = Duration::from_secs(u64::from(offload.keep_hours) * 3600);
    scratch::sweep(&root, owner, keep, all)
}

/// What `tokendealer offload markers` found and did: counts only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkerReport {
    /// One line of counts.
    pub summary: String,
    /// Whether the configuration file was written.
    pub written: bool,
}

/// What `tokendealer offload markers` is asked to do.
#[derive(Debug, Clone, Copy)]
pub struct MarkerScan<'a> {
    /// The configuration file.
    pub file: &'a std::path::Path,
    /// Its text, which `config` was read from.
    pub text: &'a str,
    /// The directory whose repositories are read.
    pub scan: &'a std::path::Path,
    /// The profile whose rules select the repositories.
    pub profile: &'a str,
    /// The home directory.
    pub home: &'a std::path::Path,
    /// The time, for the name of the backup.
    pub now: crate::time::Unix,
    /// Whether to write the configuration.
    pub apply: bool,
}

/// `tokendealer offload markers`: read the repositories below `scan` whose
/// remotes the rules give `profile`, collect their host names, project and
/// repository names and the ticket prefixes of their branches, and with
/// `apply` write them into the `[offload]` table of the configuration file.
/// Nothing that was found is returned or printed, only how much. A scan
/// that could not list every directory writes nothing.
pub fn markers(config: &Config, asked: &MarkerScan) -> Result<MarkerReport> {
    let profile = asked.profile;
    if !config.has_profile(profile) {
        return Err(Error::Usage(format!("{profile:?} is not a profile")));
    }
    let rules = dealer::path_rules(config, asked.home);
    let (repos, unreadable) = crate::setup::repositories(asked.scan, asked.home);
    let mut collected = markers::Collected::default();
    let mut matched = 0;
    for (root, remotes) in repos {
        let ruled = crate::profile::by_rule(config, &root, &remotes, &rules);
        if ruled.is_some_and(|ruled| ruled.profile == profile) {
            matched += 1;
            markers::add_repository(&mut collected, &remotes, &markers::branches(&root));
        }
    }
    let offload = config.offload.clone().unwrap_or_default();
    let mut summary = markers::summary(matched, &collected, &offload);
    if unreadable > 0 {
        summary.push_str(&format!(
            "\n{unreadable} directories could not be listed, so the scan is incomplete"
        ));
    }
    if asked.apply && unreadable > 0 {
        // collected_markers is replaced as a whole: an incomplete scan would
        // drop words that the last complete one found.
        return Err(Error::Policy(format!(
            "{summary}\nnothing was written; make those directories readable or scan another \
             directory"
        )));
    }
    if !asked.apply {
        return Ok(MarkerReport {
            summary,
            written: false,
        });
    }
    let edited = markers::apply(asked.text, config, &collected).ok_or_else(|| {
        Error::Config(format!(
            "{}: the [offload] table could not be edited; write hosts, ticket_prefixes and \
             collected_markers on one line each, or remove them",
            asked.file.display()
        ))
    })?;
    let plan = crate::setup::config_plan(asked.file, &edited)?;
    crate::setup::config_write(&plan, asked.now)?;
    Ok(MarkerReport {
        summary,
        written: true,
    })
}

/// What the brief needs to offer the offload to a session: the pot and
/// what it has left in percent. `None` when the session could not use it
/// now: the table is off or absent, the configuration turns it off here,
/// the profile is not in `from`, the session draws from the offload's pot
/// itself, the system is not macOS or Linux, the pot's reading would be
/// refused, or a limit of the day or the lockout is reached.
pub(crate) fn offer<'a>(
    world: &World<'a>,
    profile: &str,
    own: Option<&Pot>,
) -> Option<(&'a str, u8)> {
    let offload = world
        .config
        .offload
        .as_ref()
        .filter(|offload| offload.enabled)?;
    let usable = world.config.settings.offload
        && cfg!(any(target_os = "macos", target_os = "linux"))
        && offload.from.iter().any(|from| from == profile)
        && own.is_none_or(|own| own.id != offload.pot);
    if !usable {
        return None;
    }
    let config: &'a Config = world.config;
    let pot = config.pot(&offload.pot)?;
    let counts = log::counts(&log::entries(world.store).ok()?, world.now);
    gate::check_limits(offload, &counts).ok()?;
    let reading = dealer::stored_reading(world, pot);
    let left =
        gate::check_quota(offload, pot, reading.as_ref(), counts.last_run(), world.now).ok()?;
    Some((pot.id.as_str(), left))
}

/// One finding of [`health`], for `doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Health {
    /// In order.
    Good(String),
    /// Worth saying, not broken.
    Note(String),
    /// To be repaired before an offload can run.
    Bad(String),
}

/// What `doctor` says about the offload: nothing while the table is absent
/// or off. Otherwise whether this system can offload, whether the root of
/// the runs' directories is sound and outside the home directory, whether
/// the client is found, is no script unless named, and knows every flag,
/// and whether the scan has words to look for.
pub(crate) fn health(world: &World) -> Vec<Health> {
    let Some(offload) = world
        .config
        .offload
        .as_ref()
        .filter(|offload| offload.enabled)
    else {
        return Vec::new();
    };
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return vec![Health::Bad(
            "offload: enabled, but this system is not supported; macOS and Linux only".to_string(),
        )];
    }
    let mut found = Vec::new();
    let home = &world.dirs.home;
    let root = scratch::root(&offload.dir, home, world.env);
    let shown = root.display();
    match scratch::user_id(home).map(|owner| scratch::root_fault(&root, owner)) {
        None => found.push(Health::Bad(
            "offload: the user id cannot be told".to_string(),
        )),
        Some(Some(fault)) => found.push(Health::Bad(format!("offload: {shown}: {fault}"))),
        Some(None) if root.starts_with(home) => found.push(Health::Note(format!(
            "offload: the run directories are below the home directory ({shown}); a directory \
             outside it keeps CLAUDE.md files of the home out of reach"
        ))),
        Some(None) => found.push(Health::Good(format!("offload: run directories in {shown}"))),
    }
    let pot = world.config.pot(&offload.pot);
    let program = pot.map(|pot| {
        let environment = |plan: ExecPlan| environment(world, pot, plan);
        program::resolve(&offload.program, home, world.env, world.store, &environment)
    });
    match program {
        Some(Ok(program)) => found.push(Health::Good(format!(
            "offload: claude {} at {} knows every flag the offload needs",
            program.version,
            program.path.display()
        ))),
        Some(Err(error)) => found.push(Health::Bad(error.to_string())),
        None => found.push(Health::Bad("offload: offload.pot is not a pot".to_string())),
    }
    if let Some(forge) = offload
        .hosts
        .iter()
        .find(|host| markers::public_forge(host))
    {
        found.push(Health::Note(format!(
            "offload: offload.hosts holds the public forge {forge}, so every task that names it \
             is refused; the url rule catches its addresses anyway, so it can go"
        )));
    }
    let words = offload.hosts.len()
        + offload.ticket_prefixes.len()
        + offload.markers.len()
        + offload.collected_markers.len();
    if words == 0 {
        found.push(Health::Note(
            "offload: hosts, ticket_prefixes and markers are empty, so the scan cannot catch \
             names; tokendealer offload markers --apply collects them"
                .to_string(),
        ));
    } else {
        found.push(Health::Good(format!(
            "offload: the scan looks for {words} configured words"
        )));
    }
    found
}
