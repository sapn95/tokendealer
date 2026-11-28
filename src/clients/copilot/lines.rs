//! The lines of an event log that state usage.

use serde::Deserialize;

use crate::time::{self, Unix};

/// Nano units per AI credit.
pub(super) const NANO_PER_CREDIT: f64 = 1_000_000_000.0;

/// The event that states the running totals of a session once a turn has
/// ended.
const CHECKPOINT: &str = "session.usage_checkpoint";

/// The event that states the totals of a session when it is closed.
const SHUTDOWN: &str = "session.shutdown";

/// The event that records one call of a model, turn ended or not.
const USAGE_RECORD: &str = "session.usage_record";

/// The event names that say something about usage. A line that holds none
/// of them is conversation text and is not parsed at all.
const USAGE_EVENTS: [&str; 3] = [CHECKPOINT, SHUTDOWN, USAGE_RECORD];

/// The `initiator` of a call that a prompt of the user started. Only such a
/// call is a premium request; what the assistant then does on its own has a
/// cost in the log and is not billed as one.
const USER_INITIATOR: &str = "user";

/// The longest line of an event log that is held in memory and parsed, not
/// counting its newline. A totals line is a few hundred bytes.
pub(super) const MAX_LINE_BYTES: u64 = 1024 * 1024;

/// The running totals of one session.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Totals {
    /// When the totals were last written.
    pub(super) at: Unix,
    /// AI credits so far.
    pub(super) credits: f64,
    /// Premium requests so far.
    pub(super) requests: f64,
}

/// The totals one line of an event log states: `totalNanoAiu` and
/// `totalPremiumRequests` of a `session.usage_checkpoint`, or `totalNanoAiu`
/// and `totalPremiumRequestCost` of the `accountingSnapshot` in a
/// `session.shutdown`. Any other line, a line that is not JSON, a line that
/// lacks one of the two numbers or states a negative one, and a line without
/// a readable timestamp are `None`.
pub(super) fn totals_of_line(line: &str) -> Option<Totals> {
    let line: LogLine = serde_json::from_str(line).ok()?;
    let (nano, requests) = match line.kind.as_str() {
        CHECKPOINT => (line.data.total_nano_aiu?, line.data.total_premium_requests?),
        SHUTDOWN => {
            let snapshot = line.data.accounting_snapshot?;
            (
                snapshot.total_nano_aiu?,
                snapshot.total_premium_request_cost?,
            )
        }
        _ => return None,
    };
    Some(Totals {
        at: time::parse_rfc3339(&line.timestamp)?,
        credits: countable(nano)? / NANO_PER_CREDIT,
        requests: countable(requests)?,
    })
}

/// What one call of a model used, as a `session.usage_record` states it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Call {
    /// When the record was written.
    pub(super) at: Unix,
    /// The nano units the call used.
    pub(super) nano: f64,
    /// The premium requests the call counts as.
    pub(super) requests: f64,
}

/// The call one line of an event log records: `usage.copilotUsage.totalNanoAiu`
/// of a `session.usage_record` as its units, and `usage.cost` as its premium
/// requests when `usage.initiator` is `user`. A call of any other initiator
/// is no premium request, whatever its cost. Any other line, a line that is
/// not JSON, a record without its units, a record of the user without its
/// cost, a negative number and a line without a readable timestamp are
/// `None`.
pub(super) fn call_of_line(line: &str) -> Option<Call> {
    let line: RecordLine = serde_json::from_str(line).ok()?;
    if line.kind != USAGE_RECORD {
        return None;
    }
    let usage = line.data.usage;
    let by_user = usage.initiator.as_deref() == Some(USER_INITIATOR);
    let cost = if by_user { usage.cost? } else { 0.0 };
    Some(Call {
        at: time::parse_rfc3339(&line.timestamp)?,
        nano: countable(usage.copilot_usage?.total_nano_aiu?)?,
        requests: countable(cost)?,
    })
}

/// A number from a log as an amount, or `None` when it cannot be one. The log
/// is not ours: a negative or infinite total would turn a sum into nonsense.
fn countable(number: f64) -> Option<f64> {
    (number.is_finite() && number >= 0.0).then_some(number)
}

/// What is read of one line of an event log. Every member a line has beyond
/// these, the conversation first of all, is skipped unread.
#[derive(Deserialize)]
struct LogLine {
    /// The event's name, such as `session.shutdown`.
    #[serde(rename = "type")]
    kind: String,
    /// When the line was written, as RFC 3339 text.
    timestamp: String,
    /// What the event carries.
    data: LogData,
}

/// The members of an event's `data` that state totals. Which of them a line
/// has depends on its event.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LogData {
    /// Nano units so far, in a `session.usage_checkpoint`.
    total_nano_aiu: Option<f64>,
    /// Premium requests so far, in a `session.usage_checkpoint`.
    total_premium_requests: Option<f64>,
    /// The closing account of a `session.shutdown`.
    accounting_snapshot: Option<Snapshot>,
}

/// The totals in the `accountingSnapshot` of a `session.shutdown`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    /// Nano units the session used.
    total_nano_aiu: Option<f64>,
    /// Premium requests the session used.
    total_premium_request_cost: Option<f64>,
}

/// What is read of a `session.usage_record` line. It has a struct of its
/// own, apart from [`LogLine`], so that a member the two kinds of line might
/// one day share in different shapes cannot make the other unreadable.
#[derive(Deserialize)]
struct RecordLine {
    /// The event's name.
    #[serde(rename = "type")]
    kind: String,
    /// When the line was written, as RFC 3339 text.
    timestamp: String,
    /// What the event carries.
    data: RecordData,
}

/// The `data` of a `session.usage_record`.
#[derive(Deserialize)]
struct RecordData {
    /// What the call used.
    usage: CallUsage,
}

/// The members of a record's `usage` that are counted. The others name the
/// model and count tokens.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CallUsage {
    /// Who started the call: `user` or `agent`.
    initiator: Option<String>,
    /// What the call costs in premium requests.
    cost: Option<f64>,
    /// What the call used of the plan's AI credits.
    copilot_usage: Option<CopilotUsage>,
}

/// The `copilotUsage` of a record.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CopilotUsage {
    /// The nano units of the call.
    total_nano_aiu: Option<f64>,
}

/// What one line of an event log says about usage.
pub(super) enum Stated {
    /// The running totals of the session, from a checkpoint or a shutdown.
    Totals(Totals),
    /// One call of a model, from a usage record.
    Call(Call),
}

/// What a line of a log says about usage, if it is one of the lines that
/// can. The name of a usage event is looked for before anything is parsed:
/// almost every line is conversation, and none of that is worth a parser's
/// time.
pub(super) fn usage_in(line: &[u8]) -> Option<Stated> {
    let line = std::str::from_utf8(line).ok()?;
    if !USAGE_EVENTS.iter().any(|event| line.contains(event)) {
        return None;
    }
    let totals = totals_of_line(line).map(Stated::Totals);
    totals.or_else(|| call_of_line(line).map(Stated::Call))
}
