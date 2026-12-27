//! Reading a project file: what it may say, and nothing else.

use std::fs::File;
use std::path::Path;

use serde::Deserialize;

use crate::clients::RunMode;
use crate::config::{OnMismatch, UnknownProfile, in_file, read_bounded_from, shape_error};
use crate::error::Result;

/// The whole project file. Every key it may have is here, and
/// `deny_unknown_fields` makes any other an error: not `pot`, `profile`
/// tables, `rule`, `texts`, `args`, `env`, `require` or a home directory,
/// none of which a cloned repository may set.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProjectFile {
    /// The profile the tree belongs to. It acts like a pin on the directory
    /// of the file, so a rule of the configuration still beats it.
    #[serde(default)]
    pub(super) profile: Option<String>,
    /// The switches the file adjusts.
    #[serde(default)]
    pub(super) settings: ProjectSettings,
}

/// The settings a project may adjust, each only when it is written.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProjectSettings {
    /// See `settings.on_mismatch`.
    pub(super) on_mismatch: Option<OnMismatch>,
    /// See `settings.unknown_profile`.
    pub(super) unknown_profile: Option<UnknownProfile>,
    /// See `settings.brief`.
    pub(super) brief: Option<bool>,
    /// See `settings.warn_at`.
    pub(super) warn_at: Option<Vec<u8>>,
    /// See `settings.handover_tools`.
    pub(super) handover_tools: Option<Vec<String>>,
    /// See `settings.max_mode`; never above the configuration's own.
    pub(super) max_mode: Option<RunMode>,
    /// See `settings.offload`; only `false`.
    pub(super) offload: Option<bool>,
}

/// Read the project file `handle`, which is open on `file`: at most 1 MiB,
/// UTF-8, and nothing but the keys of [`ProjectFile`]. It is read from the
/// handle that was checked, never from the path again. An error names the file
/// and, for a key or a value that is not allowed, the line; it never repeats
/// what the file says.
pub(super) fn read(handle: File, file: &Path) -> Result<ProjectFile> {
    let text = read_bounded_from(handle, file)?;
    toml::from_str(&text).map_err(|error| in_file(file, shape_error(&text, &error)))
}
