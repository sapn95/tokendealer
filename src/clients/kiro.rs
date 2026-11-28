//! Kiro: the IDE and `kiro-cli`, which share hooks, sessions and one credit pot.
//!
//! Measured on kiro-cli 3.6.2.
//!
//! **Hooks** are files in `hooks/` of the client's directory (`~/.kiro`):
//! `{"version":"v1","hooks":[{"name":"…","trigger":"<event>","action":{"type":"command","command":"…"}}]}`
//! with the triggers `SessionStart`, `UserPromptSubmit`, `PreToolUse`,
//! `PostToolUse`, `Stop` and `SessionEnd`. They fire in the IDE and, in
//! `kiro-cli`, on the v3 engine only. A hook gets JSON on standard input:
//! `{"session_id":"sess_…","hook_event_name":"UserPromptSubmit","cwd":"…","prompt":"…"}`;
//! tool events add `tool_name` and `tool_input`, and a session end adds
//! `reason`. The prompt is never read here.
//!
//! - What a session-start or prompt hook prints becomes context, as plain text.
//! - A prompt hook cannot refuse the prompt: exit code 2 is ignored.
//! - A tool hook that exits with code 2 refuses the tool call, and what it
//!   wrote to standard error reaches the assistant.
//!
//! **Usage** is in the session logs the client keeps:
//! `sessions/<workspace>/sess_<id>/messages.jsonl`, one JSON object per line.
//! A turn's cost is a line such as
//! `{"timestamp":"2026-11-27T22:49:22.345Z","payload":{"type":"usage_summary","promptTurnSummaries":[{"unit":"credit","usage":0.1548}]}}`.
//! A failed turn has no summaries, one line can hold several, and most lines
//! are other payloads that can be megabytes long. Summed over a calendar month
//! this matched the client's own figure to within a percent.
//!
//! The client's own figure comes from `kiro-cli chat --v2 --no-interactive /usage`,
//! which prints, between colour codes:
//!
//! ```text
//! Estimated Usage | resets on 2026-12-01 | KIRO POWER
//! Credits (199.37 of 10000 covered in plan), 2.0%
//! Overages: Enabled
//! ```
//!
//! **Without a terminal** a task runs as
//! `kiro-cli chat --agent-engine v2 --no-interactive` and takes the prompt on
//! standard input. A folder it has not been told to trust still works. The
//! v2 engine waits for the MCP servers that run as local programs; v3 did not
//! when started this way on 3.6.2, so a task there saw none of their tools.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;

use crate::clients::{
    self, Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput, RunMode,
    SourceCtx,
};
use crate::config::{Config, OnMismatch, Pot, Settings, UnknownProfile};
use crate::error::{Error, Result};
use crate::install::{self, Shell};
use crate::paths::Env;
use crate::quota::{Reading, Window};
use crate::time::{self, Unix};

/// The adapter for Kiro.
pub struct Kiro;

/// The client's directory below the home directory.
pub const DEFAULT_HOME: &str = ".kiro";

/// The name of the hook file `install` writes into the client's `hooks/`.
pub const HOOK_FILE: &str = "tokendealer.json";

/// The directory below the client's directory that holds its hook files.
const HOOKS_DIR: &str = "hooks";

/// The directory below the client's directory that holds the session logs.
const SESSIONS_DIR: &str = "sessions";

/// The name of the log inside a session's directory.
const LOG_FILE: &str = "messages.jsonl";

/// The payload type of a log line that states what a turn cost. Every such
/// line contains this text, so a line without it is not parsed at all.
const USAGE_TYPE: &str = "usage_summary";

/// The unit of the summaries that are counted.
const CREDIT_UNIT: &str = "credit";

/// The longest log line that is held in memory. Usage lines are a few hundred
/// bytes; the long lines are tool results, which say nothing about usage.
const MAX_LINE_BYTES: usize = 1024 * 1024;

/// The source name of every reading this adapter gives.
const SOURCE: &str = "kiro-sessions";

/// The name of the one window a Kiro pot has.
const WINDOW: &str = "month";

/// What the hook file is for, in one line for the user.
const WHAT: &str = "hooks that let Kiro call tokendealer";

/// What `/usage` said, kept so that later readings start from the client's
/// own count instead of from the logs alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    /// Credits used when it was printed.
    pub used: f64,
    /// Credits the plan covers per period.
    pub limit: f64,
    /// When the period ends: midnight UTC of the `resets on` date.
    pub resets_at: Unix,
    /// When it was printed.
    pub observed_at: Unix,
}

/// Read the output of `/usage`, already free of colour codes. Needs the
/// `Credits (<used> of <limit> covered in plan)` line and the `resets on
/// <date>` date; numbers may carry thousands separators (`10,000`) and need
/// no decimals. Anything else is `None`, and so is a limit of zero.
pub fn parse_usage(output: &str, now: Unix) -> Option<Calibration> {
    let (used, limit) = output.lines().find_map(credits_of_line)?;
    let calibration = Calibration {
        used,
        limit,
        resets_at: output.lines().find_map(reset_of_line)?,
        observed_at: now,
    };
    Some(calibration).filter(is_plausible)
}

/// The used and covered credits a line of `/usage` states, if it is the
/// `Credits (<used> of <limit> covered in plan)` line.
fn credits_of_line(line: &str) -> Option<(f64, f64)> {
    let (_, rest) = line.split_once("Credits (")?;
    let (amounts, _) = rest.split_once(" covered in plan")?;
    let (used, limit) = amounts.split_once(" of ")?;
    Some((plain_number(used)?, plain_number(limit)?))
}

/// The date a line of `/usage` gives after `resets on`, as midnight UTC.
fn reset_of_line(line: &str) -> Option<Unix> {
    let (_, rest) = line.split_once("resets on ")?;
    let date = rest
        .split(|c: char| !(c.is_ascii_digit() || c == '-'))
        .next()?;
    time::parse_date(date)
}

/// Read a count as `/usage` prints it: digits, thousands separators and at
/// most a decimal point. The number parser of the language would also take
/// `inf`, `nan` and exponents, which no count is.
fn plain_number(text: &str) -> Option<f64> {
    let text = text.trim();
    if !text
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ',' | '.'))
    {
        return None;
    }
    let number: f64 = text.replace(',', "").parse().ok()?;
    number.is_finite().then_some(number)
}

/// Whether a calibration can be calculated with: a count that is not
/// negative, a limit above zero, and times the calendar of [`crate::time`]
/// covers. The one in the store is a file like any other and is not trusted
/// to be what was written.
fn is_plausible(calibration: &Calibration) -> bool {
    calibration.used >= 0.0
        && calibration.limit > 0.0
        && in_calendar(calibration.resets_at)
        && in_calendar(calibration.observed_at)
}

/// Whether the calendar covers `t`. A time outside it is formatted as the
/// nearest end of the calendar and so does not read back as itself.
fn in_calendar(t: Unix) -> bool {
    time::parse_rfc3339(&time::format_rfc3339(t)) == Some(t)
}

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
struct TurnSummary {
    /// What is counted: `credit`.
    #[serde(default)]
    unit: String,
    /// How much of it the turn used.
    #[serde(default)]
    usage: f64,
}

/// The credits one line of a session log adds, with the time it was written:
/// the sum of `usage` over the `promptTurnSummaries` whose `unit` is `credit`
/// of a `usage_summary` payload, which is zero for a failed turn. A negative
/// `usage`, and one that is not a finite number, is not counted. Any other
/// line, a line that is not JSON, and a line without a readable timestamp are
/// `None`.
pub fn usage_of_line(line: &str) -> Option<(Unix, f64)> {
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
fn is_credit(summary: &TurnSummary) -> bool {
    summary.unit == CREDIT_UNIT && summary.usage.is_finite() && summary.usage >= 0.0
}

/// The store key of a pot's calibration.
pub fn calibration_key(pot_id: &str) -> String {
    format!("kiro/{}.calibration.json", crate::store::safe_name(pot_id))
}

/// The store key of a pot's scan cache.
pub fn scan_key(pot_id: &str) -> String {
    format!("kiro/{}.scan.json", crate::store::safe_name(pot_id))
}

/// What a hook payload says that tokendealer uses. Every other member, the
/// prompt and the tool input first of all, is skipped by the parser unread.
#[derive(Deserialize)]
struct Payload {
    /// The client's id for the session.
    #[serde(default, deserialize_with = "text_or_absent")]
    session_id: Option<String>,
    /// The directory the session works in.
    #[serde(default, deserialize_with = "text_or_absent")]
    cwd: Option<String>,
    /// The name of the event.
    #[serde(default, deserialize_with = "text_or_absent")]
    hook_event_name: Option<String>,
}

/// A member of a hook payload that should be text and may be anything.
#[derive(Deserialize)]
#[serde(untagged)]
enum Member {
    /// Text, as expected.
    Text(String),
    /// Any other JSON value.
    Other(IgnoredAny),
}

/// Read a member of a hook payload as text. A value of another type, and text
/// that is empty, count as absent instead of failing the whole payload.
fn text_or_absent<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(match Member::deserialize(deserializer)? {
        Member::Text(text) if !text.is_empty() => Some(text),
        Member::Text(_) | Member::Other(_) => None,
    })
}

/// What an event name of the client means here. `AgentSpawn` is a session
/// start as well; a name that is not listed is never acted on.
fn event_kind(name: &str) -> EventKind {
    match name {
        "SessionStart" | "AgentSpawn" => EventKind::SessionStart,
        "UserPromptSubmit" => EventKind::PromptSubmit,
        "PreToolUse" => EventKind::PreToolUse,
        "Stop" => EventKind::Stop,
        "SessionEnd" => EventKind::SessionEnd,
        _ => EventKind::Other,
    }
}

/// What a decision says, as one text for the assistant: the block first,
/// because it is the instruction, then the context, a blank line apart.
fn as_context(decision: &Decision) -> String {
    let parts = [decision.block.as_deref(), decision.context.as_deref()];
    parts.into_iter().flatten().collect::<Vec<_>>().join("\n\n")
}

/// The models in what `kiro-cli chat --list-models --format json` printed
/// (3.6.2): `{"models": [{"model_id": …, "rate_multiplier": 1.3,
/// "rate_unit": "Credit"}, …], "default_model": "auto"}`. Text that is not
/// that gives no models; an entry without an id is left out.
fn parse_model_list(output: &str) -> Vec<clients::Model> {
    let Some(start) = output.find('{') else {
        return Vec::new();
    };
    // The first JSON value; what follows it, a line the client adds, is
    // not part of the list.
    let mut values = serde_json::Deserializer::from_str(&output[start..]).into_iter();
    let Some(Ok(root)) = values.next() else {
        return Vec::new();
    };
    let root: serde_json::Value = root;
    let default = root.get("default_model").and_then(|value| value.as_str());
    let Some(models) = root.get("models").and_then(|value| value.as_array()) else {
        return Vec::new();
    };
    models
        .iter()
        .filter_map(|model| {
            let id = model.get("model_id")?.as_str()?.to_string();
            let rate = model
                .get("rate_multiplier")
                .and_then(|value| value.as_f64());
            let unit = model.get("rate_unit").and_then(|value| value.as_str());
            let cost = rate.map(|rate| match unit {
                Some(unit) => format!("{rate}x {}s", unit.to_lowercase()),
                None => format!("{rate}x"),
            });
            let note = match (default == Some(id.as_str()), cost) {
                (true, Some(cost)) => Some(format!("default, {cost}")),
                (true, None) => Some("default".to_string()),
                (false, cost) => cost,
            };
            Some(clients::Model { id, note })
        })
        .collect()
}

/// The flag that tells the client which tools a handed-over task may use
/// without asking. Without a terminal a tool that is not trusted is refused.
///
/// A task runs on the v2 engine, whose own names these are. On 3.6.2 the v3
/// engine started without a terminal built its list of tools before the MCP
/// servers that run as local programs had answered, so a task there saw
/// none of them; v2 waits for them (measured on 28.11.2026). On v2 read
/// mode read a file and refused both writing one and running a command.
/// `fs_write` creates and edits files; a command, a deletion among them,
/// needs the shell tool, which only `full` trusts.
///
/// `read_tools`, the MCP tools a pot lists as reading ones, are trusted in
/// `read` and `write` mode as well. `full` trusts every tool anyway.
fn trust_flag(mode: RunMode, read_tools: &[String]) -> String {
    let own: &[&str] = match mode {
        RunMode::Read => &["fs_read", "grep", "glob"],
        RunMode::Write => &["fs_read", "fs_write", "grep", "glob"],
        RunMode::Full => return "--trust-all-tools".to_string(),
    };
    let names: Vec<&str> = own
        .iter()
        .copied()
        .chain(read_tools.iter().map(String::as_str))
        .collect();
    format!("--trust-tools={}", names.join(","))
}

/// The shell the client runs hook commands in: a POSIX shell, and `cmd.exe`
/// on Windows. The POSIX side was measured; the Windows side is an assumption
/// that nobody has measured yet.
fn hook_shell(windows: bool) -> Shell {
    if windows { Shell::Cmd } else { Shell::Posix }
}

/// Whether the configuration can ask for a refusal. Only then is the tool
/// hook worth its price: it starts a process before every tool call.
fn can_refuse(settings: &Settings) -> bool {
    settings.unknown_profile == UnknownProfile::Block || settings.on_mismatch == OnMismatch::Block
}

/// The content of the hook file: a session-start and a prompt hook that run
/// `command`, and with `tool_hook` one before every tool call. Pretty JSON
/// with two spaces and a final newline, so that a second `install` writes
/// the same bytes.
fn hook_file(command: &str, tool_hook: bool) -> String {
    let hook = |name: &str, trigger: &str| {
        json!({
            "name": format!("tokendealer: {name}"),
            "trigger": trigger,
            "action": {"type": "command", "command": command},
        })
    };
    let mut hooks = vec![
        hook("session start", "SessionStart"),
        hook("prompt", "UserPromptSubmit"),
    ];
    if tool_hook {
        hooks.push(hook("tool use", "PreToolUse"));
    }
    format!("{:#}\n", json!({"version": "v1", "hooks": hooks}))
}

/// The directories of the configured Kiro pots, each once and in the order of
/// the configuration, or the default directory when no pot is a Kiro pot.
/// Two spellings of one directory, as [`clients::same_dir`] sees it on the
/// platform `windows` names, are one.
fn client_dirs(config: &Config, home: &Path, windows: bool) -> Vec<PathBuf> {
    let is_kiro = |pot: &&Pot| pot.client == ClientKind::Kiro;
    let mut dirs: Vec<PathBuf> = Vec::new();
    for pot in config.pots.iter().filter(is_kiro) {
        let dir = clients::pot_home(pot, DEFAULT_HOME, home);
        let known = |known: &PathBuf| clients::same_dir(known, &dir, windows);
        if !dirs.iter().any(known) {
            dirs.push(dir);
        }
    }
    if dirs.is_empty() {
        dirs.push(home.join(DEFAULT_HOME));
    }
    dirs
}

/// One usage line of a session log: when it was written and what it cost.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// When the turn ended.
    at: Unix,
    /// The credits it used.
    credits: f64,
}

/// What is remembered about one log file between two scans.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct FileScan {
    /// The file's length when it was last looked at.
    size: u64,
    /// Its modification time then.
    modified: Unix,
    /// How many bytes from the start have been dealt with: always the start
    /// of a line, except inside a long one.
    offset: u64,
    /// Whether `offset` stands inside a line longer than [`MAX_LINE_BYTES`]
    /// whose newline has not been written yet: what follows, up to that
    /// newline, belongs to it and is passed over.
    #[serde(default)]
    in_long_line: bool,
    /// Whether the bytes from `offset` to `size` have been read and are a
    /// last line that still lacks its newline. While the file keeps its size
    /// and its modification time, that line is not read again.
    #[serde(default)]
    waiting: bool,
    /// The usage found in the bytes before `offset`.
    #[serde(default)]
    entries: Vec<Entry>,
    /// Whether the log is gone. Its usage still counts until it is too old
    /// to matter, and nothing else of the record does: should a log of that
    /// name turn up again, it is read from its start like a new one.
    #[serde(default)]
    gone: bool,
}

impl FileScan {
    /// What is kept of the record of a log that is gone: its usage alone.
    fn of_gone_log(&self) -> FileScan {
        FileScan {
            entries: self.entries.clone(),
            gone: true,
            ..FileScan::default()
        }
    }

    /// Whether the log is exactly as the last scan left it, and that scan
    /// found nothing behind the offset but a last line without its newline.
    /// There is nothing new to read then. Without this a log whose writer
    /// died in the middle of a line would be read to its end, and charged to
    /// the byte limit, by every scan for good.
    fn still_waits(&self, size: u64, modified: Unix) -> bool {
        self.waiting && size == self.size && modified == self.modified
    }

    /// Take in what [`read_line`] read at the offset, with `line` as it left
    /// it. Returns whether the scan of the log goes on.
    ///
    /// A line that ends in a newline is counted and passed. A last line
    /// without one is left where it is and waits for a later scan, unless it
    /// is already too long to be read: such a line will be passed over
    /// whatever follows, so what is there of it is passed over now, and the
    /// record notes that its rest is still to come.
    fn take_in(&mut self, read: &LineRead, line: &[u8]) -> bool {
        if !read.complete && !read.too_long {
            self.waiting = true;
            return false;
        }
        self.offset = self.offset.saturating_add(read.bytes);
        self.in_long_line = !read.complete;
        if read.complete {
            self.entries.extend(entry_of_line(line));
        }
        true
    }
}

/// The scan cache of a pot: one record per log file, by `<workspace>/<session>`.
/// The names are only ever compared with a fresh directory listing and never
/// turned into a path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct ScanCache {
    /// The records, by log.
    #[serde(default)]
    files: BTreeMap<String, FileScan>,
}

impl ScanCache {
    /// The records of the logs that still exist, and an empty record for
    /// each log that is new. A log that is gone keeps the usage it was found
    /// to hold, and only that ([`FileScan::of_gone_log`]): a session whose
    /// directory was deleted still used what it used. A record of a gone log
    /// whose name turns up again starts afresh, because the log is then read
    /// from its start and would count what it holds twice.
    fn carried_over(&self, logs: &[(String, PathBuf)]) -> ScanCache {
        let record = |name: &String| match self.files.get(name) {
            Some(known) if !known.gone => known.clone(),
            _ => FileScan::default(),
        };
        let mut files: BTreeMap<String, FileScan> = logs
            .iter()
            .map(|(name, _)| (name.clone(), record(name)))
            .collect();
        for (name, known) in &self.files {
            if !files.contains_key(name) && !known.entries.is_empty() {
                files.insert(name.clone(), known.of_gone_log());
            }
        }
        ScanCache { files }
    }

    /// Drop the entries written before `horizon`, so that the cache holds
    /// what the current period and the month before need however long the
    /// logs are kept, and the record of a gone log once it holds nothing.
    fn forget_before(&mut self, horizon: Unix) {
        for record in self.files.values_mut() {
            record.entries.retain(|entry| entry.at >= horizon);
        }
        self.files
            .retain(|_, record| !record.gone || !record.entries.is_empty());
    }

    /// The credits of all entries written at `from` or later.
    ///
    /// An entry of a gone log that a log still there holds as well, the
    /// same time and the same credits, is counted once: the log was moved
    /// or renamed, and its new name is read from the start.
    fn credits_since(&self, from: Unix) -> f64 {
        let live: Vec<&Entry> = self
            .files
            .values()
            .filter(|record| !record.gone)
            .flat_map(|record| &record.entries)
            .collect();
        let key = |entry: &Entry| (entry.at, entry.credits.to_bits());
        let held: HashSet<(Unix, u64)> = if self.files.values().any(|record| record.gone) {
            live.iter().map(|entry| key(entry)).collect()
        } else {
            HashSet::new()
        };
        let moved = |entry: &Entry| held.contains(&key(entry));
        let gone = self
            .files
            .values()
            .filter(|record| record.gone)
            .flat_map(|record| record.entries.iter().filter(|entry| !moved(entry)));
        live.iter()
            .copied()
            .chain(gone)
            .filter(|entry| entry.at >= from)
            .map(|entry| entry.credits)
            .sum()
    }
}

/// How many bytes a scan may still read; `None` is no limit.
struct Budget(Option<u64>);

impl Budget {
    /// Whether nothing is left.
    fn is_spent(&self) -> bool {
        self.0 == Some(0)
    }

    /// Take `bytes` off what is left.
    fn spend(&mut self, bytes: u64) {
        self.0 = self.0.map(|left| left.saturating_sub(bytes));
    }
}

/// What a scan of the session logs came to.
enum Scan {
    /// The pot's directory has no session logs at all.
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
fn scan(sessions: &Path, key: &str, ctx: &SourceCtx, horizon: Unix) -> Result<Scan> {
    let Some(logs) = log_files(sessions)? else {
        return Ok(Scan::NoLogs);
    };
    let stored: ScanCache = ctx.store.read(key)?.unwrap_or_default();
    let mut cache = stored.carried_over(&logs);
    let finished = scan_logs(&logs, &mut cache, &mut Budget(ctx.max_bytes));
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
    let modified = found.modified().map_or(0, unix_secs);
    Ok(Some((file, found.len(), modified)))
}

/// A file time as seconds since 1970; a time before that is taken as 1970.
fn unix_secs(when: SystemTime) -> Unix {
    when.duration_since(UNIX_EPOCH).map_or(0, |since| {
        i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
    })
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

/// Whether the byte before the record's offset in `file` is a newline, as it
/// is in the log the record describes: the offset always follows a line,
/// except inside a line too long to keep. A log that was written anew, with
/// a later time and at least the old length, has other bytes there more
/// often than not, and is then read from its start. An offset at the start,
/// or inside a long line, has nothing to check.
fn ends_a_line(file: &mut File, record: &FileScan) -> io::Result<bool> {
    let Some(before) = record.offset.checked_sub(1) else {
        return Ok(true);
    };
    if record.in_long_line {
        return Ok(true);
    }
    file.seek(SeekFrom::Start(before))?;
    let mut byte = [0_u8; 1];
    file.read_exact(&mut byte)?;
    Ok(byte == *b"\n")
}

/// The usage entry a log line holds, if it adds credits. A turn that cost
/// nothing would only take up room in the cache, and a line whose amounts add
/// up to more than a number can hold says nothing that can be counted.
fn entry_of_line(line: &[u8]) -> Option<Entry> {
    let (at, credits) = usage_of_line(std::str::from_utf8(line).ok()?)?;
    (credits.is_finite() && credits > 0.0).then_some(Entry { at, credits })
}

/// How far [`read_line`] came.
struct LineRead {
    /// The bytes taken from the reader, the newline included.
    bytes: u64,
    /// Whether a newline ended the line; `false` at the end of the input.
    complete: bool,
    /// Whether the line is longer than [`MAX_LINE_BYTES`], as far as it has
    /// been written, and so was not kept.
    too_long: bool,
}

/// Read up to and including the next newline. `line` then holds the line
/// without its newline, or nothing when the line is longer than
/// [`MAX_LINE_BYTES`]: such a line is read past, piece by piece, without
/// being held in memory. With `in_long_line` the reader stands inside such a
/// line already, and whatever comes before the next newline is its rest.
fn read_line(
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

/// From when on the scan cache keeps entries: the start of the month before
/// the one that holds `now`, or the start of `period` where that lies
/// further back. A period that follows a reset late in a month can begin in
/// the month before that, and its entries must stay as long as it lasts.
fn forget_horizon(period: &Period, now: Unix) -> Unix {
    period.start.min(previous_month_start(now))
}

/// Midnight UTC on the first day of the month before the one that holds `t`.
fn previous_month_start(t: Unix) -> Unix {
    time::month_start(time::month_start(t).saturating_sub(1))
}

/// How far `t` is into its month, in seconds; zero for a month start.
fn into_month(t: Unix) -> i64 {
    t.saturating_sub(time::month_start(t))
}

/// The instant one calendar month before `reset`.
///
/// A reset that `/usage` printed is midnight UTC on the first of a month, and
/// the result is the first of the month before. Any other reset keeps its
/// distance from the start of its month: the 15th at noon gives the 15th at
/// noon. From the 29th on that distance can be longer than the month before,
/// and the result then lies in the first days of the reset's own month.
fn month_before(reset: Unix) -> Unix {
    previous_month_start(reset).saturating_add(into_month(reset))
}

/// The period that holds `now` when the periods follow a `reset` that has
/// passed, one calendar month each: its start, which is `reset` advanced by
/// whole months to the latest instant not after `now`, and its end one month
/// later.
///
/// A reset on a month start gives the calendar month of `now`. Any other
/// reset keeps its distance from the start of its month in every period, as
/// [`month_before`] does, so periods of a reset from the 29th on are not all
/// one calendar month long, but they never overlap and leave no gap.
fn period_around(reset: Unix, now: Unix) -> (Unix, Unix) {
    let distance = into_month(reset);
    let mut month = time::month_start(now);
    // The distance is less than 31 days and a month has at least 28, so the
    // period starts in this month or in one of the two before it.
    for _ in 0..2 {
        if month.saturating_add(distance) > now {
            month = previous_month_start(month);
        }
    }
    let end = time::next_month_start(month).saturating_add(distance);
    (month.saturating_add(distance), end)
}

/// The period a reading is about and what is known about it beforehand.
#[derive(Debug, Clone, PartialEq)]
struct Period {
    /// When it began.
    start: Unix,
    /// When it ends and the count starts afresh.
    reset: Unix,
    /// The credits it holds, if anything says so.
    limit: Option<f64>,
    /// The credits the client itself counted, before any log entry is added.
    counted: f64,
    /// The log entries written at this time or later are added.
    add_from: Unix,
    /// Whether the count rests on the logs alone.
    estimate: bool,
}

/// The period that holds `now`.
///
/// - A calibration whose reset lies ahead is the client's own count: the
///   period ends at that reset and began one calendar month before it (see
///   [`month_before`]), and only log entries written after the calibration
///   was observed are added to its count.
/// - A calibration whose reset has passed still knows the limit and the day
///   of the month the periods turn on (see [`period_around`]); the count
///   starts from the logs again and is an estimate.
/// - Without a calibration the period is the UTC calendar month, the limit is
///   the pot's own, and the count is an estimate.
fn period(calibration: Option<&Calibration>, pot_limit: Option<f64>, now: Unix) -> Period {
    match calibration {
        Some(known) if known.resets_at > now => Period {
            start: month_before(known.resets_at),
            reset: known.resets_at,
            limit: Some(known.limit),
            counted: known.used,
            add_from: known.observed_at.saturating_add(1),
            estimate: false,
        },
        Some(known) => {
            let (start, reset) = period_around(known.resets_at, now);
            estimated(start, reset, Some(known.limit))
        }
        None => estimated(
            time::month_start(now),
            time::next_month_start(now),
            pot_limit,
        ),
    }
}

/// A period whose count comes from the logs alone, from its start on.
fn estimated(start: Unix, reset: Unix, limit: Option<f64>) -> Period {
    Period {
        start,
        reset,
        limit,
        counted: 0.0,
        add_from: start,
        estimate: true,
    }
}

/// The reading of a pot that has used `used` credits in `period`: one window
/// named `month` when the limit is known, else a note that states the count.
fn reading(pot_id: &str, period: &Period, used: f64, now: Unix) -> Reading {
    let window = period.limit.map(|limit| Window {
        name: WINDOW.to_string(),
        used: used / limit,
        resets_at: Some(period.reset),
        length_secs: Some(period.reset.saturating_sub(period.start)),
        detail: Some(format!("{used:.1} of {limit} credits")),
    });
    let since = time::format_date(period.start);
    let note = format!("{used:.1} credits used since {since}, limit unknown");
    Reading {
        pot: pot_id.to_string(),
        observed_at: now,
        source: SOURCE.to_string(),
        estimate: period.estimate,
        note: window.is_none().then_some(note),
        windows: window.into_iter().collect(),
    }
}

/// The calibration stored for a pot, if there is one that can be used.
fn stored_calibration(pot: &Pot, ctx: &SourceCtx) -> Result<Option<Calibration>> {
    let stored: Option<Calibration> = ctx.store.read(&calibration_key(&pot.id))?;
    Ok(stored.filter(is_plausible))
}

impl Client for Kiro {
    /// Kiro, the IDE and the command-line client alike.
    fn kind(&self) -> ClientKind {
        ClientKind::Kiro
    }

    /// `kiro-cli`.
    fn program(&self) -> &'static str {
        "kiro-cli"
    }

    /// `KIRO_API_KEY`.
    fn account_env(&self) -> &'static [&'static str] {
        &["KIRO_API_KEY"]
    }

    /// `KIRO_SESSION_ID`, seen in the environment of a hook on 3.6.2.
    fn session_env(&self) -> Option<&'static str> {
        Some("KIRO_SESSION_ID")
    }

    /// Always true: the client has no variable that moves its directory.
    fn owns_session(&self, _pot: &Pot, _env: Env, _home: &Path) -> bool {
        true
    }

    /// The payload is read into a struct of exactly `session_id`, `cwd` and
    /// `hook_event_name`; the prompt and the tool input are skipped unread. A
    /// member of another type, or one that is empty, counts as absent.
    ///
    /// The event is named by `hook_event_name`; `event_arg` is only used when
    /// the payload has none. `SessionStart` and `AgentSpawn` are a session
    /// start, `UserPromptSubmit` a prompt, `PreToolUse`, `Stop` and
    /// `SessionEnd` themselves, and every other name, or none, is
    /// [`EventKind::Other`].
    fn parse_event(&self, event_arg: Option<&str>, payload: &str) -> Result<Event> {
        // The parser's own message can quote the payload, so it is not passed on.
        let unreadable =
            || Error::Client("kiro sent a hook payload that is not a JSON object".into());
        // A derived struct would also be read from a JSON array, member by member.
        if !payload.trim_start().starts_with('{') {
            return Err(unreadable());
        }
        let payload: Payload = serde_json::from_str(payload).map_err(|_| unreadable())?;
        let name = payload.hook_event_name.as_deref().or(event_arg);
        Ok(Event {
            client: ClientKind::Kiro,
            kind: name.map_or(EventKind::Other, event_kind),
            session_id: payload.session_id,
            cwd: payload.cwd.map(PathBuf::from),
        })
    }

    /// Tool calls only.
    fn can_block(&self, kind: EventKind) -> bool {
        kind == EventKind::PreToolUse
    }

    /// Context is the text itself on standard output, exit code 0. A block on
    /// a tool call is exit code 2 with the reason on standard error and
    /// nothing on standard output. A block on any other event cannot be
    /// enforced and is written as context: the block text first, then the
    /// context if there is one, a blank line apart.
    fn render(&self, event: &Event, decision: &Decision) -> HookOutput {
        match &decision.block {
            Some(reason) if self.can_block(event.kind) => HookOutput {
                stdout: String::new(),
                stderr: reason.clone(),
                exit: 2,
            },
            _ => HookOutput {
                stdout: as_context(decision),
                ..HookOutput::default()
            },
        }
    }

    /// The credits of the current period, from the session logs below the
    /// pot's directory and, when there is one, the calibration at
    /// [`calibration_key`].
    ///
    /// **The scan** covers `sessions/<workspace>/<session>/messages.jsonl`,
    /// two levels and no deeper. Listings are sorted, only regular files are
    /// opened, and no symbolic link inside `sessions` is followed. It is
    /// incremental: per log the cache at [`scan_key`] keeps size,
    /// modification time, the offset read so far and the usage entries found,
    /// and only bytes after the offset are read. A file that shrank or whose
    /// modification time went backwards is read from the start, and so is
    /// one that changed and has no newline right before the offset. A file
    /// that is gone keeps its usage entries and loses its offset. Entries
    /// older than the start of the month before the current one, or than the
    /// start of the current period where that lies further back, are
    /// forgotten. A line is parsed only if it
    /// contains `usage_summary`, and a line longer than 1 MiB is skipped to
    /// its newline without being held in memory.
    ///
    /// A last line without a newline is left for a later scan. It is read
    /// once and not again while the file keeps its size and its modification
    /// time, so a log whose writer died in the middle of a line costs the
    /// byte limit once and not on every scan. When such a line is already
    /// longer than 1 MiB the scan moves past what is there of it and passes
    /// over the rest when it arrives.
    ///
    /// A log that cannot be opened or read is skipped and tried again by the
    /// next scan; what earlier scans found in it still counts. A `sessions`
    /// directory or a workspace in it that cannot be listed is an error.
    ///
    /// The scan stops once it has read `ctx.max_bytes` new bytes and more are
    /// waiting. It then stores the cache with the offsets it reached and the
    /// answer is `Ok(None)`, so repeated calls finish the job in pieces. The
    /// limit is looked at between lines, so one call can exceed it by the
    /// rest of a line.
    ///
    /// **The reading** has one window named `month`:
    ///
    /// - With a calibration whose reset lies ahead, used credits are the
    ///   calibration's count plus the log entries written after it was
    ///   observed. Limit and reset are the calibration's, the period began
    ///   one calendar month before the reset, and it is not an estimate.
    /// - With a calibration whose reset has passed, the limit is still the
    ///   calibration's. The period starts at that reset advanced by whole
    ///   calendar months to the latest one not after now and ends a month
    ///   later; used credits are the log entries since its start, an estimate.
    /// - Without a calibration the period is the UTC calendar month, the
    ///   limit is the pot's `limit`, and the reading is an estimate.
    ///
    /// `used` is the count divided by the limit, `length_secs` the reset
    /// minus the period's start, and `detail` reads `199.4 of 10000 credits`.
    /// Without any limit the reading has no window and the note `199.4
    /// credits used since 2026-11-01, limit unknown`. The source is
    /// `kiro-sessions`.
    ///
    /// A reset that `/usage` printed is midnight UTC on the first of a month,
    /// so these periods are calendar months. A reset that is not on a month
    /// start keeps its distance from the start of its month in every period:
    /// the 15th stays the 15th. From the 29th on that distance can reach into
    /// the following month, and a period is then some days longer or shorter
    /// than a calendar month; periods still follow each other without a gap.
    ///
    /// `Ok(None)` when the pot's directory has no `sessions` and nothing is
    /// calibrated either. With a calibration and no `sessions` the reading is
    /// what the calibration says.
    fn read_usage(&self, pot: &Pot, ctx: &SourceCtx) -> Result<Option<Reading>> {
        let calibration = stored_calibration(pot, ctx)?;
        let limit = pot.limit.map(|limit| limit.amount);
        let period = period(calibration.as_ref(), limit, ctx.now);
        let sessions = clients::pot_home(pot, DEFAULT_HOME, ctx.home).join(SESSIONS_DIR);
        let horizon = forget_horizon(&period, ctx.now);
        let cache = match scan(&sessions, &scan_key(&pot.id), ctx, horizon)? {
            Scan::Complete(cache) => cache,
            Scan::Stopped => return Ok(None),
            Scan::NoLogs if calibration.is_none() => return Ok(None),
            Scan::NoLogs => ScanCache::default(),
        };
        let used = period.counted + cache.credits_since(period.add_from);
        Ok(Some(reading(&pot.id, &period, used, ctx.now)))
    }

    /// `kiro-cli chat --v2 --no-interactive /usage`, with nothing on standard
    /// input: the v2 engine prints the plan's count and ends.
    fn usage_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
        let args = ["chat", "--v2", "--no-interactive", "/usage"];
        Some(ExecPlan {
            program: self.program().to_string(),
            args: args.map(String::from).to_vec(),
            ..ExecPlan::default()
        })
    }

    /// `kiro-cli chat --list-models --format json`, which prints the models
    /// with their credit multiplier and asks no model anything.
    fn models_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
        let args = ["chat", "--list-models", "--format", "json"];
        Some(ExecPlan {
            program: self.program().to_string(),
            args: args.map(String::from).to_vec(),
            ..ExecPlan::default()
        })
    }

    /// The `models` of that JSON: `model_id`, with the multiplier and the
    /// unit as the note, and `default` in front for `default_model`.
    fn parse_models(&self, output: &str) -> Vec<clients::Model> {
        parse_model_list(output)
    }

    /// Store the [`Calibration`] found in the output at [`calibration_key`]
    /// and return the reading that [`Client::read_usage`] now gives. Text
    /// without usage is `Ok(None)` and stores nothing.
    fn absorb_usage(&self, pot: &Pot, output: &str, ctx: &SourceCtx) -> Result<Option<Reading>> {
        let Some(calibration) = parse_usage(output, ctx.now) else {
            return Ok(None);
        };
        ctx.store.write(&calibration_key(&pot.id), &calibration)?;
        self.read_usage(pot, ctx)
    }

    /// `kiro-cli chat --agent-engine v2 --no-interactive --wrap never`, the
    /// prompt on standard input, then:
    ///
    /// - read: `--trust-tools=fs_read,grep,glob` and the pot's `read_tools`
    /// - write: `--trust-tools=fs_read,fs_write,grep,glob` and the pot's
    ///   `read_tools`
    /// - full: `--trust-all-tools`
    ///
    /// then the pot's `args`, which the configuration keeps free of engine and
    /// trust flags. Without a terminal a tool that is not trusted is refused,
    /// not asked about. No variable is set or removed: the client has none
    /// that moves its directory.
    ///
    /// The usage page is read with `--v2` and a task is started with
    /// `--agent-engine v2`: both select the same engine, and each spelling is
    /// the one that was measured for its command.
    fn exec_plan(&self, pot: &Pot, mode: RunMode, prompt: &str, home: &Path) -> ExecPlan {
        let fixed = [
            "chat",
            "--agent-engine",
            "v2",
            "--no-interactive",
            "--wrap",
            "never",
        ];
        let mut args: Vec<String> = fixed.map(String::from).to_vec();
        args.push(trust_flag(mode, &pot.read_tools));
        args.extend(clients::pot_args(pot, home));
        ExecPlan {
            program: self.program().to_string(),
            args,
            stdin: Some(prompt.to_string()),
            ..ExecPlan::default()
        }
    }

    /// See [`Client::client_dirs`].
    fn client_dirs(&self, config: &Config, home: &Path) -> Vec<PathBuf> {
        client_dirs(config, home, cfg!(windows))
    }

    /// One [`HOOK_FILE`] in `hooks/` of each distinct directory of the
    /// configured Kiro pots, or of the default directory when there is none,
    /// with a `SessionStart` and a `UserPromptSubmit` hook that run
    /// `<exe> hook kiro`. A `PreToolUse` hook is added only when
    /// `unknown_profile` or `on_mismatch` is `block`, because it runs before
    /// every tool call.
    ///
    /// The command is quoted for a POSIX shell, and for `cmd.exe` on Windows,
    /// which was not measured. The file is ours alone: it is written whole,
    /// as pretty JSON, and gets no backup. With `remove` the content is
    /// empty, which `apply` takes as "delete", and a directory without the
    /// file gets no plan at all.
    fn install_plan(
        &self,
        config: &Config,
        exe: &Path,
        home: &Path,
        remove: bool,
    ) -> Result<Vec<FilePlan>> {
        let content = if remove {
            String::new()
        } else {
            let shell = hook_shell(cfg!(windows));
            let command = install::hook_command(exe, shell, ClientKind::Kiro, None)?;
            hook_file(&command, can_refuse(&config.settings))
        };
        let mut plans = Vec::new();
        for dir in client_dirs(config, home, cfg!(windows)) {
            let path = dir.join(HOOKS_DIR).join(HOOK_FILE);
            let before = install::read_text(&path)?;
            if remove && before.is_none() {
                continue;
            }
            plans.push(FilePlan {
                path,
                content: content.clone(),
                what: WHAT.to_string(),
                before,
                backup: false,
            });
        }
        Ok(plans)
    }
}

#[cfg(test)]
mod tests;
