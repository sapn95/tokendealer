//! Pinning a profile to a directory or a session, and taking the pin back.

use std::collections::BTreeMap;
use std::path::Path;

use super::World;
use super::resolve::{resolved_dir, ruled};
use super::text::profile_names;
use crate::clients::ClientKind;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::paths;
use crate::profile::Source;

/// Pin `profile` to a directory. The profile must exist. The directory is
/// passed through [`crate::paths::resolve_dir`] and stored in
/// [`crate::paths::normalize`]d form. When a rule already gives the directory
/// another profile the pin is refused with [`crate::Error::Policy`] naming the
/// rule: a pin only answers where no rule does.
pub fn pin_dir(world: &World, dir: &Path, profile: &str) -> Result<()> {
    require_profile(world.config, profile)?;
    let dir = resolved_dir(dir);
    refuse_against_rule(world, &dir, profile)?;
    let key = paths::normalize(&dir);
    world.store.update_pins(|pins| {
        remove_pins_on(&mut pins.dirs, &key);
        pins.dirs.insert(key, profile.to_string());
    })
}

/// Remove the pin of a directory. Returns whether there was one.
pub fn unpin_dir(world: &World, dir: &Path) -> Result<bool> {
    let key = paths::normalize(&resolved_dir(dir));
    world
        .store
        .update_pins(|pins| remove_pins_on(&mut pins.dirs, &key))
}

/// Remove every pin on the directory `key`, whatever its spelling, and say
/// whether there was one. On Windows one directory has more than one
/// spelling, and an older pin in another one would otherwise stay and answer
/// as well.
fn remove_pins_on(dirs: &mut BTreeMap<String, String>, key: &str) -> bool {
    let before = dirs.len();
    dirs.retain(|pinned, _| !paths::same_dir(pinned, key, cfg!(windows)));
    dirs.len() < before
}

/// Pin `profile` to a client session. The profile must exist. When the
/// directory in the session's record already has another profile by a rule,
/// the pin is refused with [`crate::Error::Policy`] naming the rule.
pub fn pin_session(
    world: &World,
    client: ClientKind,
    session_id: &str,
    profile: &str,
) -> Result<()> {
    require_profile(world.config, profile)?;
    let record = world.store.session(client, session_id)?;
    if let Some(cwd) = record.and_then(|record| record.cwd) {
        refuse_against_rule(world, &resolved_dir(Path::new(&cwd)), profile)?;
    }
    world.store.update_session(client, session_id, |record| {
        record.pinned_profile = Some(profile.to_string());
    })
}

/// Take the pin of a client session back. Returns whether there was one.
///
/// Only the pin goes. The record stays with what else it holds: the pot the
/// session was seen on, its directory, and the notices already given, which
/// must not be given a second time. A session without a record, or with one
/// that holds no pin, is left as it is; no record is made to say "no pin".
pub fn unpin_session(world: &World, client: ClientKind, session_id: &str) -> Result<bool> {
    let record = world.store.session(client, session_id)?;
    if record.is_none_or(|record| record.pinned_profile.is_none()) {
        return Ok(false);
    }
    world.store.update_session(client, session_id, |record| {
        record.pinned_profile.take().is_some()
    })
}

/// Refuse a pin of `profile` where a rule gives the resolved directory `dir`
/// another profile. Such a pin would never be looked at, and whoever set it
/// would believe it had moved the directory.
fn refuse_against_rule(world: &World, dir: &Path, profile: &str) -> Result<()> {
    match ruled(world, dir) {
        Some(rule) if rule.profile != profile => Err(Error::Policy(format!(
            "{} gives {} the profile {}, and a pin only answers where no rule does; \
             change the rule in the configuration if the directory belongs elsewhere",
            source_name(&rule.source),
            paths::normalize(dir),
            rule.profile
        ))),
        _ => Ok(()),
    }
}

/// Where a profile comes from, for an error message. Unlike
/// [`Resolved::because`](crate::profile::Resolved::because) it names the rule and not the remote the rule
/// matched: a remote is read from a repository, and what is read from a file
/// stays out of error messages.
pub(crate) fn source_name(source: &Source) -> String {
    match source {
        Source::Remote { pattern, .. } => format!("the remotes rule {pattern:?}"),
        Source::Path { pattern } => format!("the paths rule {pattern:?}"),
        Source::SessionPin => "the pin of the session".to_string(),
        Source::DirPin(_) => "a pin on the directory".to_string(),
        Source::Project(_) => "the project file".to_string(),
        Source::Default => "settings.default_profile".to_string(),
    }
}

/// Check that `config` names `profile`; [`crate::Error::Usage`] with the list
/// of profiles otherwise.
pub fn require_profile(config: &Config, profile: &str) -> Result<()> {
    if config.has_profile(profile) {
        return Ok(());
    }
    Err(Error::Usage(format!(
        "{profile:?} is not a profile; the configured profiles are: {}",
        profile_names(config)
    )))
}
