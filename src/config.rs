//! The configuration file: profiles, pots and settings.
//!
//! Everything a person may want to change lives here rather than in code. The
//! file is read strictly: an unknown key is an error, because a misspelt rule
//! that is silently ignored is a rule that does not protect anything.

use std::path::Path;

use crate::error::Result;

pub(crate) use self::offload_check::{MAX_MARKERS, valid_marker, valid_prefix};
pub(crate) use self::read::{in_file, read_bounded, read_bounded_from};
pub(crate) use self::shape::shape_error;

mod budget;
mod check;
mod defaults;
mod offload_check;
mod pot_check;
mod read;
mod schema;
mod shape;
mod texts;

pub use budget::Budget;
pub(crate) use budget::{MAX_MODEL_CHARS, is_model_name};
pub use defaults::{DEFAULT_ENV_CLEAR, DEFAULT_HANDOVER_TOOLS, DEFAULT_TEMPLATE};
pub use schema::{
    Config, Cost, Limit, Offload, OnMismatch, Pot, Profile, ProjectScope, Require, Settings, Unit,
    UnknownProfile,
};
pub use texts::{
    TEXT_ACCESS_FULL, TEXT_ACCESS_READ, TEXT_ACCESS_WRITE, TEXT_ASK, TEXT_BLOCK, TEXT_BLOCK_NOTICE,
    TEXT_HANDOVER, TEXT_HANDOVER_BLOCK, TEXT_MISMATCH, TEXT_OFFLOAD, TEXT_OFFLOAD_REFUSED,
    TEXT_OVERRIDE, TEXT_OVERRIDE_ASK, TEXT_THRESHOLD, TEXT_UNKNOWN_POT, Texts, fill,
};

/// A commented configuration to start from, written by `tokendealer config
/// init` and printed by `tokendealer config example`.
pub const EXAMPLE: &str = include_str!("../examples/config.toml");

/// The only configuration version this build reads.
pub const VERSION: u32 = 1;

impl Config {
    /// Read and check the configuration file. A missing file is
    /// [`crate::Error::Config`] that names `tokendealer config init`, which
    /// writes one, and `tokendealer config example`.
    pub fn load(file: &Path) -> Result<Config> {
        let text = read_bounded(file)?;
        Self::parse(&text).map_err(|error| in_file(file, error))
    }

    /// Parse and check configuration text.
    ///
    /// Beyond the shape that serde enforces, these hold afterwards:
    /// - `version` is [`VERSION`];
    /// - profile names and pot ids are unique and made of `a-z`, `0-9` and
    ///   `-`, one to 32 characters, starting with a letter or digit;
    /// - every pot lists at least one profile and every listed profile exists;
    /// - `default_profile`, when set, exists;
    /// - every `handover_tools` entry is one word of 1 to 128 characters;
    /// - `reserve_percent` is at most 90, each `warn_at` is 1 to 99, and
    ///   `warn_at` is sorted and without duplicates after parsing;
    /// - a `limit.amount` is finite and greater than zero;
    /// - `run_timeout_secs` is at least 1;
    /// - `template` contains `{task}`, and it and every text under `texts`
    ///   use no placeholder but their own (see [`Texts`] and [`fill`]);
    /// - variable names in `when_env` and `env` are non-empty and contain
    ///   neither `=` nor a NUL; every entry of `settings.env_clear` and of a
    ///   pot's `env_pass` is such a name, or a non-empty prefix of one
    ///   followed by a single `*`;
    /// - no name in a pot's `when_env`, `env` or `env_pass` starts with
    ///   `TOKENDEALER_`, in whatever case, and no `env_pass` prefix covers
    ///   such a name, as `TOKEN*` would;
    /// - a pot's `env` sets no variable that its `when_env` wants unset;
    /// - a `claude-code` pot has no `limit`, and the `limit.unit` of a `kiro`
    ///   pot is credits;
    /// - no two pots of one client have the same `home`, as written, and the
    ///   same `when_env`; for `kiro`, whose client cannot be pointed at a
    ///   directory, no two pots have the same `when_env`;
    /// - with more than one profile, every `copilot` pot has a `require` entry.
    ///
    /// Every violation is reported with the name of the offending entry. Text
    /// that does not have the shape of a configuration is reported with its
    /// line and the kind of thing that was expected, and never with a value
    /// from the file; see the `shape` module.
    pub fn parse(text: &str) -> Result<Config> {
        let mut config: Config = toml::from_str(text).map_err(|error| shape_error(text, &error))?;
        config.check()?;
        config.settings.warn_at.sort_unstable();
        config.settings.warn_at.dedup();
        Ok(config)
    }

    /// The pot with this id.
    pub fn pot(&self, id: &str) -> Option<&Pot> {
        self.pots.iter().find(|pot| pot.id == id)
    }

    /// Whether a profile of this name is configured.
    pub fn has_profile(&self, name: &str) -> bool {
        self.profiles.iter().any(|profile| profile.name == name)
    }

    /// The pots a profile may use, in file order.
    pub fn pots_for(&self, profile: &str) -> Vec<&Pot> {
        self.pots.iter().filter(|pot| pot.allows(profile)).collect()
    }
}

#[cfg(test)]
mod tests;
