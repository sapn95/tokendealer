//! Bringing the cache up to date with the event logs on disk.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use super::lines::MAX_LINE_BYTES;
use super::state::{Cache, LogState, Used};
use crate::clients::logs::{Budget, follows_a_newline, modified_secs};
use crate::error::{Error, Result};
use crate::time::{self, Unix};

/// The event log inside a session's directory.
pub(super) const EVENT_LOG: &str = "events.jsonl";

/// Bring the cache up to date with the event logs below `session_state`:
/// `<session>/events.jsonl`, one level deep. Returns the new cache and
/// whether every log was read to its end; `false` means the budget ran out
/// first. `None` when there is no such directory.
///
/// A log that is gone keeps what its session counted, without its offset
/// ([`LogState::of_gone_log`]), for as long as the month of `now` is the one
/// it counted in; after that nothing asks for it and it drops out. A gone
/// log whose name turns up again is read from its start, and what was kept
/// of it gives way to what is read. A log that could not be read keeps what
/// is known about it and is tried again next time: one damaged file must not
/// cost the reading of all the others. A log that is as the last scan left
/// it, with a last line that still waits for its newline, is not read at all.
pub(super) fn scan(
    session_state: &Path,
    cached: &Cache,
    budget: &mut Budget,
    now: Unix,
) -> Result<Option<(Cache, bool)>> {
    let Some(sessions) = session_names(session_state)? else {
        return Ok(None);
    };
    let mut cache = Cache::default();
    let mut complete = true;
    for session in sessions {
        // The name comes from the listing of this very directory, so joining
        // it leads to that entry and nowhere else.
        let log = session_state.join(&session).join(EVENT_LOG);
        let Some((size, modified)) = regular_file(&log) else {
            continue;
        };
        let known = cached.logs.get(&session).copied();
        let mut state = known
            .filter(|state| !state.gone && state.continues(size, modified))
            .unwrap_or_default();
        if !state.still_waits(size, modified) {
            let changed = (size, modified) != (state.size, state.modified);
            match follows_on(&log, &state, changed) {
                Ok(true) => {}
                Ok(false) => state = LogState::default(),
                // Tried again next time, from what was known.
                Err(_) => {
                    cache.logs.insert(session, state);
                    continue;
                }
            }
            (state.size, state.modified, state.waiting) = (size, modified, false);
            // A read that fails part way keeps the offset and counts it
            // reached, and the next scan goes on from there; until then the
            // reading is not complete.
            complete &= catch_up(&log, &mut state, budget).unwrap_or(false);
        }
        cache.logs.insert(session, state);
    }
    let month = time::year_month(now);
    for (session, state) in &cached.logs {
        // Only a log under a name the last scan did not know can be the
        // moved one; a log that was already there counting the same is
        // another session.
        let moved = || {
            let is_new = |name: &String| cached.logs.get(name).is_none_or(|old| old.gone);
            cache
                .logs
                .iter()
                .any(|(name, live)| is_new(name) && live.counts_like(state))
        };
        if !cache.logs.contains_key(session) && state.counts_in(month) && !moved() {
            cache.logs.insert(session.clone(), state.of_gone_log());
        }
    }
    Ok(Some((cache, complete)))
}

/// What the session whose directory is `session` has used by its event log,
/// read from the start: the log of one session, looked at while it runs.
/// `None` when there is no such log or it cannot be read.
pub(super) fn session_usage(session: &Path) -> Option<Used> {
    let log = session.join(EVENT_LOG);
    let (size, _) = regular_file(&log)?;
    let mut state = LogState {
        size,
        ..LogState::default()
    };
    catch_up(&log, &mut state, &mut Budget::new(None)).ok()?;
    Some(Used {
        credits: state.credits,
        requests: state.requests,
    })
}

/// Whether the state of a log may be taken further on the log at `path`.
/// A log that `changed` since the state was taken must still have a newline
/// right before the offset, as the log the state describes has: the offset
/// always follows a line, except inside a line too long to keep. A log that
/// was written anew, with a later time and at least the old length, more
/// often than not has another byte there, and is then read from its start.
fn follows_on(path: &Path, state: &LogState, changed: bool) -> io::Result<bool> {
    if !changed || state.offset == 0 || state.in_long_line {
        return Ok(true);
    }
    follows_a_newline(&mut File::open(path)?, state.offset)
}

/// The names of the session directories below `dir`, sorted, so that a scan
/// that stops at its budget always stops at the same place. `None` when there
/// is no such directory. A symbolic link is not a directory here, and a name
/// that is not Unicode is no session of the client.
fn session_names(dir: &Path) -> Result<Option<Vec<String>>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(Error::io(dir, source)),
    };
    let mut names: Vec<String> = entries
        .filter_map(std::result::Result::ok)
        // The type of an entry is that of the link, not of what it leads to.
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    Ok(Some(names))
}

/// The size and modification time of the regular file at `path`. A symbolic
/// link is not followed, and a pipe or a device could block a hook for good,
/// so anything but a plain file is `None`.
fn regular_file(path: &Path) -> Option<(u64, Unix)> {
    let meta = fs::symlink_metadata(path).ok()?;
    meta.file_type()
        .is_file()
        .then(|| (meta.len(), modified_secs(&meta)))
}

/// Read what `state` has not yet seen of the log at `path`, up to the size
/// the state was just given; what is appended meanwhile is for the next scan.
/// Returns whether the end was reached, `false` when the budget ran out first.
///
/// The state moves forward piece by piece, so whatever stops the reading, the
/// budget or an error, offset and totals still belong together.
fn catch_up(path: &Path, state: &mut LogState, budget: &mut Budget) -> io::Result<bool> {
    let mut unread = state.size.saturating_sub(state.offset);
    if unread == 0 {
        return Ok(true);
    }
    if budget.is_spent() {
        return Ok(false);
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(state.offset))?;
    let mut reader = BufReader::new(file.take(unread));
    let mut piece = Vec::new();
    while unread > 0 {
        if budget.is_spent() {
            return Ok(false);
        }
        let read = read_piece(&mut reader, &mut piece)?;
        if read == 0 {
            // The file is shorter than it said a moment ago.
            break;
        }
        budget.spend(read);
        unread = unread.saturating_sub(read);
        state.advance(&piece);
    }
    Ok(true)
}

/// Read the next piece of a log into `piece` and return its length: all up to
/// and including the next newline, but never more than one byte beyond
/// [`MAX_LINE_BYTES`]. That one byte is what tells a line that is too long
/// from the longest one allowed, and the bound is what keeps a log with one
/// endless line out of memory.
fn read_piece(reader: &mut impl BufRead, piece: &mut Vec<u8>) -> io::Result<u64> {
    piece.clear();
    let read = reader.take(MAX_LINE_BYTES + 1).read_until(b'\n', piece)?;
    Ok(read as u64)
}
