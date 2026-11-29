//! What tokendealer decides when a client fires a hook.
//!
//! A hook has milliseconds and must never be the reason a prompt is lost. So
//! the decision about profile and pot is made first, from a handful of small
//! files, and usage is read afterwards and only as far as a notice needs it.
//! Nothing here returns an error: state that cannot be read counts as no
//! profile, usage that cannot be read costs a notice, and a record that
//! cannot be written is given up on.
//!
//! The work is split by what it is about: `session` finds the pot a session
//! draws from, `resolve` its profile, `readings` what the pots have left;
//! `hook` puts those together into an answer, with `unprofiled`,
//! `outside` and `notices` holding the three kinds of notice and `brief`
//! the overview; `overrides` lifts the guard of a session at the user's word; `pins` changes what `resolve` reads; `text` makes the
//! words.

mod brief;
mod handover;
mod hook;
mod notices;
mod outside;
mod overrides;
mod pins;
mod readings;
mod resolve;
mod session;
mod text;
mod unprofiled;

#[cfg(test)]
pub(crate) mod fixtures;
#[cfg(test)]
mod tests;

pub use self::brief::brief;
pub use self::handover::NOT_ON_PATH;
pub use self::hook::handle;
pub use self::pins::{pin_dir, pin_session, require_profile, unpin_dir, unpin_session};
pub use self::readings::readings;
pub use self::resolve::{
    effective_in, path_rules, profile_under, project_for_run, project_for_run_in, session_profile,
};
pub use self::session::{SessionPot, calling_session, session_pot};

pub(crate) use self::notices::with_own;
pub(crate) use self::outside::is_outside;
pub(crate) use self::pins::source_name;
pub(crate) use self::readings::{keep_reading, keep_status_reading, source_ctx, stored_reading};
pub(crate) use self::resolve::{
    has_include, resolved_dir, resolved_home_of, shown_profile, skipped_for_owner,
};
pub(crate) use self::text::pot_ids;
pub(crate) use self::unprofiled::session_flag;

use crate::clients::{Client, ClientKind};
use crate::config::Config;
use crate::paths::{Dirs, Env};
use crate::store::Store;
use crate::time::Unix;

/// Set in the environment of every handed-over task. A hook that sees it
/// stays silent, and `run` refuses to hand over a second time.
pub const DEPTH_ENV: &str = "TOKENDEALER_DEPTH";

/// How old a stored reading may be for a prompt hook to use it unread.
pub const PROMPT_MAX_AGE_SECS: i64 = 60;

/// How many new bytes of client logs a hook reads at most.
pub const HOOK_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// How many given notices a session record remembers.
pub const MAX_NOTIFIED: usize = 50;

/// What every line of context starts with, so that the assistant can tell
/// who is speaking.
const CONTEXT_PREFIX: &str = "[tokendealer] ";

/// What a block starts with, for the same reason.
const BLOCK_PREFIX: &str = "tokendealer: ";

/// The key under which a session record remembers that the brief was given.
const BRIEF_KEY: &str = "brief";

/// What stands where a pot or a time would be named and there is none.
const NONE: &str = "none";

/// What the threshold text says about a window whose reset is not known.
const UNKNOWN_RESET: &str = "an unknown time";

/// How far a share may lie below a threshold and still count as on it. Shares
/// arrive as decimal fractions, and `(1.0 - 0.2) * 100.0` need not be exactly
/// `80.0` in binary.
const ROUNDING: f64 = 1e-9;

/// How the adapter of a client is found. [`crate::clients::client`] in the
/// program; a test hands in its own to stand in for a client.
pub type ClientLookup = fn(ClientKind) -> &'static dyn Client;

/// Everything a decision may look at.
pub struct World<'a> {
    /// The configuration.
    pub config: &'a Config,
    /// The state directory.
    pub store: &'a Store,
    /// Where things are on this machine.
    pub dirs: &'a Dirs,
    /// The environment of this process.
    pub env: Env<'a>,
    /// The adapters. Everything outside [`crate::clients`] reaches a client
    /// through this, never through [`crate::clients::client`] directly.
    pub clients: ClientLookup,
    /// How this program is named in a command shown to the assistant or the
    /// user: `tokendealer` when that is what `PATH` finds, else its full path.
    pub program: &'a str,
    /// How many new bytes of client logs may be read: [`HOOK_MAX_BYTES`] in a
    /// hook, `None` everywhere else.
    pub max_bytes: Option<u64>,
    /// The current time.
    pub now: Unix,
}

impl<'a> World<'a> {
    /// The same world with another configuration: the one that holds for a
    /// directory, see [`crate::project::effective`].
    pub fn with_config<'b>(&'b self, config: &'b Config) -> World<'b>
    where
        'a: 'b,
    {
        World {
            config,
            store: self.store,
            dirs: self.dirs,
            env: self.env,
            clients: self.clients,
            program: self.program,
            max_bytes: self.max_bytes,
            now: self.now,
        }
    }
}

/// Whether a process with the environment `env` runs inside a handed-over
/// task: [`DEPTH_ENV`] is set and not empty. One function, so that the hooks
/// and `run` cannot come to read the variable in two ways.
pub(crate) fn handed_over(env: Env) -> bool {
    env(DEPTH_ENV).is_some_and(|depth| !depth.is_empty())
}
