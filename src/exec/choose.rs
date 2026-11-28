//! Where a task goes: the checks of [`choose`], one per rule of the hand-over.

use std::path::PathBuf;

use crate::clients::{ClientKind, RunMode};
use crate::config::{Config, Pot};
use crate::dealer::{self, World};
use crate::error::{Error, Result};
use crate::process;
use crate::profile::Resolved;

use super::handover::handover_pot;
use super::require::check_require;
use super::{Chosen, ProgramFinder, RunRequest, refuse};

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
pub(super) fn choose_with<'a>(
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
    // The project file of the task's tree may have lowered the mode. One that
    // cannot be read stops the task: `run` fails closed.
    // It is read once: the same result gives the limit and the profile.
    let dir = dealer::resolved_dir(&request.cwd);
    let project = dealer::project_for_run_in(world, &dir)?;
    check_mode(&project.config, request.mode)?;
    let task = Look {
        dir: &dir,
        config: &project.config,
    };
    let profile = task_profile(world, request, &task)?;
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

/// A directory, resolved, and the configuration that holds there, as `run`
/// read it once.
struct Look<'a> {
    dir: &'a std::path::Path,
    config: &'a Config,
}

/// Step 2 of [`choose`]: a task may not ask for more than the configuration
/// allows any task, and the same holds for the configuration of the directory
/// of the session that asks, see [`caller_profile`].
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
    mode.as_str()
}

/// Step 3 of [`choose`]: the profile a task runs under.
fn task_profile(world: &World, request: &RunRequest, task: &Look) -> Result<String> {
    if let Some(named) = &request.profile {
        dealer::require_profile(world.config, named)?;
    }
    let here = certain(dealer::profile_under(world, task.config, None, task.dir))?;
    let caller = dealer::calling_session(world);
    let found = match &caller {
        Some((client, id)) => Some(caller_profile(
            world,
            (*client, id),
            request,
            task,
            here.as_ref(),
        )?),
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
///
/// The configuration of the session's own directory limits the task as well:
/// its `max_mode` and the task directory's, whichever is lower, bound the
/// mode, so a task cannot be handed to a tree with a wider limit than the
/// session's own tree has.
///
/// The record's directory may be stale: it is not updated on tool events, and
/// a failed update is ignored. It is therefore never the only limit.
/// The directory `run` is started in is the task's directory, and for a shell
/// call of a session that is the session's current directory. Its limit is
/// checked first, in [`choose_with`], so the lowest limit of the two holds
/// and a stale record cannot lift one.
fn caller_profile(
    world: &World,
    (client, id): (ClientKind, &str),
    request: &RunRequest,
    task: &Look,
    here: Option<&Resolved>,
) -> Result<Resolved> {
    let record = certain(world.store.session(client, id))?;
    let seen_in = record.and_then(|record| record.cwd).map(PathBuf::from);
    let dir = dealer::resolved_dir(seen_in.as_deref().unwrap_or(&request.cwd));
    // The directory of the session gets the strict look of `run` too: a project
    // file there that is broken or cannot be read stops the task, as it does
    // in the directory of the task itself. Where it is the same directory, the
    // reading of the task's directory is used.
    let own;
    let config: &Config = if dir == task.dir {
        task.config
    } else {
        own = dealer::project_for_run_in(world, &dir)?;
        check_mode(&own.config, request.mode)?;
        &own.config
    };
    let Some(profile) = certain(dealer::profile_under(
        world,
        config,
        Some((client, id)),
        &dir,
    ))?
    else {
        return refuse(format!(
            "this {client} session has no profile, so it gets no task; set one with: \
             {} profile set <name> --client {client} {}",
            world.program,
            dealer::session_flag(id)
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
pub(super) fn unknown_pot(config: &Config, id: &str) -> Error {
    let all: Vec<&Pot> = config.pots.iter().collect();
    Error::Usage(format!(
        "{id:?} is not a pot; the configured pots are: {}",
        dealer::pot_ids(&all)
    ))
}
