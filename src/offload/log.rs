//! The log of offloads, and the limits that are counted from it.
//!
//! One JSON line per start, end and refusal, with metadata only: never the
//! task, never the answer, never a file name, never what the scan matched.
//! The daily caps and the lockout after refusals are read back from it, so a
//! log that cannot be written stops the run.

use std::fs;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::store::Store;
use crate::time::{self, Unix};

/// The log in the state directory.
pub const OFFLOAD_LOG: &str = "offload.log";

/// Refusals within an hour after which offloads are locked for the rest of
/// that hour.
pub(crate) const LOCKOUT_REFUSALS: usize = 3;

/// The gate a lockout refusal is logged under; it does not count towards the
/// next lockout, so that the lock ends with its hour.
pub(crate) const LOCKOUT: &str = "lockout";

/// How much of each log file is read back: the rotation keeps a file under
/// about a mebibyte.
const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;

/// One line of the log. Fields that do not apply to an event are left out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// When, as RFC 3339 in UTC.
    pub(crate) ts: String,
    /// `start`, `end` or `refused`.
    pub(crate) event: String,
    /// The run, as the name of its directory; none for a refusal before one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) id: Option<String>,
    /// The client of the calling session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) client: Option<String>,
    /// The calling session, as the store names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) session: Option<String>,
    /// The profile of the calling session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) profile: Option<String>,
    /// The pot of the calling session, or `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) caller_pot: Option<String>,
    /// The pot the task goes to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pot: Option<String>,
    /// `read` or `write`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mode: Option<String>,
    /// The length of the task in bytes; never its text or a hash of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) task_bytes: Option<usize>,
    /// On a refusal: the gate, or the scan's rule ids and hit counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) rule: Option<String>,
    /// At the start: what the pot had left, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reading_left_percent: Option<u8>,
    /// At the start: how old the reading was, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reading_age_s: Option<i64>,
    /// At the start: the client's version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) claude_version: Option<String>,
    /// At the end: the exit code tokendealer gave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) exit: Option<i32>,
    /// At the end: how long the run took.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) duration_ms: Option<u64>,
    /// At the end: whether the client said its answer is an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) is_error: Option<bool>,
    /// At the end: files handed back, skipped, and their bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) files_n: Option<usize>,
    /// See `files_n`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) files_skipped_n: Option<usize>,
    /// See `files_n`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) files_bytes: Option<usize>,
    /// At the end: what was printed, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) output_bytes: Option<usize>,
    /// At the end: the client's own cost estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cost_usd: Option<f64>,
}

impl Entry {
    /// An entry of `event` at `now`, with nothing else filled in.
    pub(crate) fn new(event: &str, now: Unix) -> Self {
        Self {
            ts: time::format_rfc3339(now),
            event: event.to_string(),
            ..Self::default()
        }
    }

    /// When the entry was written, if its time can be read.
    fn at(&self) -> Option<Unix> {
        time::parse_rfc3339(&self.ts)
    }
}

/// Add `entry` to the log. An error is a refusal: a run that leaves no trace
/// does not start.
pub(crate) fn write(store: &Store, entry: &Entry) -> Result<()> {
    let line = serde_json::to_string(entry)
        .map_err(|_| Error::Policy("the offload log line could not be made".to_string()))?;
    store
        .append(OFFLOAD_LOG, &line)
        .map_err(|error| Error::Policy(format!("the offload log cannot be written: {error}")))
}

/// Every entry of the log and of the file it was last rotated to, oldest
/// first. Lines that do not parse are skipped: a damaged line must not lift
/// a limit, but neither can it be counted.
pub(crate) fn entries(store: &Store) -> Result<Vec<Entry>> {
    let path = store.root().join(OFFLOAD_LOG);
    let rotated = store.root().join(format!("{OFFLOAD_LOG}.1"));
    let mut lines = read_lines(&rotated)?;
    lines.extend(read_lines(&path)?);
    Ok(lines
        .iter()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect())
}

/// The lines of a log file, up to [`MAX_READ_BYTES`]; none when there is
/// no such file. A file that is there and cannot be read is an error: the
/// limits counted from it would be too low.
fn read_lines(file: &Path) -> Result<Vec<String>> {
    let unreadable = |error: std::io::Error| {
        Error::Policy(format!(
            "offload: {} cannot be read ({error}), so the limits cannot be counted",
            file.display()
        ))
    };
    let handle = match fs::File::open(file) {
        Ok(handle) => handle,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(unreadable(error)),
    };
    let mut text = String::new();
    handle
        .take(MAX_READ_BYTES)
        .read_to_string(&mut text)
        .map_err(unreadable)?;
    Ok(text.lines().map(str::to_string).collect())
}

/// What the log says about the limits at `now`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Counts {
    /// Refusals in the last hour, lockouts not counted.
    pub(crate) refusals_last_hour: usize,
    /// Runs started since midnight UTC.
    pub(crate) runs_today: usize,
    /// The client's cost estimates of the runs that ended since midnight UTC.
    pub(crate) cost_today: f64,
    /// When the last run ended, if one did.
    pub(crate) last_end: Option<Unix>,
    /// When the last run started, if one did.
    pub(crate) last_start: Option<Unix>,
}

impl Counts {
    /// When the last run began or ended, whichever is later. A start without
    /// an end, from a run that was cut off or an end that could not be
    /// logged, still counts as a run that may have used the pot.
    pub(crate) fn last_run(&self) -> Option<Unix> {
        self.last_start.max(self.last_end)
    }
}

/// Count `entries` as at `now`.
pub(crate) fn counts(entries: &[Entry], now: Unix) -> Counts {
    let midnight = now - now.rem_euclid(86_400);
    let hour_ago = now - 3600;
    let mut counts = Counts {
        refusals_last_hour: 0,
        runs_today: 0,
        cost_today: 0.0,
        last_end: None,
        last_start: None,
    };
    for entry in entries {
        let Some(at) = entry.at() else { continue };
        match entry.event.as_str() {
            "refused" if at > hour_ago && entry.rule.as_deref() != Some(LOCKOUT) => {
                counts.refusals_last_hour += 1;
            }
            "start" => {
                counts.runs_today += usize::from(at >= midnight);
                counts.last_start = counts.last_start.max(Some(at));
            }
            "end" => {
                if at >= midnight {
                    counts.cost_today += entry
                        .cost_usd
                        .filter(|cost| cost.is_finite())
                        .unwrap_or(0.0);
                }
                counts.last_end = counts.last_end.max(Some(at));
            }
            _ => {}
        }
    }
    counts
}
