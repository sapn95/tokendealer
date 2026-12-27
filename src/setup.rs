//! `tokendealer setup`: find what is installed, ask, and write the
//! configuration.
//!
//! This module holds the parts that need no terminal and no command line:
//!
//! - `discover` asks every adapter of [`crate::clients`] what is on this
//!   machine, and `remotes` reads the git remotes of a directory the user
//!   names;
//! - `ask` is how a question is put, with a person, with nobody, or with a
//!   script in a test, and `flow` and `pots` are the questions themselves;
//! - `render` writes the answers as commented configuration text and has the
//!   real configuration loader judge it;
//! - `write` puts the text in place without overwriting a configuration
//!   silently, and `mask` keeps the secrets of the one that is there out of
//!   what is shown first.
//!
//! The command in [`crate::cli`] puts them in order, offers the hook install
//! and ends with the `doctor` summary.
//!
//! Nothing here names a client. What is particular to one is asked of its
//! adapter, so a client that is added later is found by implementing
//! [`crate::clients::Client`] alone.

mod answers;
mod ask;
mod discover;
mod flow;
mod mask;
mod pots;
mod remotes;
mod render;
mod write;

pub use answers::{Answers, PotAnswer, ProfileAnswer, SettingsAnswer};
#[cfg(test)]
pub(crate) use ask::Scripted;
pub use ask::{Ask, Defaults, Terminal, confirm};
pub use discover::{
    ClientFinding, Discovery, HomeFinding, Machine, Program, VERSION_TIMEOUT_SECS, discover,
    report, tilde,
};
pub use flow::{DEFAULT_PROFILES, interview};
pub(crate) use remotes::repositories;
pub use remotes::{MAX_GROUPS, RemoteGroup, scan, scan_counting};
pub use render::{check, render};
pub(crate) use write::preview;
pub use write::{Decision, decide, plan, write};
pub(crate) use write::{plan as config_plan, write as config_write};

#[cfg(test)]
mod tests;
