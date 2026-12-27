//! Merging a project file into the configuration, for one directory.

use std::borrow::Cow;
use std::fs::File;
use std::path::{Path, PathBuf};

use super::file::{self, ProjectSettings};
use super::find::{self, Untrusted};
use crate::clients::RunMode;
use crate::config::{Config, OnMismatch, ProjectScope, UnknownProfile, in_file};
use crate::error::{Error, Result};
use crate::paths;

/// What looking for a project file found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// No project file above the directory.
    Nothing,
    /// There is one, and it is not read; see [`Untrusted`].
    Ignored {
        /// The file.
        file: PathBuf,
        /// Why it is not read.
        why: Untrusted,
    },
    /// There is one, it may be read, and it is not valid: it allows a key it
    /// does not allow, or names what the configuration does not have, or
    /// widens a setting. Nothing of it applies.
    Broken {
        /// The file.
        file: PathBuf,
        /// What is wrong with it, as the usual configuration error says it:
        /// the file, the line and the kind of problem, never a value.
        message: String,
    },
    /// The file applies.
    Applied {
        /// The file.
        file: PathBuf,
        /// What it sets, one entry per key, as `on_mismatch = handover`.
        changes: Vec<String>,
    },
}

impl Found {
    /// What stops `run`, which fails closed, or `None` when it may go on.
    ///
    /// - A file that may be read and is not valid stops it. The message is
    ///   the usual configuration error, with the file and the line.
    /// - A file of the user's own that cannot be opened stops it too: the
    ///   file may lower `max_mode`, and treating it as absent would widen it.
    ///   So does a directory on the way that cannot be searched, and a system
    ///   where project files cannot be read safely ([`Untrusted::stops_run`]).
    /// - A file of another user, or one that others may write to, does not.
    ///   It is not the user's to ask for anything, so it is as if it were not
    ///   there, in the hooks and in `run` alike.
    #[must_use]
    pub fn stops_run(&self) -> Option<String> {
        match self {
            Self::Broken { message, .. } => Some(message.clone()),
            Self::Ignored { file, why } if why.stops_run() => Some(format!(
                "{}: {why}; run does not go on without it, because it may lower max_mode",
                file.display()
            )),
            _ => None,
        }
    }
}

/// The configuration as it holds for one directory, and how it came to be.
#[derive(Debug)]
pub struct Effective<'a> {
    /// The configuration itself when no project file applies, else a copy
    /// that the file adjusted.
    pub config: Cow<'a, Config>,
    /// What the look for a file found.
    pub found: Found,
}

/// The configuration for a session that works in `dir`: `config` as it is,
/// or, where a project file applies, a copy with that file's settings and
/// profile. This is the one function that says what the settings of a
/// directory are, so that a hook, `status`, the status line, `run` and
/// `profile` cannot come to disagree.
///
/// `dir` is a directory in the spelling [`crate::paths::resolve_dir`] gives,
/// and `home` the home directory in the same spelling. The nearest
/// `.tokendealer.toml` at or above `dir`, below the home directory, is the
/// file; one that is not owned by the owner of the home directory, or that
/// group or others can write to, is not read ([`Found::Ignored`]); one that
/// is not valid applies not at all ([`Found::Broken`]). Nothing here fails:
/// a hook has to go on without a file it cannot use, and `run` and the
/// commands that report look at [`Effective::found`] for the reason.
pub fn effective<'a>(config: &'a Config, dir: &Path, home: &Path) -> Effective<'a> {
    let unchanged = |found| Effective {
        config: Cow::Borrowed(config),
        found,
    };
    let Some(file) = find::nearest(dir, home) else {
        return unchanged(Found::Nothing);
    };
    let handle = match find::open_trusted(&file, home) {
        Ok(handle) => handle,
        Err(why) => return unchanged(Found::Ignored { file, why }),
    };
    match adjusted(config, &file, handle) {
        Ok((config, changes)) => Effective {
            config: Cow::Owned(config),
            found: Found::Applied { file, changes },
        },
        Err(error) => unchanged(Found::Broken {
            file,
            message: match error {
                Error::Config(text) => text,
                other => other.to_string(),
            },
        }),
    }
}

/// A copy of `config` with what the project file `file` says, read from the
/// `handle` that was checked, and a line for each key it sets.
fn adjusted(config: &Config, file: &Path, handle: File) -> Result<(Config, Vec<String>)> {
    let parsed = file::read(handle, file)?;
    let mut adjusted = config.clone();
    let mut changes = Vec::new();
    if let Some(name) = &parsed.profile {
        check_profile(config, file, name)?;
        changes.push(format!("profile = {name}"));
    }
    let root = file.parent().map(paths::normalize).unwrap_or_default();
    adjusted.project = Some(ProjectScope {
        file: file.display().to_string(),
        dir: root,
        profile: parsed.profile.clone(),
        max_mode: parsed.settings.max_mode,
    });
    changes.extend(set_settings(&mut adjusted, &parsed.settings, file)?);
    adjusted
        .settings
        .check()
        .map_err(|error| in_file(file, error))?;
    Ok((adjusted, changes))
}

/// Refuse a profile the configuration does not have: a project file cannot
/// make one up, and a typo should not pass for an unprofiled tree.
fn check_profile(config: &Config, file: &Path, name: &str) -> Result<()> {
    if config.has_profile(name) {
        return Ok(());
    }
    Err(Error::Config(format!(
        "{}: profile is not a profile of the configuration; a project file only names one of \
         those",
        file.display()
    )))
}

/// Put the settings a project file writes into `config`, and say what was
/// set. A project file sits in a tree that may have been cloned from anyone,
/// so it may only tighten a guard, never loosen one: `on_mismatch`,
/// `unknown_profile` and `max_mode` may only go up in strictness or down in
/// reach, `handover_tools` may only drop tools, and `offload` may only be
/// turned off.
fn set_settings(config: &mut Config, wanted: &ProjectSettings, file: &Path) -> Result<Vec<String>> {
    let settings = &mut config.settings;
    let mut changes = Vec::new();
    if let Some(mode) = wanted.on_mismatch {
        if mismatch_rank(mode) < mismatch_rank(settings.on_mismatch) {
            return Err(loosens(
                file,
                "on_mismatch",
                settings.on_mismatch.as_str(),
                mode.as_str(),
            ));
        }
        settings.on_mismatch = mode;
        changes.push(format!("on_mismatch = {}", mode.as_str()));
    }
    if let Some(mode) = wanted.unknown_profile {
        if unknown_rank(mode) < unknown_rank(settings.unknown_profile) {
            return Err(loosens(
                file,
                "unknown_profile",
                settings.unknown_profile.as_str(),
                mode.as_str(),
            ));
        }
        settings.unknown_profile = mode;
        changes.push(format!("unknown_profile = {}", mode.as_str()));
    }
    if let Some(brief) = wanted.brief {
        settings.brief = brief;
        changes.push(format!("brief = {brief}"));
    }
    if let Some(warn_at) = &wanted.warn_at {
        settings.warn_at.clone_from(warn_at);
        settings.warn_at.sort_unstable();
        settings.warn_at.dedup();
        changes.push(format!("warn_at = {:?}", settings.warn_at));
    }
    if let Some(tools) = &wanted.handover_tools {
        if tools
            .iter()
            .any(|tool| !settings.handover_tools.contains(tool))
        {
            return Err(Error::Config(format!(
                "{}: settings.handover_tools names a tool the configuration does not allow; a \
                 project file may only leave tools out",
                file.display()
            )));
        }
        settings.handover_tools.clone_from(tools);
        changes.push(format!("handover_tools = {}", tools.join(", ")));
    }
    if let Some(mode) = wanted.max_mode {
        if mode > settings.max_mode {
            return Err(widens(file, settings.max_mode, mode));
        }
        settings.max_mode = mode;
        changes.push(format!("max_mode = {}", mode.as_str()));
    }
    if let Some(offload) = wanted.offload {
        if offload && !settings.offload {
            return Err(loosens(file, "offload", "false", "true"));
        }
        settings.offload = settings.offload && offload;
        changes.push(format!("offload = {}", settings.offload));
    }
    Ok(changes)
}

/// How firmly each `on_mismatch` mode keeps a session to its profile.
fn mismatch_rank(mode: OnMismatch) -> u8 {
    match mode {
        OnMismatch::Ignore => 0,
        OnMismatch::Warn => 1,
        OnMismatch::Handover => 2,
        OnMismatch::Block => 3,
    }
}

/// How firmly each `unknown_profile` mode asks for a profile.
fn unknown_rank(mode: UnknownProfile) -> u8 {
    match mode {
        UnknownProfile::Ignore => 0,
        UnknownProfile::Ask => 1,
        UnknownProfile::Block => 2,
    }
}

/// The refusal for a project setting that is weaker than the configuration's.
fn loosens(file: &Path, key: &str, global: &str, asked: &str) -> Error {
    Error::Config(format!(
        "{}: settings.{key} is {asked}, which is weaker than the {global} of the configuration; \
         a project file may only make it stricter",
        file.display()
    ))
}

/// The refusal for a `max_mode` above the configuration's own.
fn widens(file: &Path, global: RunMode, asked: RunMode) -> Error {
    Error::Config(format!(
        "{}: settings.max_mode is {}, which is above the {} of the configuration; a project \
         file may only lower it",
        file.display(),
        asked.as_str(),
        global.as_str()
    ))
}
