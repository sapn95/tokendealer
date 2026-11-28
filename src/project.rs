//! The project file: a `.tokendealer.toml` that overrides a few settings for
//! the sessions of one directory tree.
//!
//! A cloned repository is untrusted input, so this file can say very little.
//! It may name the profile of its tree and tighten a few switches; it can
//! define no pot, no profile, no rule, no text and no environment variable.
//! ADR 0008 (`docs/adr/0008-project-files-may-tighten-and-never-widen.md`) has
//! the reasons. The split by what each part does:
//!
//! - `find` walks up from a directory to the nearest file, and decides
//!   whether the file may be read at all (its owner, its permissions);
//! - `file` reads the file strictly, so that a key it does not allow is an
//!   error that names the file and the line;
//! - `apply` merges what the file says into a copy of the configuration:
//!   [`effective`] is the one function every command and hook goes through,
//!   so that they all agree on the settings of a directory.

mod apply;
mod file;
mod find;

pub use apply::{Effective, Found, effective};
pub use find::{FILE_NAME, Untrusted};

/// A commented project file to start from, written by `tokendealer config
/// init --project`.
pub const EXAMPLE: &str = include_str!("../examples/project.toml");

#[cfg(test)]
mod tests;
