//! Which profile a directory or a session has, where the rules meet the disk.

use std::path::{Path, PathBuf};

use super::World;
use crate::clients::ClientKind;
use crate::config::Config;
use crate::error::Result;
use crate::git;
use crate::paths;
use crate::profile::{self, PathRules, Resolved};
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
    let (profile, _) = profile_in(world, session, &resolved_dir(cwd))?;
    Ok(profile)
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
fn resolved_home(world: &World) -> PathBuf {
    let home = &world.dirs.home;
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
    match profile_in(world, session, &dir) {
        Ok((profile, _)) => profile,
        Err(_) => ruled(world, &dir),
    }
}
