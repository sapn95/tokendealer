//! The typed records of the store: pins, session records and readings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Store;
use super::files::{load, save};
use super::keys::{reading_key, session_key};
use crate::clients::ClientKind;
use crate::error::Result;
use crate::quota::Reading;
use crate::time::Unix;

/// The file that holds the directory pins.
pub const PINS: &str = "pins.json";

/// The log of overrides: one line when a user lifts the mismatch guard of a
/// session, and one for each tool call that goes through because of it. See
/// [`crate::dealer::handle`].
pub const OVERRIDES_LOG: &str = "overrides.log";

/// Days after which a session record nobody touched is removed: by the next
/// session start of its client, see [`crate::dealer::handle`]. A record is
/// touched by every prompt of its session. With the record goes what it
/// holds, the session's pin included.
pub const SESSION_TTL_DAYS: i64 = 7;

/// Profiles pinned to directories by the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pins {
    /// Normalized directory (see [`crate::paths::normalize`]) to profile name.
    #[serde(default)]
    pub dirs: BTreeMap<String, String>,
}

/// What is remembered about one client session. Nothing about its prompts is
/// kept, not even how many there were.
///
/// A field in a record that this build does not know is skipped on reading
/// and gone after the next update.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// The profile the user pinned to this session, if any.
    #[serde(default)]
    pub pinned_profile: Option<String>,
    /// The pot the session was last seen drawing from.
    #[serde(default)]
    pub pot: Option<String>,
    /// The directory it was last seen in.
    #[serde(default)]
    pub cwd: Option<String>,
    /// When it was last seen.
    #[serde(default)]
    pub last_seen: Unix,
    /// Notices already given, so that each is given once.
    #[serde(default)]
    pub notified: Vec<String>,
    /// When the user lifted the mismatch guard of this session with one of
    /// `settings.override_words`. It holds for as long as the record does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_since: Option<Unix>,
    /// The tool calls of this session that were put to the user under
    /// `settings.override_by_asking`, by the client's id for each, newest
    /// last. When one of them runs, the user said yes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub override_asked_for: Vec<String>,
}

impl Store {
    /// The last reading stored for a pot. One that cannot be read counts as
    /// none: the next look at the client's files brings it back.
    pub fn reading(&self, pot_id: &str) -> Result<Option<Reading>> {
        self.read(&reading_key(pot_id))
    }

    /// Store a reading for its pot.
    pub fn put_reading(&self, reading: &Reading) -> Result<()> {
        self.write(&reading_key(&reading.pot), reading)
    }

    /// Store the reading `merge` makes of the one stored for `pot_id`, which
    /// is `None` where there is none or it cannot be read, and return it.
    /// The read and the write happen under the lock, so that two processes
    /// that merge at the same moment cannot lose each other's reading. The
    /// lock is waited for as in [`Store::update_strict`].
    pub fn merge_reading(
        &self,
        pot_id: &str,
        merge: impl FnOnce(Option<Reading>) -> Reading,
    ) -> Result<Reading> {
        let path = self.path(&reading_key(pot_id))?;
        let _lock = self.lock()?;
        let merged = merge(load(&path).ok().flatten());
        save(&path, &merged)?;
        Ok(merged)
    }

    /// The directory pins; none when there is no pins file. A pins file that
    /// is there but cannot be read is an error and never "no pins".
    pub fn pins(&self) -> Result<Pins> {
        Ok(self.read_strict(PINS)?.unwrap_or_default())
    }

    /// Change the directory pins under the lock; see [`Store::update_strict`].
    pub fn update_pins<R>(&self, change: impl FnOnce(&mut Pins) -> R) -> Result<R> {
        self.update_strict(PINS, change)
    }

    /// The record of one session of `client`, or `None` when it has none. A
    /// record that is there but cannot be read is an error: it may hold the
    /// profile the user pinned to the session.
    pub fn session(&self, client: ClientKind, session_id: &str) -> Result<Option<Session>> {
        self.read_strict(&session_key(client, session_id))
    }

    /// Change the record of one session of `client` under the lock, starting
    /// from an empty record when it has none; see [`Store::update_strict`].
    pub fn update_session<R>(
        &self,
        client: ClientKind,
        session_id: &str,
        change: impl FnOnce(&mut Session) -> R,
    ) -> Result<R> {
        self.update_strict(&session_key(client, session_id), change)
    }
}
