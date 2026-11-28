//! Bringing the cache up to date with the session logs on disk.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::cache::{FileScan, ScanCache};
use super::lines::read_line;
use crate::clients::SourceCtx;
use crate::clients::logs::{Budget, follows_a_newline, modified_secs};
use crate::error::{Error, Result};
use crate::time::Unix;

/// The name of the log inside a session's directory.
pub(super) const LOG_FILE: &str = "messages.jsonl";

/// What a scan of the session logs came to.
pub(super) enum Scan {
    /// The pot's directory has no session logs, and the cache holds no usage.
    NoLogs,
    /// The byte limit was reached before the end; the cache says how far.
    Stopped,
    /// Every complete line has been read.
    Complete(ScanCache),
}

/// Bring the scan cache at `key` up to date with the logs below `sessions`,
/// reading at most `ctx.max_bytes` new bytes, forget the entries written
/// before `horizon`, and store the cache if it changed. Only a `sessions`
/// directory that cannot be listed, or a store that cannot be written, is an
/// error: a single log that cannot be read is skipped, as [`scan_logs`]
/// says.
pub(super) fn scan(sessions: &Path, key: &str, ctx: &SourceCtx, horizon: Unix) -> Result<Scan> {
    let found = log_files(sessions)?;
    let stored: ScanCache = ctx.store.read(key)?.unwrap_or_default();
    // A sessions directory that is gone is an empty one for a pot that still
    // holds usage from logs it has seen: deleting the logs keeps their usage.
    let logs = match found {
        Some(logs) => logs,
        None if stored.holds_usage() => Vec::new(),
        None => return Ok(Scan::NoLogs),
    };
    let mut cache = stored.carried_over(&logs);
    let finished = scan_logs(&logs, &mut cache, &mut Budget::new(ctx.max_bytes));
    cache.forget_before(horizon);
    if cache != stored {
        ctx.store.write(key, &cache)?;
    }
    Ok(if finished {
        Scan::Complete(cache)
    } else {
        Scan::Stopped
    })
}

/// Read what each log has gained into its record, in the order given. Returns
/// whether the end was reached; `false` means that the budget ran out first.
///
/// A log that cannot be opened or read is skipped. Its record keeps what
/// earlier scans found in it, up to the last line that was read whole, and
/// the next scan tries it again. One damaged file must not cost the reading
/// of all the others: a pot without a reading counts as usable, so failing
/// here would hand work to a pot that the other logs show to be empty.
fn scan_logs(logs: &[(String, PathBuf)], cache: &mut ScanCache, budget: &mut Budget) -> bool {
    for (name, path) in logs {
        let Some(record) = cache.files.get_mut(name) else {
            continue;
        };
        if !scan_file(path, record, budget).unwrap_or(true) {
            return false;
        }
    }
    true
}

/// The session logs below `sessions` as name and path, sorted by name:
/// `<workspace>/<session>/messages.jsonl`, exactly two levels down, regular
/// files only. `None` when there is no `sessions` directory.
fn log_files(sessions: &Path) -> Result<Option<Vec<(String, PathBuf)>>> {
    let Some(workspaces) = dir_names(sessions)? else {
        return Ok(None);
    };
    let mut logs = Vec::new();
    for workspace in workspaces {
        let dir = sessions.join(&workspace);
        // A workspace that vanished since the listing has no sessions.
        for session in dir_names(&dir)?.unwrap_or_default() {
            let path = dir.join(&session).join(LOG_FILE);
            if is_regular_file(&path) {
                logs.push((format!("{workspace}/{session}"), path));
            }
        }
    }
    Ok(Some(logs))
}

/// The names of the directories directly inside `dir`, sorted, or `None` when
/// `dir` does not exist. A symbolic link is not a directory here, wherever it
/// leads, and a name that is not Unicode is left out: the client writes none.
fn dir_names(dir: &Path) -> Result<Option<Vec<String>>> {
    let failed = |source| Error::io(dir, source);
    let listing = match fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(failed(source)),
    };
    let mut names = Vec::new();
    for entry in listing {
        let entry = entry.map_err(failed)?;
        // The type of the entry itself: a link is reported as a link.
        if entry.file_type().map_err(failed)?.is_dir() {
            names.extend(entry.file_name().into_string().ok());
        }
    }
    names.sort();
    Ok(Some(names))
}

/// Whether `path` is a regular file itself, not a link to one.
fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| found.file_type().is_file())
}

/// Open a log and say how long it is and when it was last written. `None`
/// when it has vanished since the listing or is no regular file any more.
fn open_log(path: &Path) -> Result<Option<(File, u64, Unix)>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(Error::io(path, source)),
    };
    let found = file.metadata().map_err(|source| Error::io(path, source))?;
    if !found.is_file() {
        return Ok(None);
    }
    let modified = modified_secs(&found);
    Ok(Some((file, found.len(), modified)))
}

/// Read what one log has gained since the last scan into its record. Returns
/// `false` when the budget ran out before the end of the file.
///
/// Only bytes after the record's offset are read. A file that is shorter than
/// it was, or older, is not the file the record describes and is read from
/// the start. The budget is looked at between lines: stopping inside a line
/// would never get past a line that is longer than the budget.
///
/// A last line without a newline is still being written. It is read, and
/// charged to the budget, once, and then waits: see
/// [`FileScan::still_waits`] and [`FileScan::take_in`] for how long, and for
/// the last line that is too long to wait for.
fn scan_file(path: &Path, record: &mut FileScan, budget: &mut Budget) -> Result<bool> {
    let failed = |source| Error::io(path, source);
    let Some((mut file, size, modified)) = open_log(path)? else {
        return Ok(true);
    };
    if record.still_waits(size, modified) {
        return Ok(true);
    }
    let changed = (size, modified) != (record.size, record.modified);
    if size < record.size
        || size < record.offset
        || modified < record.modified
        || (changed && !ends_a_line(&mut file, record).map_err(failed)?)
    {
        *record = FileScan::default();
    }
    (record.size, record.modified, record.waiting) = (size, modified, false);
    file.seek(SeekFrom::Start(record.offset)).map_err(failed)?;
    // What is appended while this runs belongs to the next scan.
    let mut reader = BufReader::new(file.take(size.saturating_sub(record.offset)));
    let mut line = Vec::new();
    while record.offset < size {
        if budget.is_spent() {
            return Ok(false);
        }
        let read = read_line(&mut reader, &mut line, record.in_long_line).map_err(failed)?;
        budget.spend(read.bytes);
        // No byte at all: the file is shorter than it said a moment ago.
        if read.bytes == 0 || !record.take_in(&read, &line) {
            break;
        }
    }
    Ok(true)
}

/// Whether `file` can be the log the record describes: the byte before the
/// record's offset is a newline, as the offset always follows a line. A log
/// that was written anew, with a later time and at least the old length, has
/// other bytes there more often than not, and is then read from its start.
/// Inside a line too long to keep there is nothing to check.
fn ends_a_line(file: &mut File, record: &FileScan) -> io::Result<bool> {
    Ok(record.in_long_line || follows_a_newline(file, record.offset)?)
}
