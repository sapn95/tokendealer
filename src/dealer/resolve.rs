//! Which profile a directory or a session has, where the rules meet the disk.

use std::path::{Path, PathBuf};

use super::World;
use crate::clients::ClientKind;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::git;
use crate::paths;
use crate::profile::{self, PathRules, Resolved};
use crate::project::{self, Effective};
use crate::store::Session;

/// A directory from an event, a request or the command line in the one
/// spelling that rules and pins compare: [`crate::paths::resolve_dir`], with
/// a relative directory read from where this process stands.
pub(crate) fn resolved_dir(dir: &Path) -> PathBuf {
    // Without a current directory a relative path stays relative. It then
    // matches no rule and no pin, which is the careful answer.
    let base = std::env::current_dir().unwrap_or_default();
    paths::resolve_dir(dir, &base)
}

/// The `paths` rules of `config` as they are matched on this machine: `~` is
/// `home`, and the literal part of every rule, the components before its
/// first wildcard, is passed through [`crate::paths::resolve_dir`] the way
/// the directory of a session is. So a rule written through a symbolic
/// link, or in another letter case than the disk has, still matches the
/// directory it means; and `~/work/*` matches when the home directory is
/// reached through a link. The volume of each resolved literal part is asked
/// once whether it ignores letter case ([`crate::paths::ignores_case`]), and
/// where it does, the wildcard part of the rule is compared without regard
/// to case as well. This is where the rules meet the disk, once per
/// decision; [`crate::profile`] reads nothing.
pub fn path_rules(config: &Config, home: &Path) -> PathRules {
    // A literal part is only resolved when it is absolute, so the base it
    // would be joined onto is never used.
    let resolve = |dir: &Path| paths::resolve_dir(dir, dir);
    PathRules::new(config, home, cfg!(windows), &resolve, &paths::ignores_case)
}

/// The profile of a session working in `cwd`: the rules first, then the
/// session's pin, then a directory pin, then the default; see
/// [`crate::profile::resolve`]. `cwd` is passed through
/// [`crate::paths::resolve_dir`] first, and the rules are read as
/// [`path_rules`] gives them; the remotes are those of the repository around
/// `cwd`. The session record is looked up when `session` is given. A pins
/// file or a session record that exists but cannot be read is an error; the
/// caller decides what that means.
pub fn session_profile(
    world: &World,
    session: Option<(ClientKind, &str)>,
    cwd: &Path,
) -> Result<Option<Resolved>> {
    let dir = resolved_dir(cwd);
    let effective = effective_in(world, &dir);
    let (profile, _) = profile_in(&world.with_config(&effective.config), session, &dir)?;
    Ok(profile)
}

/// The profile of a session working in the resolved directory `dir`, under
/// `config`, the configuration that already holds there, usually from
/// [`project_for_run_in`]. Nothing is read of the project file again, so the
/// profile and the limits that were taken from `config` cannot come from two
/// readings of the file. Like [`session_profile`], it has no fallback: a pins
/// file or a session record that cannot be read is an error.
pub fn profile_under(
    world: &World,
    config: &Config,
    session: Option<(ClientKind, &str)>,
    dir: &Path,
) -> Result<Option<Resolved>> {
    let (profile, _) = profile_in(&world.with_config(config), session, dir)?;
    Ok(profile)
}

/// The configuration for a session working in the resolved directory `dir`:
/// the one of the world, adjusted by the project file of the tree where there
/// is one that applies; see [`crate::project::effective`]. Every place that
/// reads a setting for a directory goes through this, so that none of them
/// disagrees with the others.
pub fn effective_in<'a>(world: &World<'a>, dir: &Path) -> Effective<'a> {
    project::effective(world.config, dir, &resolved_home(world))
}

/// [`effective_in`] for `run`, which fails closed: a project file that may be
/// read and is not valid is an error, where a hook goes on without it, and so
/// is one of the user's own that cannot be opened ([`project::Found::stops_run`]). A
/// file that is not read for its owner or its mode is no error, it is as if
/// it were not there: a file that cannot be trusted does not get to lower
/// anything.
pub fn project_for_run<'a>(world: &World<'a>, cwd: &Path) -> Result<Effective<'a>> {
    project_for_run_in(world, &resolved_dir(cwd))
}

/// [`project_for_run`] for a directory that is resolved already, so that a
/// caller that needs the same answer twice reads the file once.
pub fn project_for_run_in<'a>(world: &World<'a>, dir: &Path) -> Result<Effective<'a>> {
    let effective = effective_in(world, dir);
    match effective.found.stops_run() {
        Some(message) => Err(Error::Config(message)),
        None => Ok(effective),
    }
}

/// [`session_profile`] for a directory that is resolved already, together
/// with the session record it read on the way. A hook needs both, and this
/// way it reads the record once.
pub(super) fn profile_in(
    world: &World,
    session: Option<(ClientKind, &str)>,
    cwd: &Path,
) -> Result<(Option<Resolved>, Option<Session>)> {
    // Both are read even where a rule will answer: a damaged file is an
    // error the user should hear about, not one that shows up later.
    let pins = world.store.pins()?;
    let record = match session {
        Some((client, id)) => world.store.session(client, id)?,
        None => None,
    };
    let remotes = remotes(world, cwd);
    let rules = path_rules(world.config, &world.dirs.home);
    let profile = profile::resolve(world.config, &pins, record.as_ref(), cwd, &remotes, &rules);
    Ok((profile, record))
}

/// The profile the rules alone give the resolved directory `cwd`: no pin,
/// no default, and so nothing of the state directory.
pub(super) fn ruled(world: &World, cwd: &Path) -> Option<Resolved> {
    let rules = path_rules(world.config, &world.dirs.home);
    profile::by_rule(world.config, cwd, &remotes(world, cwd), &rules)
}

/// The remotes of the repositories around the resolved directory `cwd`, see
/// [`crate::git::remotes`]. The home directory is resolved the way `cwd` was,
/// so that the two compare.
pub(super) fn remotes(world: &World, cwd: &Path) -> Vec<String> {
    git::remotes(cwd, &resolved_home(world))
}

/// Whether a repository around the resolved directory `cwd` has a config
/// file with an include section; see [`crate::git::has_include`].
pub(crate) fn has_include(world: &World, cwd: &Path) -> bool {
    git::has_include(cwd, &resolved_home(world))
}

/// Why a repository around the resolved directory `cwd` is passed over for
/// its owner; see [`crate::git::skipped_for_owner`].
pub(crate) fn skipped_for_owner(world: &World, cwd: &Path) -> Option<git::OwnerSkip> {
    git::skipped_for_owner(cwd, &resolved_home(world))
}

/// The home directory as [`crate::paths::resolve_dir`] spells it.
pub(crate) fn resolved_home(world: &World) -> PathBuf {
    resolved_home_of(&world.dirs.home)
}

/// `home` as [`crate::paths::resolve_dir`] spells it, for a command that has
/// no world.
pub(crate) fn resolved_home_of(home: &Path) -> PathBuf {
    paths::resolve_dir(home, home)
}

/// The profile to show for a session working in `cwd`: what
/// [`session_profile`] gives, and while the state cannot be read, what the
/// rules alone give. This is how a hook decides in that case, see `decide`,
/// so the status line and the hooks name the same profile. Without a rule
/// the answer is `None` and never the default: the state that cannot be read
/// may hold the pin that says otherwise.
pub(crate) fn shown_profile(
    world: &World,
    session: Option<(ClientKind, &str)>,
    cwd: &Path,
) -> Option<Resolved> {
    let dir = resolved_dir(cwd);
    let effective = effective_in(world, &dir);
    let world = world.with_config(&effective.config);
    match profile_in(&world, session, &dir) {
        Ok((profile, _)) => profile,
        Err(_) => ruled(&world, &dir),
    }
}
