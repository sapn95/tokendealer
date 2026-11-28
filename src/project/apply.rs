//! Merging a project file into the configuration, for one directory.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use super::file::{self, ProjectSettings};
use super::find::{self, Untrusted};
use crate::clients::RunMode;
use crate::config::{Config, ProjectScope, in_file};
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
    if let Err(why) = find::trust(&file, home) {
        return unchanged(Found::Ignored { file, why });
    }
    match adjusted(config, &file) {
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

/// A copy of `config` with what the project file `file` says, and a line for
/// each key it sets.
fn adjusted(config: &Config, file: &Path) -> Result<(Config, Vec<String>)> {
    let parsed = file::read(file)?;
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
        "{}: profile {name:?} is not a profile of the configuration; a project file only \
         names one of those",
        file.display()
    )))
}

/// Put the settings a project file writes into `config`, and say what was
/// set. `max_mode` may only go down.
fn set_settings(config: &mut Config, wanted: &ProjectSettings, file: &Path) -> Result<Vec<String>> {
    let settings = &mut config.settings;
    let mut changes = Vec::new();
    if let Some(mode) = wanted.on_mismatch {
        settings.on_mismatch = mode;
        changes.push(format!("on_mismatch = {}", mode.as_str()));
    }
    if let Some(mode) = wanted.unknown_profile {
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
    Ok(changes)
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
