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
mod tests {
    use std::io::Write;
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;
    use crate::store::Store;

    /// The text of the prompt in the fixtures; it must never show up anywhere.
    const PROMPT: &str = "Example prompt text";

    /// The session id the hook payloads carry.
    const SESSION: &str = "sess_0a1b2c3d-0000-4000-8000-000000000001";

    /// The directory the hook payloads name.
    const CWD: &str = "/home/example-user/src/example";

    /// What `/usage` printed on 3.6.2, colour codes removed.
    const USAGE_OUTPUT: &str = "Estimated Usage | resets on 2026-12-01 | KIRO POWER\n\
        Credits (199.37 of 10000 covered in plan), 2.0%\n\
        Overages: Enabled\n\
        Overages credits: 0.00 credits\n";

    /// The id of the pot in the fixtures.
    const POT: &str = "kiro-work";

    /// The limit the pot in the fixtures is configured with.
    const POT_LIMIT: f64 = 1000.0;

    /// The program the hook files call in the fixtures.
    const EXE: &str = "/usr/local/bin/tokendealer";

    /// The instant an RFC 3339 text names.
    fn at(text: &str) -> Unix {
        time::parse_rfc3339(text).unwrap()
    }

    /// The instant the tests call "now": late in November 2026.
    fn now() -> Unix {
        at("2026-11-28T12:00:00Z")
    }

    /// A configuration with these lines under `[settings]`, the profile
    /// `work`, and these pots.
    fn config(settings: &str, pots: &str) -> Config {
        let text =
            format!("version = 1\n[settings]\n{settings}\n[[profile]]\nname = \"work\"\n{pots}");
        Config::parse(&text).unwrap()
    }

    /// The configuration text of a Kiro pot with these extra lines.
    fn pot_text(id: &str, extra: &str) -> String {
        format!("[[pot]]\nid = \"{id}\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n{extra}\n")
    }

    /// The Kiro pot of the fixtures with these extra lines.
    fn pot_with(extra: &str) -> Pot {
        config("", &pot_text(POT, extra)).pots.remove(0)
    }

    /// The Kiro pot of the fixtures, with a limit of [`POT_LIMIT`] credits.
    fn pot() -> Pot {
        pot_with("limit = { amount = 1000, unit = \"credits\" }")
    }

    /// A hook payload the way the client sends it, with these extra members.
    fn payload(event: &str, extra: serde_json::Value) -> String {
        let mut payload = json!({"session_id": SESSION, "hook_event_name": event, "cwd": CWD});
        payload
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        payload.to_string()
    }

    /// The payload of a prompt event, prompt included.
    fn prompt_payload() -> String {
        payload("UserPromptSubmit", json!({"prompt": PROMPT}))
    }

    /// The payload of a tool event.
    fn tool_payload() -> String {
        let input = json!({"path": format!("{CWD}/note.txt"), "offset": null, "limit": null});
        payload(
            "PreToolUse",
            json!({"tool_name": "read_file", "tool_input": input}),
        )
    }

    /// An event of this kind, as `parse_event` would give it.
    fn event(kind: EventKind) -> Event {
        Event {
            client: ClientKind::Kiro,
            kind,
            session_id: Some(SESSION.to_string()),
            cwd: Some(PathBuf::from(CWD)),
        }
    }

    /// A decision with these texts.
    fn decision(block: Option<&str>, context: Option<&str>) -> Decision {
        Decision {
            block: block.map(str::to_string),
            context: context.map(str::to_string),
        }
    }

    /// A usage line of a session log without its newline, written at
    /// `timestamp`, with one credit summary per amount.
    fn usage_json(timestamp: &str, credits: &[f64]) -> String {
        let summaries: Vec<_> = credits
            .iter()
            .map(|usage| json!({"unit": "credit", "unitPlural": "credits", "usage": usage}))
            .collect();
        let status = if credits.is_empty() {
            "failed"
        } else {
            "success"
        };
        json!({
            "id": "db14fc99-0000-4000-8000-000000000001-usage",
            "timestamp": timestamp,
            "payload": {
                "type": "usage_summary",
                "promptTurnSummaries": summaries,
                "elapsedTime": 2244,
                "status": status,
                "executionId": "db14fc99-0000-4000-8000-000000000001",
            },
        })
        .to_string()
    }

    /// A complete usage line of one turn that cost `credits`.
    fn usage_line(timestamp: &str, credits: f64) -> String {
        format!("{}\n", usage_json(timestamp, &[credits]))
    }

    /// A complete log line that is not about usage.
    fn other_line(timestamp: &str) -> String {
        let payload = json!({"type": "assistant", "content": "Example answer"});
        format!(
            "{}\n",
            json!({"id": "db14fc99", "timestamp": timestamp, "payload": payload})
        )
    }

    /// A usage line of exactly `len` bytes without its newline: the real line
    /// with a member in front that holds nothing but padding.
    fn padded_usage_json(timestamp: &str, credits: f64, len: usize) -> String {
        let line = usage_json(timestamp, &[credits]);
        let member = |pad: usize| format!("{{\"pad\":\"{}\",", "x".repeat(pad));
        let pad = len - line.len() - member(0).len() + 1;
        let padded = format!("{}{}", member(pad), line.strip_prefix('{').unwrap());
        assert_eq!(padded.len(), len);
        padded
    }

    /// A machine with a home directory and a state directory, both empty.
    struct Machine {
        /// The home directory; it goes away with the machine.
        home: TempDir,
        /// The state directory, which lies outside the client's directory.
        store: Store,
    }

    impl Machine {
        /// A machine on which the client has never run.
        fn new() -> Self {
            let home = tempfile::tempdir().unwrap();
            let store = Store::open(&home.path().join("state")).unwrap();
            Self { home, store }
        }

        /// What an adapter may look at, at `now` and with this byte limit.
        fn ctx(&self, now: Unix, max_bytes: Option<u64>) -> SourceCtx<'_> {
            SourceCtx {
                store: &self.store,
                home: self.home.path(),
                now,
                max_bytes,
            }
        }

        /// The client's `sessions` directory.
        fn sessions(&self) -> PathBuf {
            self.home.path().join(DEFAULT_HOME).join(SESSIONS_DIR)
        }

        /// The path of a session's log, with its directory created.
        fn log(&self, workspace: &str, session: &str) -> PathBuf {
            let dir = self.sessions().join(workspace).join(session);
            fs::create_dir_all(&dir).unwrap();
            dir.join(LOG_FILE)
        }

        /// Write `content` as the log of a session and return its path.
        fn write_log(&self, workspace: &str, session: &str, content: &str) -> PathBuf {
            let path = self.log(workspace, session);
            fs::write(&path, content).unwrap();
            path
        }

        /// Store a calibration for the pot of the fixtures.
        fn calibrate(&self, calibration: &Calibration) {
            self.store
                .write(&calibration_key(POT), calibration)
                .unwrap();
        }

        /// What `read_usage` gives at `now` with this byte limit.
        fn read_at(&self, pot: &Pot, now: Unix, max_bytes: Option<u64>) -> Option<Reading> {
            Kiro.read_usage(pot, &self.ctx(now, max_bytes)).unwrap()
        }

        /// The reading of an unlimited scan at [`now`].
        fn read(&self, pot: &Pot) -> Reading {
            self.read_at(pot, now(), None).unwrap()
        }

        /// The share of the month the pot of the fixtures has used.
        fn used(&self) -> f64 {
            month(&self.read(&pot())).used
        }

        /// The scan cache as it is stored.
        fn cache(&self) -> ScanCache {
            self.store.read(&scan_key(POT)).unwrap().unwrap()
        }

        /// The file the scan cache is stored in.
        fn cache_file(&self) -> PathBuf {
            self.store.root().join("kiro").join("kiro-work.scan.json")
        }
    }

    /// The one window of a reading.
    fn month(reading: &Reading) -> &Window {
        assert_eq!(reading.windows.len(), 1);
        &reading.windows[0]
    }

    /// What the client counted on the evening of 27 November 2026, as
    /// [`USAGE_OUTPUT`] states it.
    fn calibration() -> Calibration {
        Calibration {
            used: 199.37,
            limit: 10_000.0,
            resets_at: at("2026-12-01T00:00:00Z"),
            observed_at: at("2026-11-27T23:00:00Z"),
        }
    }

    /// Set the modification time of a file.
    fn set_modified(path: &Path, time: SystemTime) {
        let file = File::options().append(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    /// The plans for a configuration, with the home directory given.
    fn plans(config: &Config, home: &Path, remove: bool) -> Vec<FilePlan> {
        Kiro.install_plan(config, Path::new(EXE), home, remove)
            .unwrap()
    }

    /// The triggers a planned hook file holds, in order.
    fn triggers(plan: &FilePlan) -> Vec<String> {
        let file: serde_json::Value = serde_json::from_str(&plan.content).unwrap();
        let hooks = file["hooks"].as_array().unwrap();
        hooks
            .iter()
            .map(|hook| hook["trigger"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_usage_output_gives_count_limit_and_reset() {
        let read = parse_usage(USAGE_OUTPUT, now()).unwrap();
        assert_eq!((read.used, read.limit), (199.37, 10_000.0));
        assert_eq!(read.resets_at, time::parse_date("2026-12-01").unwrap());
    }

    #[test]
    fn a_calibration_is_observed_at_the_time_it_was_parsed() {
        assert_eq!(parse_usage(USAGE_OUTPUT, now()).unwrap().observed_at, now());
    }

    #[test]
    fn a_number_with_thousands_separators_is_read_whole() {
        let output = USAGE_OUTPUT.replace("199.37 of 10000", "1,199.37 of 10,000");
        let read = parse_usage(&output, now()).unwrap();
        assert_eq!((read.used, read.limit), (1199.37, 10_000.0));
    }

    #[test]
    fn a_count_without_decimals_is_read() {
        let output = USAGE_OUTPUT.replace("199.37 of", "199 of");
        assert_eq!(parse_usage(&output, now()).unwrap().used, 199.0);
    }

    #[test]
    fn output_without_the_credits_line_is_no_usage() {
        let output = USAGE_OUTPUT.replace("Credits (", "Requests (");
        assert_eq!(parse_usage(&output, now()), None);
    }

    #[test]
    fn output_without_a_reset_date_is_no_usage() {
        let output = USAGE_OUTPUT.replace("resets on 2026-12-01", "resets soon");
        assert_eq!(parse_usage(&output, now()), None);
    }

    #[test]
    fn a_reset_date_that_does_not_exist_is_no_usage() {
        let output = USAGE_OUTPUT.replace("2026-12-01", "2026-13-01");
        assert_eq!(parse_usage(&output, now()), None);
    }

    #[test]
    fn a_limit_of_zero_is_no_usage() {
        let output = USAGE_OUTPUT.replace("of 10000", "of 0");
        assert_eq!(parse_usage(&output, now()), None);
    }

    #[test]
    fn a_count_that_is_not_plain_digits_is_no_usage() {
        for count in ["inf", "NaN", "1e3", "-5", ""] {
            let output = USAGE_OUTPUT.replace("199.37", count);
            assert_eq!(parse_usage(&output, now()), None, "{count:?}");
        }
    }

    #[test]
    fn a_usage_line_gives_its_time_and_its_credits() {
        let line = r#"{"id":"db14fc99-0000-4000-8000-000000000001-usage","timestamp":"2026-11-27T22:49:22.345Z","payload":{"type":"usage_summary","promptTurnSummaries":[{"unit":"credit","unitPlural":"credits","usage":0.1548172399668325}],"elapsedTime":2244,"status":"success","executionId":"db14fc99-0000-4000-8000-000000000001"}}"#;
        let expected = (at("2026-11-27T22:49:22Z"), 0.1548172399668325);
        assert_eq!(usage_of_line(line), Some(expected));
    }

    #[test]
    fn several_summaries_of_one_line_add_up() {
        let line = usage_json("2026-11-27T22:49:22.345Z", &[0.25, 0.5]);
        assert_eq!(usage_of_line(&line).unwrap().1, 0.25 + 0.5);
    }

    #[test]
    fn a_summary_in_another_unit_is_not_counted() {
        let line = usage_json("2026-11-27T22:49:22.345Z", &[0.25, 0.5]).replacen(
            "\"unit\":\"credit\"",
            "\"unit\":\"request\"",
            1,
        );
        assert_eq!(usage_of_line(&line).unwrap().1, 0.5);
    }

    #[test]
    fn a_negative_usage_is_not_counted() {
        let line = usage_json("2026-11-27T22:49:22.345Z", &[-0.25, 0.5]);
        assert_eq!(usage_of_line(&line).unwrap().1, 0.5);
    }

    #[test]
    fn a_usage_that_is_not_a_finite_number_is_not_counted() {
        let infinite = TurnSummary {
            unit: CREDIT_UNIT.to_string(),
            usage: f64::INFINITY,
        };
        assert!(!is_credit(&infinite));
        let not_a_number = TurnSummary {
            usage: f64::NAN,
            ..infinite
        };
        assert!(!is_credit(&not_a_number));
    }

    #[test]
    fn a_line_whose_amounts_add_up_past_what_a_number_holds_is_no_entry() {
        let line = usage_json("2026-11-27T22:49:22.345Z", &[1.7e308, 1.7e308]);
        assert_eq!(entry_of_line(line.as_bytes()), None);
    }

    #[test]
    fn a_failed_turn_adds_no_credits() {
        let line = usage_json("2026-11-27T22:49:22.345Z", &[]);
        assert_eq!(
            usage_of_line(&line),
            Some((at("2026-11-27T22:49:22Z"), 0.0))
        );
    }

    #[test]
    fn a_line_of_another_payload_type_is_no_usage() {
        // An answer that talks about usage summaries is still an answer.
        let line = usage_json("2026-11-27T22:49:22.345Z", &[0.25]).replace(
            "\"type\":\"usage_summary\"",
            "\"type\":\"assistant\",\"content\":\"usage_summary\"",
        );
        assert!(line.contains(USAGE_TYPE));
        assert_eq!(usage_of_line(&line), None);
    }

    #[test]
    fn a_line_that_is_not_json_is_no_usage() {
        let line = usage_json("2026-11-27T22:49:22.345Z", &[0.25]);
        let cut = &line[..line.len() - 1];
        assert_eq!(usage_of_line(cut), None);
    }

    #[test]
    fn a_usage_line_without_a_readable_timestamp_is_no_usage() {
        assert_eq!(usage_of_line(&usage_json("yesterday", &[0.25])), None);
    }

    #[test]
    fn a_pot_id_cannot_lead_a_state_key_out_of_the_kiro_directory() {
        assert_eq!(calibration_key("../x"), "kiro/.._x.calibration.json");
        assert_eq!(scan_key("../x"), "kiro/.._x.scan.json");
    }

    #[test]
    fn the_adapter_is_the_one_for_kiro_and_starts_kiro_cli() {
        assert_eq!(Kiro.kind(), ClientKind::Kiro);
        assert_eq!(Kiro.program(), "kiro-cli");
    }

    #[test]
    fn the_account_variable_is_the_api_key() {
        assert_eq!(Kiro.account_env(), ["KIRO_API_KEY"]);
    }

    #[test]
    fn a_session_is_named_by_the_session_id_variable() {
        assert_eq!(Kiro.session_env(), Some("KIRO_SESSION_ID"));
    }

    #[test]
    fn every_session_may_belong_to_every_kiro_pot() {
        let elsewhere = pot_with("home = \"~/.kiro-elsewhere\"");
        let env = |_: &str| Some("example".to_string());
        assert!(Kiro.owns_session(&elsewhere, &env, Path::new("/home/example-user")));
    }

    #[test]
    fn a_prompt_payload_becomes_a_prompt_event_with_session_and_directory() {
        let parsed = Kiro.parse_event(None, &prompt_payload()).unwrap();
        assert_eq!(parsed, event(EventKind::PromptSubmit));
    }

    #[test]
    fn a_session_start_payload_is_a_session_start() {
        let parsed = Kiro
            .parse_event(None, &payload("SessionStart", json!({})))
            .unwrap();
        assert_eq!(parsed.kind, EventKind::SessionStart);
    }

    #[test]
    fn an_agent_spawn_is_a_session_start() {
        let parsed = Kiro
            .parse_event(None, &payload("AgentSpawn", json!({})))
            .unwrap();
        assert_eq!(parsed.kind, EventKind::SessionStart);
    }

    #[test]
    fn a_tool_payload_is_a_tool_use() {
        let parsed = Kiro.parse_event(None, &tool_payload()).unwrap();
        assert_eq!(parsed, event(EventKind::PreToolUse));
    }

    #[test]
    fn a_stop_payload_is_a_stop() {
        let parsed = Kiro.parse_event(None, &payload("Stop", json!({}))).unwrap();
        assert_eq!(parsed.kind, EventKind::Stop);
    }

    #[test]
    fn a_session_end_payload_is_a_session_end() {
        let ended = payload("SessionEnd", json!({"reason": "client_disconnect"}));
        let parsed = Kiro.parse_event(None, &ended).unwrap();
        assert_eq!(parsed, event(EventKind::SessionEnd));
    }

    #[test]
    fn an_event_name_that_is_not_listed_is_another_event() {
        let parsed = Kiro
            .parse_event(None, &payload("PostToolUse", json!({})))
            .unwrap();
        assert_eq!(parsed.kind, EventKind::Other);
    }

    #[test]
    fn the_event_name_of_the_payload_wins_over_the_command_line() {
        let parsed = Kiro.parse_event(Some("Stop"), &prompt_payload()).unwrap();
        assert_eq!(parsed.kind, EventKind::PromptSubmit);
    }

    #[test]
    fn the_command_line_names_the_event_when_the_payload_does_not() {
        let unnamed = json!({"session_id": SESSION, "cwd": CWD}).to_string();
        let parsed = Kiro.parse_event(Some("PreToolUse"), &unnamed).unwrap();
        assert_eq!(parsed, event(EventKind::PreToolUse));
    }

    #[test]
    fn an_event_nobody_names_is_another_event() {
        let unnamed = json!({"session_id": SESSION, "cwd": CWD}).to_string();
        let parsed = Kiro.parse_event(None, &unnamed).unwrap();
        assert_eq!(parsed.kind, EventKind::Other);
    }

    #[test]
    fn a_member_of_the_wrong_type_counts_as_absent() {
        let odd = json!({
            "session_id": 42,
            "cwd": {"path": CWD},
            "hook_event_name": ["UserPromptSubmit"],
        });
        let parsed = Kiro.parse_event(None, &odd.to_string()).unwrap();
        assert_eq!(
            (parsed.session_id, parsed.cwd, parsed.kind),
            (None, None, EventKind::Other)
        );
    }

    #[test]
    fn an_empty_member_counts_as_absent() {
        let empty = json!({"session_id": "", "cwd": "", "hook_event_name": "Stop"});
        let parsed = Kiro.parse_event(None, &empty.to_string()).unwrap();
        assert_eq!((parsed.session_id, parsed.cwd), (None, None));
    }

    #[test]
    fn a_payload_that_is_a_json_array_is_refused() {
        // Three texts in the order of the members: only the shape is wrong.
        let array = json!([SESSION, CWD, "UserPromptSubmit"]).to_string();
        let refused = Kiro.parse_event(None, &array);
        assert!(matches!(refused, Err(Error::Client(_))));
    }

    #[test]
    fn a_payload_that_is_not_json_is_a_client_error() {
        for text in ["", "null", PROMPT, "{\"session_id\":"] {
            let refused = Kiro.parse_event(Some("Stop"), text);
            assert!(matches!(refused, Err(Error::Client(_))), "{text:?}");
        }
    }

    #[test]
    fn the_debug_form_of_an_event_does_not_hold_the_prompt() {
        let parsed = Kiro.parse_event(None, &prompt_payload()).unwrap();
        assert!(!format!("{parsed:?}").contains(PROMPT));
    }

    #[test]
    fn no_error_about_a_payload_quotes_the_prompt() {
        let whole = prompt_payload();
        let broken = [
            PROMPT.to_string(),
            json!([PROMPT]).to_string(),
            whole[..whole.len() - 1].to_string(),
            whole.replace("\"prompt\":", "\"prompt\" "),
            format!("{{\"session_id\":\"{PROMPT}\",\"session_id\":\"{PROMPT}\"}}"),
        ];
        for text in broken {
            let error = Kiro.parse_event(None, &text).unwrap_err();
            assert!(!error.to_string().contains(PROMPT), "{error}");
            assert!(!format!("{error:?}").contains(PROMPT), "{error:?}");
        }
    }

    #[test]
    fn only_a_tool_call_can_be_refused() {
        let kinds = [
            EventKind::SessionStart,
            EventKind::PromptSubmit,
            EventKind::PreToolUse,
            EventKind::Stop,
            EventKind::SessionEnd,
            EventKind::Other,
        ];
        let refusable: Vec<_> = kinds
            .into_iter()
            .filter(|&kind| Kiro.can_block(kind))
            .collect();
        assert_eq!(refusable, [EventKind::PreToolUse]);
    }

    #[test]
    fn a_decision_that_changes_nothing_is_no_output_and_exit_code_zero() {
        for kind in [EventKind::PromptSubmit, EventKind::PreToolUse] {
            let output = Kiro.render(&event(kind), &Decision::nothing());
            assert_eq!(output, HookOutput::default());
        }
    }

    #[test]
    fn context_is_the_text_itself_on_standard_output() {
        let said = decision(None, Some("Example context"));
        let output = Kiro.render(&event(EventKind::SessionStart), &said);
        let expected = HookOutput {
            stdout: "Example context".to_string(),
            stderr: String::new(),
            exit: 0,
        };
        assert_eq!(output, expected);
    }

    #[test]
    fn a_block_on_a_tool_call_is_exit_code_two_with_the_reason_on_standard_error() {
        let refused = decision(Some("Example reason"), None);
        let output = Kiro.render(&event(EventKind::PreToolUse), &refused);
        assert_eq!((output.exit, output.stderr.as_str()), (2, "Example reason"));
    }

    #[test]
    fn a_block_on_a_tool_call_writes_nothing_to_standard_output() {
        let refused = decision(Some("Example reason"), Some("Example context"));
        let output = Kiro.render(&event(EventKind::PreToolUse), &refused);
        assert_eq!(output.stdout, "");
    }

    #[test]
    fn a_block_on_a_prompt_is_written_as_context() {
        let refused = decision(Some("Example reason"), None);
        let output = Kiro.render(&event(EventKind::PromptSubmit), &refused);
        let expected = HookOutput {
            stdout: "Example reason".to_string(),
            stderr: String::new(),
            exit: 0,
        };
        assert_eq!(output, expected);
    }

    #[test]
    fn a_block_that_cannot_be_enforced_comes_before_the_context() {
        let both = decision(Some("Example reason"), Some("Example context"));
        let output = Kiro.render(&event(EventKind::PromptSubmit), &both);
        assert_eq!(output.stdout, "Example reason\n\nExample context");
    }

    #[test]
    fn the_usage_command_is_the_v2_usage_page_without_input() {
        let plan = Kiro.usage_command(&pot(), Path::new("/home/example-user"));
        let expected = ExecPlan {
            program: "kiro-cli".to_string(),
            args: ["chat", "--v2", "--no-interactive", "/usage"]
                .map(String::from)
                .to_vec(),
            ..ExecPlan::default()
        };
        assert_eq!(plan, Some(expected));
    }

    #[test]
    fn the_model_list_names_each_model_with_its_multiplier_and_the_default() {
        // As kiro-cli 3.6.2 printed it, shortened to three models.
        let output = r#"{"models":[{"model_name":"auto","description":"Models chosen by task","model_id":"auto","context_window_tokens":1000000,"rate_multiplier":1.0,"rate_unit":"Credit"},{"model_name":"claude-sonnet-5.5","model_id":"claude-sonnet-5.5","rate_multiplier":1.3,"rate_unit":"Credit"},{"model_name":"no id"}],"default_model":"auto"}"#;
        let models = Kiro.parse_models(output);
        let named: Vec<(&str, Option<&str>)> = models
            .iter()
            .map(|model| (model.id.as_str(), model.note.as_deref()))
            .collect();
        assert_eq!(
            named,
            [
                ("auto", Some("default, 1x credits")),
                ("claude-sonnet-5.5", Some("1.3x credits"))
            ]
        );
        assert!(Kiro.parse_models("not json").is_empty());
        let trailing = format!("{output}\nSome line the client adds.\n");
        assert_eq!(Kiro.parse_models(&trailing).len(), 2);
    }

    #[test]
    fn the_model_list_is_asked_for_as_json_without_a_prompt() {
        let plan = Kiro.models_command(&pot(), Path::new("/home/x")).unwrap();
        assert_eq!(plan.args, ["chat", "--list-models", "--format", "json"]);
        assert_eq!(plan.stdin, None);
    }

    #[test]
    fn a_read_task_trusts_the_tools_that_read() {
        let plan = Kiro.exec_plan(&pot(), RunMode::Read, PROMPT, Path::new("/home/x"));
        let expected = [
            "chat",
            "--agent-engine",
            "v2",
            "--no-interactive",
            "--wrap",
            "never",
            "--trust-tools=fs_read,grep,glob",
        ];
        assert_eq!(
            (plan.program.as_str(), plan.args),
            ("kiro-cli", expected.map(String::from).to_vec())
        );
    }

    #[test]
    fn a_write_task_also_trusts_the_tool_that_writes() {
        let plan = Kiro.exec_plan(&pot(), RunMode::Write, PROMPT, Path::new("/home/x"));
        assert_eq!(
            plan.args.last().map(String::as_str),
            Some("--trust-tools=fs_read,fs_write,grep,glob")
        );
    }

    #[test]
    fn the_read_tools_of_a_pot_are_trusted_in_read_and_write_mode() {
        let pot =
            pot_with("read_tools = [\"@example-tracker/get_issue\", \"@example-tracker/search\"]");
        let home = Path::new("/home/x");
        let read = Kiro.exec_plan(&pot, RunMode::Read, PROMPT, home);
        assert!(
            read.args.contains(
                &"--trust-tools=fs_read,grep,glob,@example-tracker/get_issue,@example-tracker/search"
                    .to_string()
            )
        );
        let write = Kiro.exec_plan(&pot, RunMode::Write, PROMPT, home);
        assert!(write.args.contains(
            &"--trust-tools=fs_read,fs_write,grep,glob,@example-tracker/get_issue,@example-tracker/search"
                .to_string()
        ));
        let full = Kiro.exec_plan(&pot, RunMode::Full, PROMPT, home);
        assert!(full.args.contains(&"--trust-all-tools".to_string()));
    }

    #[test]
    fn a_full_task_trusts_every_tool() {
        let plan = Kiro.exec_plan(&pot(), RunMode::Full, PROMPT, Path::new("/home/x"));
        assert_eq!(
            plan.args.last().map(String::as_str),
            Some("--trust-all-tools")
        );
    }

    #[test]
    fn the_prompt_of_a_task_goes_to_standard_input_and_nowhere_else() {
        let plan = Kiro.exec_plan(&pot(), RunMode::Read, PROMPT, Path::new("/home/x"));
        assert_eq!(plan.stdin.as_deref(), Some(PROMPT));
        assert!(!plan.args.iter().any(|arg| arg.contains(PROMPT)));
    }

    #[test]
    fn the_arguments_of_the_pot_follow_the_trust_flag_with_the_home_filled_in() {
        let home = Path::new("/home/example-user");
        let with_args = pot_with("args = [\"--agent\", \"~/agents/example.json\"]");
        let plan = Kiro.exec_plan(&with_args, RunMode::Read, PROMPT, home);
        let agent = home
            .join("agents/example.json")
            .to_string_lossy()
            .into_owned();
        let trust = trust_flag(RunMode::Read, &[]);
        let expected = [trust.as_str(), "--agent", agent.as_str()];
        assert_eq!(plan.args[6..], expected.map(String::from));
    }

    #[test]
    fn a_task_sets_and_removes_no_variable() {
        let with_env = pot_with("env = { EXAMPLE_VARIABLE = \"1\" }");
        let plan = Kiro.exec_plan(&with_env, RunMode::Full, PROMPT, Path::new("/home/x"));
        assert!(plan.env.is_empty() && plan.env_remove.is_empty());
    }

    #[test]
    fn hook_commands_are_written_for_a_posix_shell_and_for_cmd_on_windows() {
        assert_eq!(hook_shell(false), Shell::Posix);
        assert_eq!(hook_shell(true), Shell::Cmd);
    }

    #[test]
    fn without_a_kiro_pot_the_hook_file_goes_to_the_default_directory() {
        let home = tempfile::tempdir().unwrap();
        let planned = plans(&config("", ""), home.path(), false);
        let paths: Vec<_> = planned.iter().map(|plan| plan.path.clone()).collect();
        assert_eq!(paths, [home.path().join(".kiro/hooks/tokendealer.json")]);
    }

    #[test]
    fn each_distinct_directory_of_the_kiro_pots_gets_one_hook_file() {
        let home = tempfile::tempdir().unwrap();
        let pots = [
            pot_text("kiro-work", "when_env = { EXAMPLE_ACCOUNT = \"work\" }"),
            pot_text("kiro-other", "home = \"~/.kiro-other\""),
            pot_text("kiro-private", "when_env = { EXAMPLE_ACCOUNT = \"\" }"),
        ];
        let planned = plans(&config("", &pots.concat()), home.path(), false);
        let paths: Vec<_> = planned.iter().map(|plan| plan.path.clone()).collect();
        let expected = [".kiro", ".kiro-other"]
            .map(|dir| home.path().join(dir).join(HOOKS_DIR).join(HOOK_FILE));
        assert_eq!(paths, expected);
    }

    #[test]
    fn on_windows_two_spellings_of_one_directory_are_one_directory() {
        let pots = [
            pot_text(
                "kiro-work",
                "home = \"~/.kiro-work\"\nwhen_env = { EXAMPLE_ACCOUNT = \"work\" }",
            ),
            pot_text(
                "kiro-again",
                "home = \"~/.Kiro-Work\"\nwhen_env = { EXAMPLE_ACCOUNT = \"\" }",
            ),
        ];
        let config = config("", &pots.concat());
        let home = Path::new("/home/example-user");
        assert_eq!(client_dirs(&config, home, true), [home.join(".kiro-work")]);
        assert_eq!(client_dirs(&config, home, false).len(), 2);
    }

    #[test]
    fn the_hook_file_holds_a_session_start_and_a_prompt_hook_as_pretty_json() {
        let home = tempfile::tempdir().unwrap();
        let planned = plans(&config("", ""), home.path(), false);
        let expected = r#"{
  "version": "v1",
  "hooks": [
    {
      "name": "tokendealer: session start",
      "trigger": "SessionStart",
      "action": {
        "type": "command",
        "command": "/usr/local/bin/tokendealer hook kiro"
      }
    },
    {
      "name": "tokendealer: prompt",
      "trigger": "UserPromptSubmit",
      "action": {
        "type": "command",
        "command": "/usr/local/bin/tokendealer hook kiro"
      }
    }
  ]
}
"#;
        assert_eq!(planned[0].content, expected);
    }

    #[test]
    fn the_command_reads_back_from_the_file_as_the_shell_has_to_get_it() {
        let home = tempfile::tempdir().unwrap();
        let exe = Path::new("/home/example-user/my tools/tokendealer");
        let planned = Kiro
            .install_plan(&config("", ""), exe, home.path(), false)
            .unwrap();
        let file: serde_json::Value = serde_json::from_str(&planned[0].content).unwrap();
        let shell = hook_shell(cfg!(windows));
        let expected = install::hook_command(exe, shell, ClientKind::Kiro, None).unwrap();
        for hook in file["hooks"].as_array().unwrap() {
            assert_eq!(hook["action"]["command"], expected.as_str());
        }
    }

    #[test]
    fn settings_that_never_refuse_get_no_tool_hook() {
        let home = tempfile::tempdir().unwrap();
        let settings = "unknown_profile = \"ask\"\non_mismatch = \"warn\"";
        let planned = plans(&config(settings, ""), home.path(), false);
        assert_eq!(triggers(&planned[0]), ["SessionStart", "UserPromptSubmit"]);
    }

    #[test]
    fn blocking_an_unknown_profile_adds_the_tool_hook() {
        let home = tempfile::tempdir().unwrap();
        let settings = "unknown_profile = \"block\"\non_mismatch = \"ignore\"";
        let planned = plans(&config(settings, ""), home.path(), false);
        let expected = ["SessionStart", "UserPromptSubmit", "PreToolUse"];
        assert_eq!(triggers(&planned[0]), expected);
    }

    #[test]
    fn blocking_a_mismatch_adds_the_tool_hook() {
        let home = tempfile::tempdir().unwrap();
        let settings = "unknown_profile = \"ignore\"\non_mismatch = \"block\"";
        let planned = plans(&config(settings, ""), home.path(), false);
        let expected = ["SessionStart", "UserPromptSubmit", "PreToolUse"];
        assert_eq!(triggers(&planned[0]), expected);
    }

    #[test]
    fn the_tool_hook_is_named_and_runs_the_same_command() {
        let content = hook_file("tokendealer hook kiro", true);
        let file: serde_json::Value = serde_json::from_str(&content).unwrap();
        let expected = json!({
            "name": "tokendealer: tool use",
            "trigger": "PreToolUse",
            "action": {"type": "command", "command": "tokendealer hook kiro"},
        });
        assert_eq!(file["hooks"][2], expected);
    }

    #[test]
    fn a_plan_for_a_missing_file_has_nothing_before_and_asks_for_no_backup() {
        let home = tempfile::tempdir().unwrap();
        let planned = plans(&config("", ""), home.path(), false);
        assert_eq!((&planned[0].before, planned[0].backup), (&None, false));
    }

    #[test]
    fn a_plan_carries_the_content_the_file_has() {
        let home = tempfile::tempdir().unwrap();
        let hooks = home.path().join(DEFAULT_HOME).join(HOOKS_DIR);
        fs::create_dir_all(&hooks).unwrap();
        fs::write(hooks.join(HOOK_FILE), "{\"version\":\"v1\",\"hooks\":[]}\n").unwrap();
        let planned = plans(&config("", ""), home.path(), false);
        let before = planned[0].before.as_deref();
        assert_eq!(before, Some("{\"version\":\"v1\",\"hooks\":[]}\n"));
    }

    #[test]
    fn what_a_plan_is_for_is_said_in_one_line() {
        let home = tempfile::tempdir().unwrap();
        let planned = plans(&config("", ""), home.path(), false);
        assert!(!planned[0].what.is_empty() && !planned[0].what.contains('\n'));
    }

    #[test]
    fn an_applied_plan_is_planned_unchanged_the_next_time() {
        let home = tempfile::tempdir().unwrap();
        let first = plans(&config("", ""), home.path(), false);
        assert!(install::apply(&first[0], now()).unwrap().changed);
        let second = plans(&config("", ""), home.path(), false);
        assert_eq!(second[0].before.as_ref(), Some(&second[0].content));
        assert_eq!(second[0].content, first[0].content);
    }

    #[test]
    fn removing_plans_an_empty_file_which_apply_deletes() {
        let home = tempfile::tempdir().unwrap();
        let installed = plans(&config("", ""), home.path(), false);
        install::apply(&installed[0], now()).unwrap();
        let removal = plans(&config("", ""), home.path(), true);
        assert_eq!(
            (removal[0].content.as_str(), removal[0].backup),
            ("", false)
        );
        assert_eq!(removal[0].before.as_ref(), Some(&installed[0].content));
        assert!(install::apply(&removal[0], now()).unwrap().changed);
        assert!(!installed[0].path.exists());
    }

    #[test]
    fn removing_where_no_hook_file_is_plans_nothing() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(plans(&config("", ""), home.path(), true), []);
    }

    #[test]
    fn one_calendar_month_before_a_january_reset_is_the_first_of_december() {
        let before = month_before(at("2027-01-01T00:00:00Z"));
        assert_eq!(before, at("2026-12-01T00:00:00Z"));
    }

    #[test]
    fn a_reset_inside_a_month_keeps_its_day_and_hour_a_month_earlier() {
        let before = month_before(at("2026-12-15T12:00:00Z"));
        assert_eq!(before, at("2026-11-15T12:00:00Z"));
    }

    #[test]
    fn a_passed_reset_on_a_month_start_gives_the_calendar_month_of_now() {
        let around = period_around(at("2026-09-01T00:00:00Z"), now());
        assert_eq!(
            around,
            (time::month_start(now()), time::next_month_start(now()))
        );
    }

    #[test]
    fn a_passed_reset_is_advanced_to_the_latest_one_that_is_not_after_now() {
        let reset = at("2026-09-15T00:00:00Z");
        let (november, december) = (at("2026-11-15T00:00:00Z"), at("2026-12-15T00:00:00Z"));
        assert_eq!(
            period_around(reset, november - 1).0,
            at("2026-10-15T00:00:00Z")
        );
        assert_eq!(period_around(reset, november), (november, december));
        assert_eq!(period_around(reset, december - 1), (november, december));
    }

    #[test]
    fn periods_of_a_reset_late_in_a_month_follow_each_other_without_a_gap() {
        let reset = at("2026-01-31T00:00:00Z");
        let mut start = reset;
        for _ in 0..24 {
            let (found, end) = period_around(reset, start);
            assert_eq!(found, start, "{}", time::format_date(start));
            assert_eq!(period_around(reset, end - 1), (start, end));
            start = end;
        }
        // Two years of periods end two years after the first reset.
        assert_eq!(start, at("2028-01-31T00:00:00Z"));
    }

    #[test]
    fn a_pot_without_sessions_and_without_a_calibration_has_no_reading() {
        let machine = Machine::new();
        assert_eq!(machine.read_at(&pot(), now(), None), None);
    }

    #[test]
    fn without_a_calibration_the_credits_of_the_utc_month_count_against_the_limit_of_the_pot() {
        let machine = Machine::new();
        let lines = [
            usage_line("2026-11-01T00:00:00.000Z", 0.25),
            other_line("2026-11-02T08:00:00.000Z"),
            usage_line("2026-11-27T22:49:22.345Z", 0.5),
        ];
        machine.write_log("workspace-a", "sess_1", &lines.concat());
        assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
    }

    #[test]
    fn without_a_calibration_an_entry_of_the_month_before_is_not_counted() {
        let machine = Machine::new();
        let lines = [
            usage_line("2026-10-31T23:59:59.999Z", 0.25),
            usage_line("2026-11-01T00:00:00.000Z", 0.5),
        ];
        machine.write_log("workspace-a", "sess_1", &lines.concat());
        assert_eq!(machine.used(), 0.5 / POT_LIMIT);
    }

    #[test]
    fn without_a_calibration_the_window_is_the_calendar_month_and_an_estimate() {
        let machine = Machine::new();
        machine.write_log("workspace-a", "sess_1", "");
        let reading = machine.read(&pot());
        let (start, reset) = (at("2026-11-01T00:00:00Z"), at("2026-12-01T00:00:00Z"));
        assert_eq!(month(&reading).resets_at, Some(reset));
        assert_eq!(month(&reading).length_secs, Some(reset - start));
        assert!(reading.estimate);
    }

    #[test]
    fn a_reading_names_its_pot_its_source_its_time_and_the_month_window() {
        let machine = Machine::new();
        machine.write_log("workspace-a", "sess_1", "");
        let reading = machine.read(&pot());
        let named = (
            reading.pot.as_str(),
            reading.source.as_str(),
            reading.observed_at,
        );
        assert_eq!(named, (POT, "kiro-sessions", now()));
        assert_eq!(
            (month(&reading).name.as_str(), &reading.note),
            ("month", &None)
        );
    }

    #[test]
    fn the_detail_states_the_count_with_one_decimal_and_a_whole_limit_without() {
        let machine = Machine::new();
        machine.write_log(
            "workspace-a",
            "sess_1",
            &usage_line("2026-11-27T22:49:22.345Z", 199.37),
        );
        let reading = machine.read(&pot());
        assert_eq!(
            month(&reading).detail.as_deref(),
            Some("199.4 of 1000 credits")
        );
    }

    #[test]
    fn without_any_limit_the_reading_is_a_note_and_no_window() {
        let machine = Machine::new();
        machine.write_log(
            "workspace-a",
            "sess_1",
            &usage_line("2026-11-27T22:49:22.345Z", 199.37),
        );
        let reading = machine.read(&pot_with(""));
        let note = "199.4 credits used since 2026-11-01, limit unknown";
        assert_eq!(
            (reading.windows.len(), reading.note.as_deref()),
            (0, Some(note))
        );
        assert!(reading.estimate);
    }

    #[test]
    fn entries_written_after_a_calibration_are_added_to_its_count() {
        let machine = Machine::new();
        machine.calibrate(&calibration());
        machine.write_log(
            "workspace-a",
            "sess_1",
            &usage_line("2026-11-27T23:00:01.000Z", 2.0),
        );
        assert_eq!(machine.used(), (199.37 + 2.0) / 10_000.0);
    }

    #[test]
    fn entries_written_before_or_at_the_observation_are_in_the_calibration_already() {
        let machine = Machine::new();
        machine.calibrate(&calibration());
        let lines = [
            usage_line("2026-11-27T22:49:22.345Z", 0.25),
            usage_line("2026-11-27T23:00:00.999Z", 0.5),
        ];
        machine.write_log("workspace-a", "sess_1", &lines.concat());
        assert_eq!(machine.used(), 199.37 / 10_000.0);
    }

    #[test]
    fn a_calibration_that_still_holds_gives_its_own_limit_reset_and_month() {
        let machine = Machine::new();
        machine.calibrate(&calibration());
        machine.write_log("workspace-a", "sess_1", "");
        let reading = machine.read(&pot());
        let (start, reset) = (at("2026-11-01T00:00:00Z"), at("2026-12-01T00:00:00Z"));
        let window = month(&reading);
        assert_eq!(
            (window.resets_at, window.length_secs),
            (Some(reset), Some(reset - start))
        );
        assert_eq!(window.detail.as_deref(), Some("199.4 of 10000 credits"));
        assert!(!reading.estimate);
    }

    #[test]
    fn after_the_reset_of_a_calibration_the_logs_count_from_the_new_period_on() {
        let machine = Machine::new();
        machine.calibrate(&Calibration {
            resets_at: at("2026-10-01T00:00:00Z"),
            observed_at: at("2026-09-27T23:00:00Z"),
            ..calibration()
        });
        let lines = [
            usage_line("2026-10-31T23:59:59.000Z", 0.25),
            usage_line("2026-11-01T00:00:00.000Z", 0.5),
        ];
        machine.write_log("workspace-a", "sess_1", &lines.concat());
        // Neither the old count nor the limit of the pot: the plan's limit.
        assert_eq!(machine.used(), 0.5 / 10_000.0);
    }

    #[test]
    fn after_the_reset_of_a_calibration_the_period_is_the_one_around_now_and_an_estimate() {
        let machine = Machine::new();
        machine.calibrate(&Calibration {
            resets_at: at("2026-10-01T00:00:00Z"),
            observed_at: at("2026-09-27T23:00:00Z"),
            ..calibration()
        });
        machine.write_log("workspace-a", "sess_1", "");
        let reading = machine.read(&pot());
        let (start, reset) = (at("2026-11-01T00:00:00Z"), at("2026-12-01T00:00:00Z"));
        let window = month(&reading);
        assert_eq!(
            (window.resets_at, window.length_secs),
            (Some(reset), Some(reset - start))
        );
        assert!(reading.estimate);
    }

    #[test]
    fn a_stored_calibration_without_a_limit_is_not_used() {
        let machine = Machine::new();
        machine.calibrate(&Calibration {
            limit: 0.0,
            ..calibration()
        });
        machine.write_log(
            "workspace-a",
            "sess_1",
            &usage_line("2026-11-27T23:00:01.000Z", 2.0),
        );
        assert_eq!(machine.used(), 2.0 / POT_LIMIT);
    }

    #[test]
    fn a_stored_calibration_with_a_time_outside_the_calendar_is_not_used() {
        let machine = Machine::new();
        machine.calibrate(&Calibration {
            resets_at: i64::MAX,
            ..calibration()
        });
        machine.write_log("workspace-a", "sess_1", "");
        assert!(machine.read(&pot()).estimate);
    }

    #[test]
    fn a_log_is_only_read_from_where_the_last_scan_stopped() {
        let machine = Machine::new();
        let (first, changed) = (
            usage_line("2026-11-27T10:00:00.000Z", 0.25),
            usage_line("2026-11-27T10:00:00.000Z", 0.75),
        );
        assert_eq!(first.len(), changed.len());
        let path = machine.write_log("workspace-a", "sess_1", &first);
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
        // A scan from the start would now find 0.75 where it found 0.25.
        let added = usage_line("2026-11-27T11:00:00.000Z", 0.5);
        fs::write(&path, format!("{changed}{added}")).unwrap();
        assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
    }

    #[test]
    fn a_log_that_shrank_is_read_from_the_start() {
        let machine = Machine::new();
        let lines = [
            usage_line("2026-11-27T10:00:00.000Z", 0.25),
            usage_line("2026-11-27T11:00:00.000Z", 0.5),
        ];
        let path = machine.write_log("workspace-a", "sess_1", &lines.concat());
        assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
        fs::write(&path, usage_line("2026-11-27T12:00:00.000Z", 2.0)).unwrap();
        assert_eq!(machine.used(), 2.0 / POT_LIMIT);
    }

    #[test]
    fn a_log_whose_modification_time_went_backwards_is_read_from_the_start() {
        let machine = Machine::new();
        let (first, replaced) = (
            usage_line("2026-11-27T10:00:00.000Z", 0.25),
            usage_line("2026-11-27T10:00:00.000Z", 0.75),
        );
        assert_eq!(first.len(), replaced.len());
        let path = machine.write_log("workspace-a", "sess_1", &first);
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
        let written = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, replaced).unwrap();
        set_modified(&path, written - Duration::from_secs(3_600));
        assert_eq!(machine.used(), 0.75 / POT_LIMIT);
    }

    #[test]
    fn a_log_that_is_gone_keeps_its_usage_and_drops_its_offset() {
        let machine = Machine::new();
        let first = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        let second = usage_line("2026-11-27T11:00:00.000Z", 0.5);
        machine.write_log("workspace-a", "sess_1", &first);
        machine.write_log("workspace-a", "sess_2", &second);
        assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
        fs::remove_dir_all(machine.sessions().join("workspace-a/sess_1")).unwrap();
        assert_eq!(machine.used(), (0.5 + 0.25) / POT_LIMIT);
        let gone = &machine.cache().files["workspace-a/sess_1"];
        assert!(gone.gone);
        assert_eq!((gone.size, gone.offset, gone.modified), (0, 0, 0));
        assert_eq!(gone.entries.len(), 1);
    }

    #[test]
    fn the_usage_of_a_gone_log_is_forgotten_with_its_month() {
        let machine = Machine::new();
        machine.write_log(
            "workspace-a",
            "sess_1",
            &usage_line("2026-11-10T10:00:00.000Z", 1.0),
        );
        machine.write_log("workspace-a", "sess_2", "");
        machine.read_at(&pot(), now(), None);
        fs::remove_dir_all(machine.sessions().join("workspace-a/sess_1")).unwrap();
        machine.read_at(&pot(), now(), None);
        assert!(machine.cache().files.contains_key("workspace-a/sess_1"));
        // Two months on, November lies before what any period needs.
        machine.read_at(&pot(), at("2027-01-15T12:00:00Z"), None);
        let cached: Vec<_> = machine.cache().files.into_keys().collect();
        assert_eq!(cached, ["workspace-a/sess_2"]);
    }

    #[test]
    fn a_log_that_was_moved_to_another_name_is_counted_once() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        machine.write_log("workspace-a", "sess_1", &line);
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
        let (from, to) = (
            machine.sessions().join("workspace-a/sess_1"),
            machine.sessions().join("workspace-b/sess_1"),
        );
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::rename(&from, &to).unwrap();
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
        assert!(machine.cache().files["workspace-a/sess_1"].gone);
    }

    #[test]
    fn a_gone_log_that_turns_up_again_is_counted_once() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        machine.write_log("workspace-a", "sess_1", &line);
        machine.write_log("workspace-a", "sess_2", "");
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
        let dir = machine.sessions().join("workspace-a/sess_1");
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
        machine.write_log("workspace-a", "sess_1", &line);
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    }

    #[test]
    fn a_log_written_anew_with_a_later_time_and_more_bytes_is_read_from_the_start() {
        let machine = Machine::new();
        let first = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        let path = machine.write_log("workspace-a", "sess_1", &first);
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
        let written = fs::metadata(&path).unwrap().modified().unwrap();
        // Another log in its place, restored from a backup or rewritten: its
        // first line is longer, so a newline does not end where the old one
        // ended.
        let replaced = format!(
            "{}{}",
            usage_line("2026-11-27T11:00:00.000Z", 0.5),
            usage_line("2026-11-27T12:00:00.000Z", 0.125)
        );
        fs::write(&path, replaced).unwrap();
        set_modified(&path, written + Duration::from_secs(10));
        assert_eq!(machine.used(), (0.5 + 0.125) / POT_LIMIT);
    }

    #[test]
    fn the_entries_of_a_period_that_began_two_months_back_are_kept() {
        let machine = Machine::new();
        // A reset on the 31st, which has passed: the periods run from the
        // 31st of one month to about the 31st of the next, so the period of
        // the 1st of March began on the 31st of January.
        machine.calibrate(&Calibration {
            used: 0.0,
            limit: 1000.0,
            resets_at: at("2027-01-31T00:00:00Z"),
            observed_at: at("2027-01-01T00:00:00Z"),
        });
        let log = format!(
            "{}{}",
            usage_line("2027-01-31T10:00:00.000Z", 1.0),
            usage_line("2027-02-15T10:00:00.000Z", 2.0)
        );
        machine.write_log("workspace-a", "sess_1", &log);
        let now = at("2027-03-01T12:00:00Z");
        let credits = || month(&machine.read_at(&pot(), now, None).unwrap()).used * 1000.0;
        assert!((credits() - 3.0).abs() < 1e-9, "{}", credits());
        // A second look reads the cache, which must still hold January.
        assert!((credits() - 3.0).abs() < 1e-9, "{}", credits());
    }

    #[test]
    fn a_last_line_without_a_newline_waits_for_the_next_scan() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        let path = machine.write_log("workspace-a", "sess_1", line.trim_end());
        assert_eq!(machine.used(), 0.0);
        File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"\n")
            .unwrap();
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    }

    #[test]
    fn an_unfinished_last_line_is_charged_to_the_byte_limit_once_and_not_on_every_scan() {
        let machine = Machine::new();
        let unfinished = usage_json("2026-11-27T10:00:00.000Z", &[0.25]);
        machine.write_log("workspace-a", "sess_1", &unfinished);
        let line = usage_line("2026-11-27T11:00:00.000Z", 0.5);
        machine.write_log("workspace-b", "sess_1", &line);
        // The limit is used up by the unfinished line of the first log.
        let limit = Some(unfinished.len() as u64);
        assert_eq!(machine.read_at(&pot(), now(), limit), None);
        let reading = machine.read_at(&pot(), now(), limit).unwrap();
        assert_eq!(month(&reading).used, 0.5 / POT_LIMIT);
    }

    #[test]
    fn an_unfinished_last_line_is_read_again_once_its_log_has_changed() {
        let machine = Machine::new();
        let unfinished = usage_json("2026-11-27T10:00:00.000Z", &[0.25]);
        let path = machine.write_log("workspace-a", "sess_1", &unfinished);
        assert_eq!(machine.used(), 0.0);
        assert_eq!(machine.used(), 0.0);
        let next = usage_line("2026-11-27T11:00:00.000Z", 0.5);
        fs::write(&path, format!("{unfinished}\n{next}")).unwrap();
        assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
    }

    #[test]
    fn an_unfinished_last_line_longer_than_one_mebibyte_is_passed_over_like_a_long_line() {
        let machine = Machine::new();
        let endless = "x".repeat(MAX_LINE_BYTES + 1);
        machine.write_log("workspace-a", "sess_1", &endless);
        machine.read(&pot());
        let record = &machine.cache().files["workspace-a/sess_1"];
        assert_eq!(record.offset, endless.len() as u64);
    }

    #[test]
    fn one_endless_unfinished_line_does_not_keep_a_bounded_scan_from_the_logs_after_it() {
        let machine = Machine::new();
        let endless = "x".repeat(MAX_LINE_BYTES + 1);
        machine.write_log("workspace-a", "sess_1", &endless);
        let line = usage_line("2026-11-27T11:00:00.000Z", 0.5);
        machine.write_log("workspace-b", "sess_1", &line);
        // A limit below the endless line: the first scan spends it there.
        let limit = Some(MAX_LINE_BYTES as u64);
        assert_eq!(machine.read_at(&pot(), now(), limit), None);
        let reading = machine.read_at(&pot(), now(), limit).unwrap();
        assert_eq!(month(&reading).used, 0.5 / POT_LIMIT);
    }

    #[test]
    fn what_follows_an_endless_line_up_to_its_newline_is_not_a_line_of_its_own() {
        let machine = Machine::new();
        let endless = "x".repeat(MAX_LINE_BYTES + 1);
        let path = machine.write_log("workspace-a", "sess_1", &endless);
        machine.read(&pot());
        // The line ends at last, and its end reads as usage like any line.
        let end = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        let next = usage_line("2026-11-27T11:00:00.000Z", 0.5);
        fs::write(&path, format!("{endless}{end}{next}")).unwrap();
        assert_eq!(machine.used(), 0.5 / POT_LIMIT);
    }

    #[cfg(unix)]
    #[test]
    fn a_log_that_cannot_be_read_is_skipped_and_keeps_what_was_known_of_it() {
        use std::os::unix::fs::PermissionsExt;
        let machine = Machine::new();
        let line = |credits| usage_line("2026-11-27T10:00:00.000Z", credits);
        let locked = machine.write_log("workspace-a", "sess_1", &line(0.25));
        machine.write_log("workspace-b", "sess_1", &line(0.5));
        assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
        // Nobody may read the first log any more, the user who runs the
        // tests included; a later log has gained a line meanwhile.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        machine.write_log("workspace-c", "sess_1", &line(1.0));
        assert_eq!(machine.used(), (0.25 + 0.5 + 1.0) / POT_LIMIT);
    }

    #[cfg(unix)]
    #[test]
    fn a_log_that_could_not_be_read_is_tried_again_by_the_next_scan() {
        use std::os::unix::fs::PermissionsExt;
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        let locked = machine.write_log("workspace-a", "sess_1", &line);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(machine.used(), 0.0);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    }

    #[test]
    fn a_line_is_counted_once_however_often_the_log_is_scanned() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        machine.write_log("workspace-a", "sess_1", &line);
        let scans = [machine.used(), machine.used(), machine.used()];
        assert_eq!(scans, [0.25 / POT_LIMIT; 3]);
    }

    #[test]
    fn entries_older_than_the_month_before_the_current_one_are_forgotten() {
        let machine = Machine::new();
        let lines = [
            usage_line("2026-09-30T23:59:59.000Z", 0.25),
            usage_line("2026-10-01T00:00:00.000Z", 0.5),
        ];
        machine.write_log("workspace-a", "sess_1", &lines.concat());
        machine.read(&pot());
        let kept = Entry {
            at: at("2026-10-01T00:00:00Z"),
            credits: 0.5,
        };
        assert_eq!(machine.cache().files["workspace-a/sess_1"].entries, [kept]);
    }

    #[test]
    fn a_turn_without_credits_takes_no_room_in_the_cache() {
        let machine = Machine::new();
        let failed = format!("{}\n", usage_json("2026-11-27T10:00:00.000Z", &[]));
        machine.write_log("workspace-a", "sess_1", &failed);
        machine.read(&pot());
        assert_eq!(machine.cache().files["workspace-a/sess_1"].entries, []);
    }

    #[test]
    fn a_line_of_exactly_one_mebibyte_is_still_read() {
        let machine = Machine::new();
        let long = padded_usage_json("2026-11-27T10:00:00.000Z", 0.25, MAX_LINE_BYTES);
        machine.write_log("workspace-a", "sess_1", &format!("{long}\n"));
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    }

    #[test]
    fn a_line_longer_than_one_mebibyte_is_skipped_and_the_next_one_is_read() {
        let machine = Machine::new();
        let long = padded_usage_json("2026-11-27T10:00:00.000Z", 0.25, MAX_LINE_BYTES + 1);
        // Only its length keeps the line out: it reads as usage like any other.
        assert_eq!(usage_of_line(&long).unwrap().1, 0.25);
        let next = usage_line("2026-11-27T11:00:00.000Z", 0.5);
        machine.write_log("workspace-a", "sess_1", &format!("{long}\n{next}"));
        assert_eq!(machine.used(), 0.5 / POT_LIMIT);
    }

    #[test]
    fn lines_that_say_nothing_about_usage_are_passed_over() {
        let machine = Machine::new();
        let lines = [
            other_line("2026-11-27T09:00:00.000Z"),
            "not json at all\n".to_string(),
            "\n".to_string(),
            usage_line("2026-11-27T10:00:00.000Z", 0.25),
        ];
        machine.write_log("workspace-a", "sess_1", &lines.concat());
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    }

    #[test]
    fn a_scan_that_reaches_the_byte_limit_gives_no_reading_and_stores_how_far_it_came() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        machine.write_log("workspace-a", "sess_1", &line.repeat(3));
        let one_line = line.len() as u64;
        assert_eq!(machine.read_at(&pot(), now(), Some(one_line)), None);
        assert_eq!(machine.cache().files["workspace-a/sess_1"].offset, one_line);
    }

    #[test]
    fn repeated_scans_within_the_byte_limit_finish_the_job_in_pieces() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        let lines = 3;
        machine.write_log("workspace-a", "sess_1", &line.repeat(lines));
        let limit = Some(line.len() as u64);
        let mut calls = 1;
        let reading = loop {
            if let Some(reading) = machine.read_at(&pot(), now(), limit) {
                break reading;
            }
            calls += 1;
        };
        assert_eq!(calls, lines);
        assert_eq!(month(&reading).used, (0.25 + 0.25 + 0.25) / POT_LIMIT);
    }

    #[test]
    fn the_byte_limit_holds_for_all_logs_together() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        machine.write_log("workspace-a", "sess_1", &line);
        machine.write_log("workspace-b", "sess_1", &line);
        let limit = Some(line.len() as u64);
        assert_eq!(machine.read_at(&pot(), now(), limit), None);
        let reading = machine.read_at(&pot(), now(), limit).unwrap();
        assert_eq!(month(&reading).used, (0.25 + 0.25) / POT_LIMIT);
    }

    #[test]
    fn a_byte_limit_that_is_not_reached_does_not_keep_the_reading_back() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        machine.write_log("workspace-a", "sess_1", &line);
        let reading = machine.read_at(&pot(), now(), Some(line.len() as u64));
        assert_eq!(month(&reading.unwrap()).used, 0.25 / POT_LIMIT);
    }

    #[test]
    fn logs_are_scanned_in_the_order_of_their_names() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        let names = ["h", "g", "f", "e", "d", "c", "b", "a"];
        for workspace in names {
            machine.write_log(workspace, "sess_1", &line);
        }
        machine.read_at(&pot(), now(), Some(line.len() as u64));
        let cache = machine.cache();
        let read: Vec<_> = cache
            .files
            .iter()
            .filter(|(_, record)| record.offset > 0)
            .collect();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].0, "a/sess_1");
    }

    #[test]
    fn only_logs_two_levels_below_sessions_are_read() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        let path = machine.write_log("workspace-a", "sess_1", &line);
        let session = path.parent().unwrap();
        fs::write(session.parent().unwrap().join(LOG_FILE), &line).unwrap();
        fs::create_dir(session.join("deeper")).unwrap();
        fs::write(session.join("deeper").join(LOG_FILE), &line).unwrap();
        fs::write(machine.sessions().join(LOG_FILE), &line).unwrap();
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    }

    #[cfg(unix)]
    #[test]
    fn a_log_that_is_a_symbolic_link_is_not_read() {
        let machine = Machine::new();
        let real = machine.home.path().join("elsewhere.jsonl");
        fs::write(&real, usage_line("2026-11-27T10:00:00.000Z", 0.25)).unwrap();
        std::os::unix::fs::symlink(&real, machine.log("workspace-a", "sess_1")).unwrap();
        assert_eq!(machine.used(), 0.0);
    }

    #[cfg(unix)]
    #[test]
    fn a_session_directory_that_is_a_symbolic_link_is_not_entered() {
        let machine = Machine::new();
        let real = machine.home.path().join("elsewhere");
        fs::create_dir(&real).unwrap();
        fs::write(
            real.join(LOG_FILE),
            usage_line("2026-11-27T10:00:00.000Z", 0.25),
        )
        .unwrap();
        let workspace = machine.sessions().join("workspace-a");
        fs::create_dir_all(&workspace).unwrap();
        std::os::unix::fs::symlink(&real, workspace.join("sess_1")).unwrap();
        assert_eq!(machine.used(), 0.0);
    }

    #[test]
    fn a_scan_cache_that_cannot_be_read_is_built_again_from_the_logs() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        machine.write_log("workspace-a", "sess_1", &line);
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
        fs::write(machine.cache_file(), "{ not a cache").unwrap();
        assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    }

    /// How many usage entries a heavy user's cache holds: far more than fit
    /// below the megabyte a state file was once bound to.
    const HEAVY_ENTRIES: usize = 50_000;

    #[test]
    fn a_scan_cache_of_fifty_thousand_usage_entries_is_read_back_and_not_scanned_again() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        // Spread over a few logs, as a month of sessions would be.
        let per_log = HEAVY_ENTRIES / 5;
        for session in 0..5 {
            machine.write_log(
                "workspace-a",
                &format!("sess_{session}"),
                &line.repeat(per_log),
            );
        }
        let pot = pot_with("limit = { amount = 100000, unit = \"credits\" }");
        let used = HEAVY_ENTRIES as f64 * 0.25 / 100_000.0;
        assert_eq!(month(&machine.read(&pot)).used, used);
        let cache = machine.cache();
        let entries = cache.files.values().map(|file| file.entries.len());
        assert_eq!(entries.sum::<usize>(), HEAVY_ENTRIES);
        assert!(fs::metadata(machine.cache_file()).unwrap().len() > 1024 * 1024);
        // A scan that may read no new byte answers only when the cache told
        // it that every log has been read to its end.
        let again = machine.read_at(&pot, now(), Some(0));
        assert_eq!(again.map(|reading| month(&reading).used), Some(used));
    }

    #[test]
    fn a_scan_that_finds_nothing_new_does_not_write_the_cache_again() {
        let machine = Machine::new();
        let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
        machine.write_log("workspace-a", "sess_1", &line);
        machine.read(&pot());
        let long_ago = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        set_modified(&machine.cache_file(), long_ago);
        machine.read(&pot());
        let modified = fs::metadata(machine.cache_file())
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(modified, long_ago);
    }

    #[test]
    fn absorbing_usage_stores_the_calibration_for_the_pot() {
        let machine = Machine::new();
        Kiro.absorb_usage(&pot(), USAGE_OUTPUT, &machine.ctx(now(), None))
            .unwrap();
        let stored: Option<Calibration> = machine.store.read(&calibration_key(POT)).unwrap();
        assert_eq!(stored, parse_usage(USAGE_OUTPUT, now()));
    }

    #[test]
    fn absorbing_usage_returns_the_reading_that_follows_from_it() {
        let machine = Machine::new();
        machine.write_log("workspace-a", "sess_1", "");
        let ctx = machine.ctx(now(), None);
        let absorbed = Kiro.absorb_usage(&pot(), USAGE_OUTPUT, &ctx).unwrap();
        assert_eq!(absorbed, Kiro.read_usage(&pot(), &ctx).unwrap());
        let reading = absorbed.unwrap();
        assert_eq!(month(&reading).used, 199.37 / 10_000.0);
        assert!(!reading.estimate);
    }

    #[test]
    fn a_calibration_gives_a_reading_where_the_client_has_no_sessions_yet() {
        let machine = Machine::new();
        let ctx = machine.ctx(now(), None);
        let reading = Kiro
            .absorb_usage(&pot(), USAGE_OUTPUT, &ctx)
            .unwrap()
            .unwrap();
        assert_eq!(month(&reading).used, 199.37 / 10_000.0);
    }

    #[test]
    fn absorbing_text_without_usage_gives_nothing_and_stores_nothing() {
        let machine = Machine::new();
        machine.write_log("workspace-a", "sess_1", "");
        let ctx = machine.ctx(now(), None);
        let absorbed = Kiro
            .absorb_usage(&pot(), "error: not logged in\n", &ctx)
            .unwrap();
        assert_eq!(absorbed, None);
        let stored: Option<Calibration> = machine.store.read(&calibration_key(POT)).unwrap();
        assert_eq!(stored, None);
    }
}
