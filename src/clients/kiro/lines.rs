//! The lines of a session log that state usage.

use std::io::{self, BufRead};

use serde::{Deserialize, Serialize};

use crate::time::{self, Unix};

/// The payload type of a log line that states what a turn cost. Every such
/// line contains this text, so a line without it is not parsed at all.
pub(super) const USAGE_TYPE: &str = "usage_summary";

/// The unit of the summaries that are counted.
pub(super) const CREDIT_UNIT: &str = "credit";

/// The longest log line that is held in memory. Usage lines are a few hundred
/// bytes; the long lines are tool results, which say nothing about usage.
pub(super) const MAX_LINE_BYTES: usize = 1024 * 1024;

/// One line of a session log, reduced to the members that state usage.
#[derive(Deserialize)]
struct LogLine {
    /// When the line was written, as RFC 3339 text.
    timestamp: String,
    /// What the line is about.
    payload: LogPayload,
}

/// The payload of a log line.
#[derive(Deserialize)]
struct LogPayload {
    /// The payload type; only [`USAGE_TYPE`] is of interest.
    #[serde(rename = "type")]
    kind: String,
    /// What the turn cost, one summary per unit.
    #[serde(default, rename = "promptTurnSummaries")]
    summaries: Vec<TurnSummary>,
}

/// One cost of a turn.
#[derive(Deserialize)]
pub(super) struct TurnSummary {
    /// What is counted: `credit`.
    #[serde(default)]
    pub(super) unit: String,
    /// How much of it the turn used.
    #[serde(default)]
    pub(super) usage: f64,
}

/// The credits one line of a session log adds, with the time it was written:
/// the sum of `usage` over the `promptTurnSummaries` whose `unit` is `credit`
/// of a `usage_summary` payload, which is zero for a failed turn. A negative
/// `usage`, and one that is not a finite number, is not counted. Any other
/// line, a line that is not JSON, and a line without a readable timestamp are
/// `None`.
pub(super) fn usage_of_line(line: &str) -> Option<(Unix, f64)> {
    // Most lines are other payloads and can be megabytes long; without this
    // text a line cannot be a usage summary and is not worth parsing.
    if !line.contains(USAGE_TYPE) {
        return None;
    }
    let line: LogLine = serde_json::from_str(line).ok()?;
    if line.payload.kind != USAGE_TYPE {
        return None;
    }
    let at = time::parse_rfc3339(&line.timestamp)?;
    let credits = line
        .payload
        .summaries
        .iter()
        .filter(|summary| is_credit(summary));
    Some((at, credits.map(|summary| summary.usage).sum()))
}

/// Whether a summary adds to the credit count. A negative amount would let a
/// log line take usage away again, and an infinite one would make every sum
/// it enters infinite, so both are left out.
pub(super) fn is_credit(summary: &TurnSummary) -> bool {
    summary.unit == CREDIT_UNIT && summary.usage.is_finite() && summary.usage >= 0.0
}

/// One usage line of a session log: when it was written and what it cost.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) struct Entry {
    /// When the turn ended.
    pub(super) at: Unix,
    /// The credits it used.
    pub(super) credits: f64,
}

/// The usage entry a log line holds, if it adds credits. A turn that cost
/// nothing would only take up room in the cache, and a line whose amounts add
/// up to more than a number can hold says nothing that can be counted.
pub(super) fn entry_of_line(line: &[u8]) -> Option<Entry> {
    let (at, credits) = usage_of_line(std::str::from_utf8(line).ok()?)?;
    (credits.is_finite() && credits > 0.0).then_some(Entry { at, credits })
}

/// How far [`read_line`] came.
pub(super) struct LineRead {
    /// The bytes taken from the reader, the newline included.
    pub(super) bytes: u64,
    /// Whether a newline ended the line; `false` at the end of the input.
    pub(super) complete: bool,
    /// Whether the line is longer than [`MAX_LINE_BYTES`], as far as it has
    /// been written, and so was not kept.
    pub(super) too_long: bool,
}

/// Read up to and including the next newline. `line` then holds the line
/// without its newline, or nothing when the line is longer than
/// [`MAX_LINE_BYTES`]: such a line is read past, piece by piece, without
/// being held in memory. With `in_long_line` the reader stands inside such a
/// line already, and whatever comes before the next newline is its rest.
pub(super) fn read_line(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    in_long_line: bool,
) -> io::Result<LineRead> {
    line.clear();
    let (mut bytes, mut complete, mut fits) = (0_u64, false, !in_long_line);
    while !complete {
        let available = match reader.fill_buf() {
            Ok(available) => available,
            Err(source) if source.kind() == io::ErrorKind::Interrupted => continue,
            Err(source) => return Err(source),
        };
        if available.is_empty() {
            break;
        }
        let newline = available.iter().position(|&byte| byte == b'\n');
        let text = newline
            .and_then(|at| available.get(..at))
            .unwrap_or(available);
        fits = fits && line.len().saturating_add(text.len()) <= MAX_LINE_BYTES;
        if fits {
            line.extend_from_slice(text);
        } else {
            line.clear();
        }
        let taken = newline.map_or(available.len(), |at| at.saturating_add(1));
        reader.consume(taken);
        bytes = bytes.saturating_add(u64::try_from(taken).unwrap_or(u64::MAX));
        complete = newline.is_some();
    }
    Ok(LineRead {
        bytes,
        complete,
        too_long: !fits,
    })
}
