//! Which pot a session draws from, and which session is calling.

use std::cmp::Reverse;
use std::path::Path;

use super::World;
use crate::clients::ClientKind;
use crate::config::{Config, Pot};
use crate::paths;

/// The pot a session draws from, as far as its environment tells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SessionPot<'a> {
    /// This pot.
    Known(&'a Pot),
    /// The client has pots, but none fits this session: an account or a
    /// backend the configuration does not know.
    Unidentified,
    /// No pot is configured for the client at all.
    NoPots,
}

impl<'a> SessionPot<'a> {
    /// The pot, when it is known.
    pub fn pot(self) -> Option<&'a Pot> {
        match self {
            Self::Known(pot) => Some(pot),
            Self::Unidentified | Self::NoPots => None,
        }
    }
}

/// The pot a session of `client` draws from, judged by the environment its
/// hooks run in.
///
/// A pot qualifies when it belongs to `client`, the adapter's
/// [`crate::clients::Client::owns_session`] agrees, and every `when_env` entry
/// holds: an empty value means the variable is unset or empty; a value that
/// starts with `~` or is an absolute path is compared as a directory, in
/// [`crate::paths::normalize`]d form after `~` expansion, and without regard
/// to case on Windows; any other value must be equal. Among several, the one
/// with the most `when_env` entries wins, then file order.
pub fn session_pot<'a>(world: &World<'a>, client: ClientKind) -> SessionPot<'a> {
    let config: &'a Config = world.config;
    let mut pots = config
        .pots
        .iter()
        .filter(|pot| pot.client == client)
        .peekable();
    if pots.peek().is_none() {
        return SessionPot::NoPots;
    }
    let adapter = (world.clients)(client);
    let fitting = pots.filter(|pot| {
        adapter.owns_session(pot, world.env, &world.dirs.home) && when_env_holds(world, pot)
    });
    // `min_by_key` keeps the first of several equal elements, which is the
    // file order the tie rule asks for.
    match fitting.min_by_key(|pot| Reverse(pot.when_env.len())) {
        Some(pot) => SessionPot::Known(pot),
        None => SessionPot::Unidentified,
    }
}

/// Whether every `when_env` entry of `pot` holds in the environment of this
/// process, which is the environment of the session whose hook this is.
fn when_env_holds(world: &World, pot: &Pot) -> bool {
    pot.when_env.iter().all(|(name, expected)| {
        let actual = (world.env)(name).unwrap_or_default();
        env_holds(expected, &actual, &world.dirs.home, cfg!(windows))
    })
}

/// Whether a variable with the value `actual`, empty when it is unset, is
/// what a `when_env` entry expects; see [`session_pot`]. The platform is
/// passed in so that a test on any system can check both sides.
pub(super) fn env_holds(expected: &str, actual: &str, home: &Path, windows: bool) -> bool {
    if expected.is_empty() {
        return actual.is_empty();
    }
    if !names_dir(expected, windows) {
        return expected == actual;
    }
    // Only the expected value is expanded: it stands in our file, where `~`
    // means the home directory. A client would take a `~` in its own
    // variable for a directory of that name.
    let expected = paths::expand_tilde_on(expected, home, windows);
    let expected = paths::normalize_on(&expected, windows);
    let actual = paths::normalize_on(Path::new(actual), windows);
    paths::same_dir(&expected, &actual, windows)
}

/// Whether a `when_env` value names a directory: it starts with `~` or is an
/// absolute path. What is absolute depends on the platform: a slash at the
/// start everywhere, and on Windows also what [`crate::paths::is_absolute`]
/// takes for absolute there, a drive with a root (`C:\x`, `C:/x`) or two
/// separators (`\\server\share`).
fn names_dir(value: &str, windows: bool) -> bool {
    value.starts_with(['~', '/']) || paths::is_absolute(value, windows)
}

/// The client session this very process was started from, if any: the first
/// client, in [`ClientKind::ALL`] order, whose
/// [`crate::clients::Client::session_env`] variable is set and not empty.
pub fn calling_session(world: &World) -> Option<(ClientKind, String)> {
    ClientKind::ALL.into_iter().find_map(|kind| {
        let name = (world.clients)(kind).session_env()?;
        let id = (world.env)(name).filter(|id| !id.is_empty())?;
        Some((kind, id))
    })
}
