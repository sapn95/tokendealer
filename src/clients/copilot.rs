//! GitHub Copilot CLI.
//!
//! Measured on Copilot CLI 1.0.117.
//!
//! **Hooks** are files in `hooks/` of the client's directory (`~/.copilot`, or
//! `COPILOT_HOME`):
//! `{"version":1,"hooks":{"userPromptSubmitted":[{"type":"command","bash":"…","powershell":"…","timeoutSec":5}]}}`
//! with events such as `sessionStart`, `userPromptSubmitted`, `preToolUse`,
//! `agentStop` and `sessionEnd`. The client runs the `bash` command on macOS
//! and Linux and the `powershell` command on Windows. A hook gets JSON on
//! standard input, for example
//! `{"sessionId":"…","timestamp":1795821794452,"cwd":"…","prompt":"…"}`;
//! a session start carries the first prompt as `initialPrompt`, and a tool
//! call adds `toolName` and `toolArgs`. The payload does not name its event,
//! so the hook command does. Only `sessionId` and `cwd` are read here, never
//! the prompt. A hook answers with JSON on standard output and exit code 0:
//!
//! - context, on a prompt: `{"additionalContext":"<text>"}`
//! - refuse a tool call:
//!   `{"permissionDecision":"deny","permissionDecisionReason":"<text>"}`
//!
//! A prompt cannot be refused. A tool hook that fails denies the call; one
//! that times out lets it run.
//!
//! What a `sessionStart` hook answers does not reach the model. In an event
//! log of 1.0.117 the `additionalContext` of a `userPromptSubmitted` hook
//! turns up in the transformed prompt, and that of the `sessionStart` hook
//! of the same session in no other event; that hook also ended only after
//! the first prompt had been written. `copilot help hooks` agrees:
//! "userPromptSubmitted and postToolUse hooks can add `additionalContext` for
//! the model". So nothing is said on session start, no session-start hook is
//! installed, and what a session has to be told is told with its first
//! prompt.
//!
//! **Usage** is in the event log of each session:
//! `session-state/<session id>/events.jsonl`, one JSON object per line. The
//! running totals of a session are in lines such as
//! `{"type":"session.usage_checkpoint","timestamp":"2026-11-27T23:23:14.551Z","data":{"totalNanoAiu":80388000,"totalPremiumRequests":1}}`
//! and, at the end,
//! `{"type":"session.shutdown","data":{"accountingSnapshot":{"totalNanoAiu":80388000.0,"totalPremiumRequestCost":1.0}}}`.
//! A billion nano units are one AI credit. The checkpoint is written once a
//! turn has ended. Until then each call of a model within the turn has a line
//! of its own, such as
//! `{"type":"session.usage_record","timestamp":"2026-11-27T23:23:02.118Z","data":{"usage":{"initiator":"user","cost":1.0,"copilotUsage":{"totalNanoAiu":80388000}}}}`
//! where `initiator` is `user` for the call a prompt started and `agent` for
//! the calls the assistant made on its own. In nine real sessions the units
//! of the records added up to the checkpoint exactly, and the `cost` of the
//! records with the initiator `user` to its premium requests; each of those
//! sessions had one prompt. Every other line (`user.message`,
//! `assistant.message`, `hook.start`, `session.start`) carries conversation
//! text and can be long. The logs only know the sessions of this machine, so
//! a reading from them is an estimate.
//!
//! **Without a terminal** the client runs as `copilot` with the prompt on
//! standard input.
//!
//! **A trap worth knowing.** A `COPILOT_HOME` without a sign-in of its own
//! does not stop the client: it answered with another GitHub sign-in found on
//! the machine. A pot that must use one account should say so with `require`.
//! A directory that is signed in has a `config.json` that names the account
//! in a line such as
//! `"loggedInUsers":[{"host":"https://github.com","login":"example-work-login","kind":"githubDotCom"}]`,
//! so a pot proves its account with a `require` entry on the `config.json` of
//! its directory that contains the login.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::clients::{
    Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput, RunMode,
    SourceCtx, pot_args, pot_home, same_dir,
};
use crate::config::{Config, Limit, OnMismatch, Pot, Settings, Unit, UnknownProfile};
use crate::error::{Error, Result};
use crate::install::{self, Shell};
use crate::paths::Env;
use crate::quota::{Reading, Window};
use crate::time::{self, Unix};

/// The adapter for GitHub Copilot CLI.
pub struct Copilot;

/// The client's directory when neither the pot nor `COPILOT_HOME` names one.
pub const DEFAULT_HOME: &str = ".copilot";

/// The name of the hook file `install` writes into the client's `hooks/`.
pub const HOOK_FILE: &str = "tokendealer.json";

/// Nano units per AI credit.
pub const NANO_PER_CREDIT: f64 = 1_000_000_000.0;

/// The variable that moves the client's directory. [`Client::dir_env`] hands
/// it out, and that is where a reader of the variable asks for it.
const HOME_ENV: &str = "COPILOT_HOME";

/// The variable through which the client hands the id of a session to the
/// shell commands its agent runs; see [`Client::session_env`].
const SESSION_ENV: &str = "COPILOT_AGENT_SESSION_ID";

/// The variables a handed-over task starts without; see
/// [`Client::account_env`]. Most of them choose an account, a host or
/// another model provider. Two are here for a reason of their own, each
/// taken from `copilot help environment`:
///
/// - `COPILOT_PROVIDERS_CONFIG` is the "path of the custom model providers
///   file", and a providers file wins over `COPILOT_PROVIDER_BASE_URL`. It
///   chooses the provider, and with it the account that pays, exactly like
///   the `COPILOT_PROVIDER_*` variables in front of it.
/// - `COPILOT_ALLOW_ALL` allows "all tools to run automatically without
///   confirmation", and set to exactly `true` it also trusts the working
///   directory, "which loads that directory's skills, plugins, MCP servers,
///   and hooks, including hooks that run shell commands". Read and write
///   mode rest on the client refusing what no flag allows. A task that
///   inherited this variable would not be held to its mode, so it is removed
///   although it chooses no account.
const ACCOUNT_ENV: [&str; 13] = [
    "COPILOT_GITHUB_TOKEN",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    HOME_ENV,
    "GH_HOST",
    "COPILOT_GH_HOST",
    "COPILOT_PROVIDER_BASE_URL",
    "COPILOT_PROVIDER_TYPE",
    "COPILOT_PROVIDER_API_KEY",
    "COPILOT_PROVIDER_API_KEY_COMMAND",
    "COPILOT_PROVIDER_BEARER_TOKEN",
    "COPILOT_PROVIDERS_CONFIG",
    ALLOW_ALL_ENV,
];

/// The variable that lets every tool run without asking; see
/// [`Client::mode_env`].
const ALLOW_ALL_ENV: &str = "COPILOT_ALLOW_ALL";

/// The client's name for the start of a session.
const SESSION_START: &str = "sessionStart";

/// The client's name for a prompt the user sent.
const PROMPT_SUBMITTED: &str = "userPromptSubmitted";

/// The client's name for a tool call that is about to happen.
const PRE_TOOL_USE: &str = "preToolUse";

/// The client's event names and what each one means here. The hook file names
/// the event on the command line, and [`Client::parse_event`] reads it back
/// through this table.
const EVENTS: [(&str, EventKind); 5] = [
    (SESSION_START, EventKind::SessionStart),
    (PROMPT_SUBMITTED, EventKind::PromptSubmit),
    (PRE_TOOL_USE, EventKind::PreToolUse),
    ("agentStop", EventKind::Stop),
    ("sessionEnd", EventKind::SessionEnd),
];

/// Seconds the client waits for one of our hooks. A hook answers within
/// milliseconds; the bound only keeps a stuck one from holding up a prompt.
const HOOK_TIMEOUT_SECS: u64 = 5;

/// What a planned hook file is for, in one line for the user.
const HOOK_FILE_PURPOSE: &str = "hooks that let GitHub Copilot CLI call tokendealer";

/// The directory below the client's own that holds one directory per session.
const SESSION_STATE: &str = "session-state";

/// The event log inside a session's directory.
const EVENT_LOG: &str = "events.jsonl";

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
const MAX_LINE_BYTES: u64 = 1024 * 1024;

/// Where a reading from the event logs says it comes from.
const SOURCE: &str = "copilot-sessions";

/// The name of the one window a Copilot pot has.
const WINDOW: &str = "month";

/// The running totals of one session.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Totals {
    /// When the totals were last written.
    pub at: Unix,
    /// AI credits so far.
    pub credits: f64,
    /// Premium requests so far.
    pub requests: f64,
}

/// The totals one line of an event log states: `totalNanoAiu` and
/// `totalPremiumRequests` of a `session.usage_checkpoint`, or `totalNanoAiu`
/// and `totalPremiumRequestCost` of the `accountingSnapshot` in a
/// `session.shutdown`. Any other line, a line that is not JSON, a line that
/// lacks one of the two numbers or states a negative one, and a line without
/// a readable timestamp are `None`.
pub fn totals_of_line(line: &str) -> Option<Totals> {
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
struct Call {
    /// When the record was written.
    at: Unix,
    /// The nano units the call used.
    nano: f64,
    /// The premium requests the call counts as.
    requests: f64,
}

/// The call one line of an event log records: `usage.copilotUsage.totalNanoAiu`
/// of a `session.usage_record` as its units, and `usage.cost` as its premium
/// requests when `usage.initiator` is `user`. A call of any other initiator
/// is no premium request, whatever its cost. Any other line, a line that is
/// not JSON, a record without its units, a record of the user without its
/// cost, a negative number and a line without a readable timestamp are
/// `None`.
fn call_of_line(line: &str) -> Option<Call> {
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
enum Stated {
    /// The running totals of the session, from a checkpoint or a shutdown.
    Totals(Totals),
    /// One call of a model, from a usage record.
    Call(Call),
}

/// The store key of a pot's scan cache.
pub fn scan_key(pot_id: &str) -> String {
    format!("copilot/{}.scan.json", crate::store::safe_name(pot_id))
}

/// What is read of a hook payload: the session and its directory. The prompt,
/// the first prompt of a session and the arguments of a tool call are not
/// declared, so they are skipped without ever becoming a value.
#[derive(Deserialize)]
struct Payload {
    /// The client's id for the session.
    #[serde(default, rename = "sessionId", deserialize_with = "text_or_absent")]
    session_id: Option<String>,
    /// The directory the session works in.
    #[serde(default, deserialize_with = "text_or_absent")]
    cwd: Option<String>,
}

/// Read a member of a hook payload that should be text. Anything else, `null`
/// included, counts as absent instead of failing the whole payload, and so
/// does empty text: it names neither a session nor a directory.
fn text_or_absent<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(text) if !text.is_empty() => Some(text),
        _ => None,
    })
}

/// The kind of event a hook command line names. A name the table does not
/// have, and no name at all, is an event nothing acts on.
fn event_kind(event_arg: Option<&str>) -> EventKind {
    let named = |name: &str| {
        let known = EVENTS
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name));
        known.map(|(_, kind)| *kind)
    };
    event_arg.and_then(named).unwrap_or(EventKind::Other)
}

/// The error for a payload that cannot be read. It says nothing about the
/// payload itself, which holds the user's prompt.
fn unreadable_payload() -> Error {
    Error::Client("the hook payload of copilot is not a JSON object".to_string())
}

/// What a decision has to say to the assistant in words: the reason of a
/// block first, because it explains why tool calls are refused, then the
/// context, one below the other. `None` when it has neither.
fn spoken(decision: &Decision) -> Option<String> {
    let parts: Vec<&str> = [&decision.block, &decision.context]
        .into_iter()
        .filter_map(|part| part.as_deref())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// The directory a session's client works with: what `variable` names, which
/// is the client's [`Client::dir_env`], or [`DEFAULT_HOME`] below the home
/// directory when it is unset or empty.
fn session_home(variable: Option<&str>, env: Env, home: &Path) -> PathBuf {
    match variable.and_then(env).filter(|value| !value.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => home.join(DEFAULT_HOME),
    }
}

/// The tool flags that hold a handed-over task to what `mode` allows.
fn mode_flags(mode: RunMode) -> &'static [&'static str] {
    match mode {
        RunMode::Read => &["--deny-tool=shell", "--deny-tool=write"],
        RunMode::Write => &["--allow-tool=write", "--deny-tool=shell"],
        RunMode::Full => &["--allow-all-tools"],
    }
}

/// The directories that get a hook file: that of every configured Copilot
/// pot, each once and in the order of the file, or the default directory when
/// no pot is configured for the client.
fn hook_dirs(config: &Config, home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let pots = config
        .pots
        .iter()
        .filter(|pot| pot.client == ClientKind::Copilot);
    for pot in pots {
        let dir = pot_home(pot, DEFAULT_HOME, home);
        if !dirs
            .iter()
            .any(|known| same_dir(known, &dir, cfg!(windows)))
        {
            dirs.push(dir);
        }
    }
    if dirs.is_empty() {
        dirs.push(home.join(DEFAULT_HOME));
    }
    dirs
}

/// The models named in `copilot help config`: the lines `- "name"` that
/// follow the entry for `model`, up to the first line that is not one.
fn parse_model_list(output: &str) -> Vec<crate::clients::Model> {
    let mut lines = output
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("`model`:"));
    if lines.next().is_none() {
        return Vec::new();
    }
    lines
        .map(str::trim)
        .take_while(|line| line.starts_with("- \""))
        .filter_map(|line| {
            let id = line.strip_prefix("- \"")?.strip_suffix('"')?;
            (!id.is_empty()).then(|| crate::clients::Model {
                id: id.to_string(),
                note: None,
            })
        })
        .collect()
}

/// The events the hook file asks for. The prompt is where a session is told
/// things. A tool hook runs before every tool call, and one that fails
/// denies the call, so it is installed only where a setting can refuse
/// something: a prompt cannot be refused, a tool call can.
///
/// The start of a session is not among them. The client does not pass what
/// a session-start hook answers on to the model (see the module doc), so a
/// hook there could tell the session nothing, and what it was given to say
/// would count as said.
fn hook_events(settings: &Settings) -> Vec<&'static str> {
    let mut events = vec![PROMPT_SUBMITTED];
    let refuses = settings.unknown_profile == UnknownProfile::Block
        || settings.on_mismatch == OnMismatch::Block;
    if refuses {
        events.push(PRE_TOOL_USE);
    }
    events
}

/// One entry of the hook file: the command that reports `event`, written for
/// both shells. Both are always written, whatever system this runs on: the
/// client runs `bash` on macOS and Linux and `powershell` on Windows, and a
/// file that has both is right on each of them.
fn hook_entry(exe: &Path, event: &str) -> Result<Value> {
    let command = |shell| install::hook_command(exe, shell, ClientKind::Copilot, Some(event));
    Ok(json!({
        "type": "command",
        "bash": command(Shell::Posix)?,
        "powershell": command(Shell::PowerShell)?,
        "timeoutSec": HOOK_TIMEOUT_SECS,
    }))
}

/// The whole content of the hook file: pretty JSON with a final newline, so
/// that a person can read it and a diff of it stays small.
fn hook_file(settings: &Settings, exe: &Path) -> Result<String> {
    let mut hooks = serde_json::Map::new();
    for event in hook_events(settings) {
        hooks.insert(event.to_string(), json!([hook_entry(exe, event)?]));
    }
    let file = json!({ "version": 1, "hooks": hooks });
    // The alternate form of a JSON value is its pretty form, two spaces deep.
    Ok(format!("{file:#}\n"))
}

/// The plan for the hook file of one client directory, or `None` when there
/// is nothing to do: a removal of a file that is not there.
fn hook_plan(dir: &Path, content: &str) -> Result<Option<FilePlan>> {
    let path = dir.join("hooks").join(HOOK_FILE);
    let before = install::read_text(&path)?;
    if content.is_empty() && before.is_none() {
        return Ok(None);
    }
    Ok(Some(FilePlan {
        path,
        content: content.to_string(),
        what: HOOK_FILE_PURPOSE.to_string(),
        before,
        // The file is ours alone, so nothing in it is worth keeping.
        backup: false,
    }))
}

/// What a scan remembers between two calls, so that the next one reads only
/// what was written since. It can be deleted at any time: the next scan
/// builds it again from the logs.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Cache {
    /// One entry per event log, by the name of its session's directory.
    logs: BTreeMap<String, LogState>,
}

/// How far one event log has been read and what was found in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
struct LogState {
    /// The size of the file when it was last looked at.
    size: u64,
    /// Its modification time then, in whole seconds.
    modified: Unix,
    /// How many bytes from the start have been dealt with. Always the start
    /// of a line, except inside a long one.
    offset: u64,
    /// Whether `offset` stands inside a line longer than [`MAX_LINE_BYTES`]:
    /// what follows, up to the next newline, belongs to it and is passed over.
    in_long_line: bool,
    /// Whether the bytes from `offset` to `size` have been read and are a
    /// last line that still lacks its newline. While the file keeps its size
    /// and its modification time, that line is not read again.
    waiting: bool,
    /// When the session's count last rose; `None` while no line said
    /// anything about usage.
    at: Option<Unix>,
    /// The credits the session counts with: the most any totals line stated,
    /// or what the usage records add up to where that is more.
    credits: f64,
    /// The premium requests the session counts with, by the same rule.
    requests: f64,
    /// The nano units of every usage record read so far, added up. Kept in
    /// the unit of the log, in which the sum is exact.
    record_nano: f64,
    /// The premium requests of every usage record read so far, added up.
    record_requests: f64,
    /// The credits the session had reached before the month of `at`: what
    /// stood when a line of another month than the one before first raised
    /// the count. Zero for a session that has only counted in one month.
    earlier_credits: f64,
    /// The premium requests it had reached before the month of `at`.
    earlier_requests: f64,
    /// Whether the log is gone. What the session counted still counts in
    /// the month it was counted in, and nothing else of the state does:
    /// should a log of that name turn up again, it is read from its start
    /// like a new one.
    #[serde(default)]
    gone: bool,
}

impl LogState {
    /// What is kept of the state of a log that is gone: its counts alone,
    /// without the offset and what describes the file.
    fn of_gone_log(&self) -> LogState {
        LogState {
            size: 0,
            modified: 0,
            offset: 0,
            in_long_line: false,
            waiting: false,
            gone: true,
            ..*self
        }
    }

    /// Whether a live session counts exactly what the gone one `gone` did:
    /// the same time of its last rise, the same credits and the same premium
    /// requests. Its log was then moved or renamed, and is read from the
    /// start under its new name.
    fn counts_like(&self, gone: &LogState) -> bool {
        !self.gone
            && self.at == gone.at
            && self.credits == gone.credits
            && self.requests == gone.requests
    }

    /// Whether the session's count last rose in `month`, the only month in
    /// which what it counted is still asked for.
    fn counts_in(&self, month: (i32, u32)) -> bool {
        self.at.is_some_and(|at| time::year_month(at) == month)
    }

    /// Whether a file of this size and modification time can be the one this
    /// state describes with more appended. A file that shrank, or whose time
    /// went backwards, was replaced, and nothing known about it holds.
    fn continues(&self, size: u64, modified: Unix) -> bool {
        size >= self.size && modified >= self.modified && self.offset <= size
    }

    /// Whether the log is exactly as the last scan left it, and that scan
    /// found nothing behind the offset but a last line without its newline.
    /// There is nothing new to read then. Without this the unfinished last
    /// line of a session that died while writing would be read, and charged
    /// to the byte limit, by every scan for good.
    fn still_waits(&self, size: u64, modified: Unix) -> bool {
        self.waiting && size == self.size && modified == self.modified
    }

    /// What the session added to its count in `month`, a year and a month as
    /// [`time::year_month`] gives them. `None` when its count did not rise in
    /// that month, or last rose in a later one.
    ///
    /// Only the difference to what the session had reached before the month
    /// is the month's: a session of last month that is taken up again does
    /// not bring its whole history along.
    fn added_in(&self, month: (i32, u32)) -> Option<Used> {
        self.counts_in(month).then_some(Used {
            credits: self.credits - self.earlier_credits,
            requests: self.requests - self.earlier_requests,
        })
    }

    /// Raise the session's count to what one more line says it has reached.
    /// A count only grows, so a line that states nothing higher changes
    /// nothing, the time included: usage belongs to the moment it was first
    /// reached.
    ///
    /// When the line that raises the count is of another month than the one
    /// before it, what stood until then was reached before that month and is
    /// kept as `earlier`, for [`LogState::added_in`] to take off.
    fn raise(&mut self, line: Totals) {
        let higher = line.credits > self.credits || line.requests > self.requests;
        if self.at.is_some() && !higher {
            return;
        }
        let month = time::year_month(line.at);
        if self.at.is_some_and(|at| time::year_month(at) != month) {
            (self.earlier_credits, self.earlier_requests) = (self.credits, self.requests);
        }
        self.at = Some(line.at);
        self.credits = self.credits.max(line.credits);
        self.requests = self.requests.max(line.requests);
    }

    /// Take in the record of one more call: add it to the sums of the
    /// records, and raise the count to those sums.
    ///
    /// The sums run over the whole log, so they state the same thing a
    /// checkpoint does, from the other side. The count is the higher of the
    /// two. The calls of a turn that has not ended, or was killed, count
    /// through their records; the checkpoint of a turn that did end states
    /// what its records already added up to and raises nothing, so no call
    /// is counted twice.
    fn add(&mut self, call: Call) {
        self.record_nano += call.nano;
        self.record_requests += call.requests;
        self.raise(Totals {
            at: call.at,
            credits: self.record_nano / NANO_PER_CREDIT,
            requests: self.record_requests,
        });
    }

    /// Take in what one line says about usage.
    fn take(&mut self, stated: Stated) {
        match stated {
            Stated::Totals(totals) => self.raise(totals),
            Stated::Call(call) => self.add(call),
        }
    }

    /// Take in the next piece of the log, as [`read_piece`] cut it: move the
    /// offset past it and count what it states.
    ///
    /// A piece that ends in a newline is a whole line, or the end of a long
    /// one. A piece without one is either the first part of a line too long
    /// to hold, which is passed over together with everything up to its
    /// newline, or the last line of a log that is still being written, which
    /// is left where it is and waits for a scan that finds the log changed.
    fn advance(&mut self, piece: &[u8]) {
        let ended = piece.last() == Some(&b'\n');
        let too_long = piece.len() as u64 > MAX_LINE_BYTES;
        if !ended && !too_long && !self.in_long_line {
            self.waiting = true;
            return;
        }
        if ended
            && !self.in_long_line
            && let Some(stated) = usage_in(piece)
        {
            self.take(stated);
        }
        self.offset += piece.len() as u64;
        self.in_long_line = !ended;
    }
}

/// What a line of a log says about usage, if it is one of the lines that
/// can. The name of a usage event is looked for before anything is parsed:
/// almost every line is conversation, and none of that is worth a parser's
/// time.
fn usage_in(line: &[u8]) -> Option<Stated> {
    let line = std::str::from_utf8(line).ok()?;
    if !USAGE_EVENTS.iter().any(|event| line.contains(event)) {
        return None;
    }
    let totals = totals_of_line(line).map(Stated::Totals);
    totals.or_else(|| call_of_line(line).map(Stated::Call))
}

/// How many more bytes of logs a scan may read; `None` is no limit.
struct Budget(Option<u64>);

impl Budget {
    /// Whether nothing more may be read.
    fn spent(&self) -> bool {
        self.0 == Some(0)
    }

    /// Count bytes that were read.
    fn charge(&mut self, bytes: u64) {
        if let Some(left) = &mut self.0 {
            *left = left.saturating_sub(bytes);
        }
    }
}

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
fn scan(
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
            complete &= catch_up(&log, &mut state, budget).unwrap_or(true);
        }
        cache.logs.insert(session, state);
    }
    let month = time::year_month(now);
    for (session, state) in &cached.logs {
        let moved = || cache.logs.values().any(|live| live.counts_like(state));
        if !cache.logs.contains_key(session) && state.counts_in(month) && !moved() {
            cache.logs.insert(session.clone(), state.of_gone_log());
        }
    }
    Ok(Some((cache, complete)))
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
    ends_a_line(path, state.offset)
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

/// A file's modification time in whole seconds, or 0 where the system does
/// not say. It is only ever compared with an earlier answer for the same file.
fn modified_secs(meta: &fs::Metadata) -> Unix {
    let since_epoch = |modified: std::time::SystemTime| modified.duration_since(UNIX_EPOCH).ok();
    let seconds = meta.modified().ok().and_then(since_epoch);
    seconds.map_or(0, |span| i64::try_from(span.as_secs()).unwrap_or(i64::MAX))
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
    if budget.spent() {
        return Ok(false);
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(state.offset))?;
    let mut reader = BufReader::new(file.take(unread));
    let mut piece = Vec::new();
    while unread > 0 {
        if budget.spent() {
            return Ok(false);
        }
        let read = read_piece(&mut reader, &mut piece)?;
        if read == 0 {
            // The file is shorter than it said a moment ago.
            break;
        }
        budget.charge(read);
        unread = unread.saturating_sub(read);
        state.advance(&piece);
    }
    Ok(true)
}

/// Whether the byte of the file at `path` right before `offset` is a newline.
fn ends_a_line(path: &Path, offset: u64) -> io::Result<bool> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset.saturating_sub(1)))?;
    let mut byte = [0_u8; 1];
    file.read_exact(&mut byte)?;
    Ok(byte == *b"\n")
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

/// What the sessions of one month used.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Used {
    /// AI credits.
    credits: f64,
    /// Premium requests.
    requests: f64,
}

/// The usage of the UTC month that contains `now`: the sum, over the
/// sessions, of what each added to its count in that month.
fn month_usage(cache: &Cache, now: Unix) -> Used {
    let month = time::year_month(now);
    let mut used = Used {
        credits: 0.0,
        requests: 0.0,
    };
    for added in cache.logs.values().filter_map(|log| log.added_in(month)) {
        used.credits += added.credits;
        used.requests += added.requests;
    }
    used
}

/// The reading that follows from a month's usage: a window when the pot has
/// a limit to measure against, a note with both counts when it has none.
fn reading(pot: &Pot, used: Used, now: Unix) -> Reading {
    let (windows, note) = match pot.limit {
        Some(limit) => (vec![month_window(limit, used, now)], None),
        None => (Vec::new(), Some(unlimited_note(used, now))),
    };
    Reading {
        pot: pot.id.clone(),
        observed_at: now,
        source: SOURCE.to_string(),
        // The logs know the sessions of this machine and nothing else.
        estimate: true,
        windows,
        note,
    }
}

/// The window of the UTC month that contains `now`, counting what the limit
/// names.
fn month_window(limit: Limit, used: Used, now: Unix) -> Window {
    let (amount, unit) = match limit.unit {
        Unit::Credits => (used.credits, "credits"),
        Unit::Requests => (used.requests, "requests"),
    };
    let reset = time::next_month_start(now);
    Window {
        name: WINDOW.to_string(),
        used: amount / limit.amount,
        resets_at: Some(reset),
        length_secs: Some(reset - time::month_start(now)),
        detail: Some(format!("{amount:.1} of {} {unit}", limit.amount)),
    }
}

/// What is said about a pot without a limit: both counts, because nothing
/// tells which of them the plan bills.
fn unlimited_note(used: Used, now: Unix) -> String {
    // Requests are mostly whole numbers; rounding to a tenth keeps a sum of
    // fractions readable without writing `1.0` for one request.
    let requests = (used.requests * 10.0).round() / 10.0;
    format!(
        "{:.1} credits and {requests} premium requests used since {}, limit unknown",
        used.credits,
        time::format_date(time::month_start(now)),
    )
}

impl Client for Copilot {
    /// GitHub Copilot CLI.
    fn kind(&self) -> ClientKind {
        ClientKind::Copilot
    }

    /// `copilot`.
    fn program(&self) -> &'static str {
        "copilot"
    }

    /// `COPILOT_GITHUB_TOKEN`, `GH_TOKEN`, `GITHUB_TOKEN`, `COPILOT_HOME`,
    /// `GH_HOST`, `COPILOT_GH_HOST`, and the variables that switch to another
    /// model provider: `COPILOT_PROVIDER_BASE_URL`, `COPILOT_PROVIDER_TYPE`,
    /// `COPILOT_PROVIDER_API_KEY`, `COPILOT_PROVIDER_API_KEY_COMMAND`,
    /// `COPILOT_PROVIDER_BEARER_TOKEN` and the providers file,
    /// `COPILOT_PROVIDERS_CONFIG`. `COPILOT_ALLOW_ALL` is among them although
    /// it chooses no account: it would lift the limits of read and write
    /// mode. [`ACCOUNT_ENV`] gives the reason for each of the last two.
    fn account_env(&self) -> &'static [&'static str] {
        &ACCOUNT_ENV
    }

    /// `COPILOT_AGENT_SESSION_ID`, which `copilot help environment` (1.0.117)
    /// lists as "the current session's ID, in the agent's shell commands". A
    /// `tokendealer` that the assistant runs learns from it which session is
    /// calling, so that a profile pinned to the session holds for `run`,
    /// `next`, `status` and `profile show` as well.
    ///
    /// That its value is the `sessionId` of the hook payloads, under which a
    /// session is pinned, is what the description says; it has not yet been
    /// compared in a running session.
    fn session_env(&self) -> Option<&'static str> {
        Some(SESSION_ENV)
    }

    /// `COPILOT_ALLOW_ALL`, which allows "all tools to run automatically
    /// without confirmation"; see [`ACCOUNT_ENV`].
    fn mode_env(&self) -> &'static [&'static str] {
        &[ALLOW_ALL_ENV]
    }

    /// `COPILOT_HOME`.
    fn dir_env(&self) -> Option<&'static str> {
        Some(HOME_ENV)
    }

    /// True when `COPILOT_HOME`, or [`DEFAULT_HOME`] below the home directory
    /// without it, is the pot's directory. The two are compared in
    /// [`crate::paths::normalize`]d form, on Windows without regard to ASCII
    /// case. The variable is asked of [`Client::dir_env`], so that this rule
    /// and `doctor` read the same one.
    fn owns_session(&self, pot: &Pot, env: Env, home: &Path) -> bool {
        let pot_dir = pot_home(pot, DEFAULT_HOME, home);
        let session_dir = session_home(self.dir_env(), env, home);
        same_dir(&session_dir, &pot_dir, cfg!(windows))
    }

    /// The event is named by `event_arg`: `sessionStart`, `userPromptSubmitted`,
    /// `preToolUse`, `agentStop` and `sessionEnd`, matched without regard to
    /// ASCII case; anything else, and a missing name, is [`EventKind::Other`].
    /// The session id is `sessionId` and the directory is `cwd`; nothing else
    /// of the payload is read, and an empty text counts as absent like a
    /// member of the wrong type.
    fn parse_event(&self, event_arg: Option<&str>, payload: &str) -> Result<Event> {
        // Serde would also fill the struct from an array, member by member.
        if !payload.trim_start().starts_with('{') {
            return Err(unreadable_payload());
        }
        // What serde says about a payload may quote it, so it is not passed on.
        let payload: Payload = serde_json::from_str(payload).map_err(|_| unreadable_payload())?;
        Ok(Event {
            client: ClientKind::Copilot,
            kind: event_kind(event_arg),
            session_id: payload.session_id,
            cwd: payload.cwd.map(PathBuf::from),
        })
    }

    /// Tool calls only.
    fn can_block(&self, kind: EventKind) -> bool {
        kind == EventKind::PreToolUse
    }

    /// A prompt only. What a session-start hook answers is not passed on to
    /// the model by this client, as the module doc shows from an event log,
    /// so nothing is given, or remembered as given, on session start.
    fn takes_context(&self, kind: EventKind) -> bool {
        kind == EventKind::PromptSubmit
    }

    /// Always exit code 0 and, when there is something to say, one JSON
    /// object on standard output.
    ///
    /// - A block on a tool call:
    ///   `{"permissionDecision":"deny","permissionDecisionReason":"<text>"}`.
    /// - A tool call that is not blocked: nothing. The answer of a tool hook
    ///   is a permission decision and has no place for context.
    /// - Any other event: `{"additionalContext":"<text>"}`. A block cannot be
    ///   enforced there and is written as context, the reason first, then the
    ///   context on a line of its own. The client hands this on to the model
    ///   for a prompt only; [`Client::takes_context`] says so, and it is for
    ///   the caller to keep what matters for a prompt.
    fn render(&self, event: &Event, decision: &Decision) -> HookOutput {
        let answer = match (event.kind, &decision.block) {
            (EventKind::PreToolUse, Some(reason)) => Some(json!({
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            })),
            (EventKind::PreToolUse, None) => None,
            _ => spoken(decision).map(|text| json!({ "additionalContext": text })),
        };
        HookOutput {
            stdout: answer.map(|answer| answer.to_string()).unwrap_or_default(),
            stderr: String::new(),
            exit: 0,
        }
    }

    /// The month's usage from the event logs below the pot's directory.
    ///
    /// **The scan.** The logs are the regular files
    /// `session-state/<session>/events.jsonl`, one level deep, in sorted
    /// order; symbolic links are not followed. Per log the cache at
    /// [`scan_key`] keeps size, modification time, the offset read so far and
    /// what the session counts with, and only bytes after the offset are
    /// read. A log that shrank or whose modification time went backwards is
    /// read from the start, and so is one that changed and has no newline
    /// right before the offset. One that is gone keeps what its session
    /// counted, without the offset, for the rest of the month its count last
    /// rose in. A last line without a newline is left for a later scan; it is read once
    /// and not again while the log keeps its size and its modification time,
    /// so the last line of a session that died while writing costs the byte
    /// limit once. A line is parsed only when it contains
    /// `session.usage_checkpoint`, `session.shutdown` or
    /// `session.usage_record`, and a line longer than 1 MiB is passed over up
    /// to its newline without being held in memory.
    ///
    /// The scan stops at a line's end once it has read `ctx.max_bytes` new
    /// bytes while more are waiting: the cache is stored with the offsets
    /// reached and the answer is `Ok(None)`. The cache is state that can be
    /// rebuilt; one that cannot be read, or was written before the cache
    /// kept what it keeps now, is started afresh.
    ///
    /// **The count of a session.** A checkpoint or a shutdown states the
    /// totals of the session, but only once a turn has ended. Each call of a
    /// model has a `session.usage_record` of its own, and those are added
    /// up: `usage.copilotUsage.totalNanoAiu` as units, and `usage.cost` as
    /// premium requests for the records whose `usage.initiator` is `user`.
    /// The session counts with the higher of the two, the most any totals
    /// line stated or the sum of its records, for credits and for premium
    /// requests each. A session in the middle of a turn, or killed in one,
    /// therefore counts through its records, and the checkpoint that ends a
    /// turn states what those records already added up to, so nothing is
    /// counted twice. The rule for premium requests was checked against
    /// sessions of one prompt each and not yet against a longer one; should
    /// it count too little there, the checkpoint still wins.
    ///
    /// **The month.** A count belongs to the UTC month in which it was
    /// reached. When a line of another month raises the count of a session,
    /// what the session had reached until then stays with the months before,
    /// and only the difference is the new month's. A session of October that
    /// is taken up again in November adds to November what it uses there and
    /// not its whole history.
    ///
    /// One limit is known and not solved. Should the client start its totals
    /// again at zero when a session is resumed, the totals lines of the
    /// second run would stay below those of the first and add nothing; only
    /// the usage records, which are added up over the whole log, would then
    /// carry the second run. No log of a resumed session was at hand to tell
    /// which of the two the client does.
    ///
    /// **The reading.** The month's usage is the sum, over the sessions, of
    /// what each added in the current month. The window is `month`, resets
    /// at the next month start, and counts what the pot's `limit` names,
    /// credits or premium requests, with a `detail` such as `12.3 of 300
    /// requests`. Without a limit the reading has no window and a `note` with
    /// both counts. The reading is always an estimate from
    /// `copilot-sessions`. `Ok(None)` when the pot's directory has no
    /// `session-state`.
    fn read_usage(&self, pot: &Pot, ctx: &SourceCtx) -> Result<Option<Reading>> {
        let session_state = pot_home(pot, DEFAULT_HOME, ctx.home).join(SESSION_STATE);
        let key = scan_key(&pot.id);
        let cached: Cache = ctx.store.read(&key)?.unwrap_or_default();
        let mut budget = Budget(ctx.max_bytes);
        let Some((cache, complete)) = scan(&session_state, &cached, &mut budget, ctx.now)? else {
            return Ok(None);
        };
        // A hook runs this on many prompts; most of the time nothing is new.
        if cache != cached {
            ctx.store.write(&key, &cache)?;
        }
        Ok(complete.then(|| reading(pot, month_usage(&cache, ctx.now), ctx.now)))
    }

    /// None: the client has no command that prints usage without a terminal.
    fn usage_command(&self, pot: &Pot, home: &Path) -> Option<ExecPlan> {
        let _ = (pot, home);
        None
    }

    /// `copilot help config`, whose entry for `model` lists the models the
    /// client takes; it asks no model anything.
    fn models_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
        Some(ExecPlan {
            program: self.program().to_string(),
            args: ["help", "config"].map(String::from).to_vec(),
            ..ExecPlan::default()
        })
    }

    /// The quoted names below the line that starts with `` `model`: ``, as
    /// 1.0.117 prints them: `    - "claude-sonnet-5.5"`.
    fn parse_models(&self, output: &str) -> Vec<crate::clients::Model> {
        parse_model_list(output)
    }

    /// `Ok(None)`: there is no usage command whose output could be taken in.
    fn absorb_usage(&self, pot: &Pot, output: &str, ctx: &SourceCtx) -> Result<Option<Reading>> {
        let _ = (pot, output, ctx);
        Ok(None)
    }

    /// `copilot --no-ask-user -s`, the prompt on standard input, then:
    ///
    /// - read: `--deny-tool=shell --deny-tool=write`
    /// - write: `--allow-tool=write --deny-tool=shell`
    /// - full: `--allow-all-tools`
    ///
    /// then the pot's `args`. `COPILOT_HOME` is always set to the pot's
    /// directory, the default one included, so that a task never lands in
    /// whatever directory the caller's environment names.
    ///
    /// That the client reads its prompt from standard input is taken from its
    /// own message, which says it takes a prompt "with -p or via standard
    /// in". This command line has not yet been run against the real client.
    fn exec_plan(&self, pot: &Pot, mode: RunMode, prompt: &str, home: &Path) -> ExecPlan {
        let mut args = vec!["--no-ask-user".to_string(), "-s".to_string()];
        args.extend(mode_flags(mode).iter().map(ToString::to_string));
        args.extend(pot_args(pot, home));
        let pot_dir = pot_home(pot, DEFAULT_HOME, home);
        let pot_dir = pot_dir.to_string_lossy().into_owned();
        ExecPlan {
            program: self.program().to_string(),
            args,
            stdin: Some(prompt.to_string()),
            env: BTreeMap::from([(HOME_ENV.to_string(), pot_dir)]),
            env_remove: Vec::new(),
            env_keep: Vec::new(),
        }
    }

    /// See [`Client::client_dirs`].
    fn client_dirs(&self, config: &Config, home: &Path) -> Vec<PathBuf> {
        hook_dirs(config, home)
    }

    /// One [`HOOK_FILE`] in `hooks/` of each distinct directory of the
    /// configured Copilot pots, or of the default directory when there is
    /// none. It holds a `userPromptSubmitted` hook that runs
    /// `<exe> hook copilot userPromptSubmitted` with `timeoutSec` 5, written
    /// once for `bash` and once for `powershell`, on every system. A
    /// `preToolUse` hook is added only when `unknown_profile` or
    /// `on_mismatch` is `block`, because it runs before every tool call and a
    /// tool hook that fails denies the call. There is no `sessionStart`
    /// hook: its answer would not reach the model.
    ///
    /// The file is ours alone: it is written whole, as pretty JSON, and is
    /// never backed up. With `remove` its content is empty, which
    /// [`install::apply`] takes as "delete", and a file that is not there is
    /// no plan at all.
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
            hook_file(&config.settings, exe)?
        };
        let mut plans = Vec::new();
        for dir in hook_dirs(config, home) {
            plans.extend(hook_plan(&dir, &content)?);
        }
        Ok(plans)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::store::Store;

    /// The session most fixtures belong to. The id is invented.
    const SESSION: &str = "5619bd77-0000-4000-8000-000000000001";

    /// A second session, sorted after [`SESSION`].
    const OTHER_SESSION: &str = "5619bd77-0000-4000-8000-000000000002";

    /// What the user typed in the fixtures. It must never turn up anywhere.
    const PROMPT: &str = "Example prompt text";

    /// A moment in the month the tests call the current one.
    const THIS_MONTH: &str = "2026-11-27T23:23:14.551Z";

    /// A moment in the month before it.
    const LAST_MONTH: &str = "2026-10-30T08:00:00.000Z";

    /// One AI credit in the nano units the logs count in.
    const CREDIT: u64 = 1_000_000_000;

    /// The monthly limit of the fixture pot that counts credits.
    const CREDIT_LIMIT: f64 = 1000.0;

    /// The monthly limit of the fixture pot that counts premium requests.
    const REQUEST_LIMIT: f64 = 300.0;

    /// The longest line a scan parses, as the contract states it. Written out
    /// here so that the tests do not follow the code if its bound changes.
    const MEBIBYTE: usize = 1024 * 1024;

    /// The instant the tests call "now": the morning of 28 November 2026.
    fn now() -> Unix {
        instant("2026-11-28T10:00:00Z")
    }

    /// The time an RFC 3339 text of a fixture names.
    fn instant(text: &str) -> Unix {
        time::parse_rfc3339(text).unwrap()
    }

    /// The payload of a session start, as the client sends it.
    fn session_start_payload() -> String {
        format!(
            r#"{{"sessionId":"{SESSION}","timestamp":1795821794220,"cwd":"/home/example-user/src/example","source":"new","initialPrompt":"{PROMPT}"}}"#
        )
    }

    /// The payload of a prompt, as the client sends it.
    fn prompt_payload() -> String {
        format!(
            r#"{{"sessionId":"{SESSION}","timestamp":1795821794452,"cwd":"/home/example-user/src/example","prompt":"{PROMPT}"}}"#
        )
    }

    /// An event of `kind` in the fixture session.
    fn event(kind: EventKind) -> Event {
        Event {
            client: ClientKind::Copilot,
            kind,
            session_id: Some(SESSION.to_string()),
            cwd: Some(PathBuf::from("/home/example-user/src/example")),
        }
    }

    /// A decision that refuses with `reason`.
    fn block(reason: &str) -> Decision {
        Decision {
            block: Some(reason.to_string()),
            context: None,
        }
    }

    /// A decision that adds `text` to what the assistant knows.
    fn context(text: &str) -> Decision {
        Decision {
            block: None,
            context: Some(text.to_string()),
        }
    }

    /// What a hook wrote to standard output, read back as JSON.
    fn answer(output: &HookOutput) -> Value {
        serde_json::from_str(&output.stdout).unwrap()
    }

    /// A `session.usage_checkpoint` line as the client writes it, without its
    /// newline.
    fn checkpoint(at: &str, nano: u64, requests: u32) -> String {
        format!(
            r#"{{"type":"session.usage_checkpoint","data":{{"totalNanoAiu":{nano},"totalPremiumRequests":{requests},"modelCacheState":[]}},"id":"3e46e50a-0000-4000-8000-000000000002","timestamp":"{at}","parentId":"4d8ed984-0000-4000-8000-000000000003"}}"#
        )
    }

    /// A `session.shutdown` line as the client writes it, without its newline.
    fn shutdown(at: &str, nano: u64, cost: u32) -> String {
        format!(
            r#"{{"type":"session.shutdown","data":{{"accountingSnapshot":{{"totalPremiumRequestCost":{cost}.0,"totalUserRequests":1,"totalNanoAiu":{nano}.0,"aiCreditsStatus":"complete"}}}},"id":"3e46e50a-0000-4000-8000-000000000004","timestamp":"{at}"}}"#
        )
    }

    /// A `session.usage_record` line as the client writes it after one call
    /// of a model, without its newline: the call used `nano` units, cost
    /// `cost` premium requests and was started by `initiator`, which is
    /// `user` for a prompt and `agent` for what the assistant did on its own.
    fn usage_record(at: &str, nano: u64, cost: f64, initiator: &str) -> String {
        format!(
            r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"example-model","inputTokens":1200,"outputTokens":80,"cost":{cost:?},"duration":2244,"initiator":"{initiator}","copilotUsage":{{"totalNanoAiu":{nano}}},"accounting":{{"sequence":1,"usageId":"3e46e50a-0000-4000-8000-000000000006"}}}},"apiCallIdFromUsageId":true}},"id":"3e46e50a-0000-4000-8000-000000000007","timestamp":"{at}","parentId":"4d8ed984-0000-4000-8000-000000000003"}}"#
        )
    }

    /// The record of a call the user's prompt started: one premium request.
    fn user_call(at: &str, nano: u64) -> String {
        usage_record(at, nano, 1.0, "user")
    }

    /// The record of a call the assistant made on its own while working on a
    /// prompt. It has a cost like any call, and is no premium request.
    fn agent_call(at: &str, nano: u64) -> String {
        usage_record(at, nano, 1.0, "agent")
    }

    /// A `user.message` line: conversation, which states no totals.
    fn user_message(at: &str) -> String {
        format!(
            r#"{{"type":"user.message","data":{{"content":"{PROMPT}"}},"id":"3e46e50a-0000-4000-8000-000000000005","timestamp":"{at}"}}"#
        )
    }

    /// A checkpoint line of exactly `length` bytes, made that long by a member
    /// of padding. It is valid JSON whatever its length.
    fn padded_checkpoint(at: &str, nano: u64, length: usize) -> String {
        let line = |padding: &str| {
            format!(
                r#"{{"type":"session.usage_checkpoint","padding":"{padding}","data":{{"totalNanoAiu":{nano},"totalPremiumRequests":1}},"timestamp":"{at}"}}"#
            )
        };
        let padding = "x".repeat(length - line("").len());
        line(&padding)
    }

    /// Lines as the content of a log: each one ended by a newline.
    fn text(lines: &[String]) -> String {
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    /// Set the modification time of a file.
    fn date(path: &Path, modified: Unix) {
        let time = UNIX_EPOCH + Duration::from_secs(u64::try_from(modified).unwrap());
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    /// Add text to the end of a file.
    fn append(path: &Path, more: &str) {
        use std::io::Write;
        let mut file = File::options().append(true).open(path).unwrap();
        file.write_all(more.as_bytes()).unwrap();
    }

    /// A configuration with one profile and whatever `body` adds.
    fn config(body: &str) -> Config {
        Config::parse(&format!(
            "version = 1\n[[profile]]\nname = \"work\"\n{body}"
        ))
        .unwrap()
    }

    /// A Copilot pot with the id `id` and whatever `extra` sets, as TOML.
    fn pot_table(id: &str, extra: &str) -> String {
        format!("[[pot]]\nid = \"{id}\"\nclient = \"copilot\"\nprofiles = [\"work\"]\n{extra}\n")
    }

    /// The Copilot pot `copilot-work` with whatever `extra` sets.
    fn pot(extra: &str) -> Pot {
        config(&pot_table("copilot-work", extra)).pots.remove(0)
    }

    /// A pot in the default directory whose plan counts credits.
    fn credit_pot() -> Pot {
        pot(&format!(
            "limit = {{ amount = {CREDIT_LIMIT}, unit = \"credits\" }}"
        ))
    }

    /// A pot in the default directory whose plan counts premium requests.
    fn request_pot() -> Pot {
        pot(&format!(
            "limit = {{ amount = {REQUEST_LIMIT}, unit = \"requests\" }}"
        ))
    }

    /// A machine in a temporary directory: a home directory with the client's
    /// files, and a state directory next to it.
    struct Machine {
        /// Holds everything; removed when the test ends.
        root: tempfile::TempDir,
        /// The state directory.
        store: Store,
    }

    impl Machine {
        /// A machine on which the client has never run.
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let store = Store::open(&root.path().join("state")).unwrap();
            Self { root, store }
        }

        /// The user's home directory.
        fn home(&self) -> PathBuf {
            self.root.path().join("home")
        }

        /// The `session-state` of the client's default directory.
        fn sessions(&self) -> PathBuf {
            self.home().join(DEFAULT_HOME).join(SESSION_STATE)
        }

        /// Where the event log of a session is.
        fn log(&self, session: &str) -> PathBuf {
            self.sessions().join(session).join(EVENT_LOG)
        }

        /// Write the event log of a session and return its path.
        fn write_log(&self, session: &str, lines: &[String]) -> PathBuf {
            let log = self.log(session);
            fs::create_dir_all(log.parent().unwrap()).unwrap();
            fs::write(&log, text(lines)).unwrap();
            log
        }

        /// What `read_usage` answers for `pot` with this limit on new bytes.
        fn usage(&self, pot: &Pot, max_bytes: Option<u64>) -> Option<Reading> {
            let ctx = SourceCtx {
                store: &self.store,
                home: &self.home(),
                now: now(),
                max_bytes,
            };
            Copilot.read_usage(pot, &ctx).unwrap()
        }

        /// The share of the credit limit an unlimited scan finds used.
        fn share(&self) -> f64 {
            self.usage(&credit_pot(), None).unwrap().windows[0].used
        }

        /// The scan cache of `pot` as it is stored.
        fn cache(&self, pot: &Pot) -> Cache {
            self.store.read(&scan_key(&pot.id)).unwrap().unwrap()
        }

        /// The file the scan cache of `pot` is stored in.
        fn cache_file(&self, pot: &Pot) -> PathBuf {
            self.store.root().join(scan_key(&pot.id))
        }
    }

    /// The share of the credit limit that `credits` are.
    fn of_limit(credits: f64) -> f64 {
        credits / CREDIT_LIMIT
    }

    // ---- hook events ----

    #[test]
    fn the_model_list_is_read_from_the_entry_for_model_in_the_config_help() {
        // As `copilot help config` printed it on 1.0.117, shortened.
        let output = "Configuration settings:\n\n  `model`: AI model to use for Copilot CLI, including custom and local models.\n    - \"claude-sonnet-5.5\"\n    - \"gpt-6.2-sol\"\n  `modelProviderId`: Provider owning the selected model.\n    - \"not-a-model\"\n";
        let ids: Vec<String> = Copilot
            .parse_models(output)
            .into_iter()
            .map(|model| model.id)
            .collect();
        assert_eq!(ids, ["claude-sonnet-5.5", "gpt-6.2-sol"]);
        assert!(Copilot.parse_models("no such entry").is_empty());
    }

    #[test]
    fn a_payload_gives_its_session_and_its_directory() {
        let event = Copilot
            .parse_event(Some("sessionStart"), &session_start_payload())
            .unwrap();
        assert_eq!(event, self::event(EventKind::SessionStart));
    }

    #[test]
    fn the_event_is_the_one_the_command_line_names() {
        let named = [
            ("sessionStart", EventKind::SessionStart),
            ("userPromptSubmitted", EventKind::PromptSubmit),
            ("preToolUse", EventKind::PreToolUse),
            ("agentStop", EventKind::Stop),
            ("sessionEnd", EventKind::SessionEnd),
        ];
        for (name, kind) in named {
            let event = Copilot.parse_event(Some(name), &prompt_payload()).unwrap();
            assert_eq!(event.kind, kind, "{name}");
        }
    }

    #[test]
    fn an_event_name_is_matched_without_regard_to_ascii_case() {
        let event = Copilot
            .parse_event(Some("USERpromptSUBMITTED"), &prompt_payload())
            .unwrap();
        assert_eq!(event.kind, EventKind::PromptSubmit);
    }

    #[test]
    fn an_event_name_the_client_does_not_have_is_another_event() {
        let event = Copilot
            .parse_event(Some("postToolUse"), &prompt_payload())
            .unwrap();
        assert_eq!(event.kind, EventKind::Other);
    }

    #[test]
    fn a_missing_event_name_is_another_event() {
        let event = Copilot.parse_event(None, &prompt_payload()).unwrap();
        assert_eq!(event.kind, EventKind::Other);
    }

    #[test]
    fn the_event_holds_nothing_of_the_prompt() {
        for payload in [session_start_payload(), prompt_payload()] {
            let event = Copilot.parse_event(Some("sessionStart"), &payload).unwrap();
            assert!(!format!("{event:?}").contains(PROMPT));
        }
    }

    #[test]
    fn a_prompt_and_tool_arguments_of_any_shape_are_skipped() {
        let payload = format!(
            r#"{{"sessionId":"{SESSION}","prompt":{{"parts":["{PROMPT}"]}},"toolName":"shell","toolArgs":[1,{{"command":"ls"}}]}}"#
        );
        let event = Copilot.parse_event(Some("preToolUse"), &payload).unwrap();
        assert_eq!(event.session_id.as_deref(), Some(SESSION));
    }

    #[test]
    fn a_member_of_the_wrong_type_counts_as_absent() {
        let payload = r#"{"sessionId":42,"cwd":["/home/example-user"]}"#;
        let event = Copilot.parse_event(Some("sessionStart"), payload).unwrap();
        assert_eq!((event.session_id, event.cwd), (None, None));
    }

    #[test]
    fn an_empty_session_id_or_directory_counts_as_absent() {
        let payload = r#"{"sessionId":"","cwd":""}"#;
        let event = Copilot.parse_event(Some("sessionStart"), payload).unwrap();
        assert_eq!((event.session_id, event.cwd), (None, None));
    }

    #[test]
    fn a_payload_without_session_and_directory_is_still_an_event() {
        let event = Copilot.parse_event(Some("sessionEnd"), "{}").unwrap();
        assert_eq!(
            (event.kind, event.session_id, event.cwd),
            (EventKind::SessionEnd, None, None)
        );
    }

    #[test]
    fn a_payload_that_is_an_array_is_a_client_error() {
        // Two texts in a row are exactly what the two members would be read
        // from, were an array taken for an object.
        let payload = format!(r#"["{SESSION}","/home/example-user/src/example"]"#);
        let error = Copilot
            .parse_event(Some("sessionStart"), &payload)
            .unwrap_err();
        assert!(matches!(error, Error::Client(_)));
    }

    #[test]
    fn a_payload_that_is_not_json_is_a_client_error() {
        let error = Copilot
            .parse_event(Some("sessionStart"), "{ not json")
            .unwrap_err();
        assert!(matches!(error, Error::Client(_)));
    }

    #[test]
    fn an_error_never_quotes_the_payload() {
        // The first is cut off inside the prompt, the second is not an object,
        // the third has the prompt where serde would name what it found.
        let broken = [
            format!(r#"{{"sessionId":"{SESSION}","prompt":"{PROMPT}"#),
            format!(r#"["{PROMPT}"]"#),
            format!(r#"{{"sessionId":"{SESSION}"}} {PROMPT}"#),
        ];
        for payload in broken {
            let error = Copilot
                .parse_event(Some("userPromptSubmitted"), &payload)
                .unwrap_err();
            let said = format!("{error} {error:?}");
            assert!(!said.contains(PROMPT), "{said}");
            assert!(!said.contains(SESSION), "{said}");
        }
    }

    #[test]
    fn only_a_tool_call_can_be_refused() {
        let all = [
            EventKind::SessionStart,
            EventKind::PromptSubmit,
            EventKind::PreToolUse,
            EventKind::Stop,
            EventKind::SessionEnd,
            EventKind::Other,
        ];
        let refusable: Vec<EventKind> = all
            .into_iter()
            .filter(|kind| Copilot.can_block(*kind))
            .collect();
        assert_eq!(refusable, [EventKind::PreToolUse]);
    }

    #[test]
    fn only_what_is_said_on_a_prompt_reaches_the_assistant() {
        let all = [
            EventKind::SessionStart,
            EventKind::PromptSubmit,
            EventKind::PreToolUse,
            EventKind::Stop,
            EventKind::SessionEnd,
            EventKind::Other,
        ];
        let taking: Vec<EventKind> = all
            .into_iter()
            .filter(|kind| Copilot.takes_context(*kind))
            .collect();
        assert_eq!(taking, [EventKind::PromptSubmit]);
    }

    // ---- hook answers ----

    #[test]
    fn a_decision_that_changes_nothing_is_empty_output_and_exit_code_zero() {
        let output = Copilot.render(&event(EventKind::PromptSubmit), &Decision::nothing());
        assert_eq!(output, HookOutput::default());
    }

    #[test]
    fn context_on_session_start_and_on_a_prompt_is_additional_context() {
        for kind in [EventKind::SessionStart, EventKind::PromptSubmit] {
            let output = Copilot.render(&event(kind), &context("Example context"));
            assert_eq!(output.stdout, r#"{"additionalContext":"Example context"}"#);
        }
    }

    #[test]
    fn a_block_on_a_tool_call_is_a_deny_decision_with_the_reason() {
        let output = Copilot.render(&event(EventKind::PreToolUse), &block("Example reason"));
        assert_eq!(
            output.stdout,
            r#"{"permissionDecision":"deny","permissionDecisionReason":"Example reason"}"#
        );
    }

    #[test]
    fn a_block_on_a_prompt_is_written_as_context() {
        let output = Copilot.render(&event(EventKind::PromptSubmit), &block("Example reason"));
        assert_eq!(
            answer(&output),
            json!({ "additionalContext": "Example reason" })
        );
    }

    #[test]
    fn a_block_written_as_context_comes_before_the_context() {
        let both = Decision {
            block: Some("Example reason".to_string()),
            context: Some("Example context".to_string()),
        };
        let output = Copilot.render(&event(EventKind::PromptSubmit), &both);
        assert_eq!(
            answer(&output),
            json!({ "additionalContext": "Example reason\nExample context" })
        );
    }

    #[test]
    fn a_tool_call_that_is_not_blocked_gets_no_answer() {
        let output = Copilot.render(&event(EventKind::PreToolUse), &context("Example context"));
        assert_eq!(output, HookOutput::default());
    }

    #[test]
    fn every_answer_is_exit_code_zero_and_nothing_or_one_json_object() {
        let kinds = [
            EventKind::SessionStart,
            EventKind::PromptSubmit,
            EventKind::PreToolUse,
            EventKind::Stop,
            EventKind::SessionEnd,
            EventKind::Other,
        ];
        let both = Decision {
            block: Some("Example reason".to_string()),
            context: Some("Example context".to_string()),
        };
        let decisions = [
            Decision::nothing(),
            context("Example context"),
            block("Example reason"),
            both,
        ];
        for kind in kinds {
            for decision in &decisions {
                let output = Copilot.render(&event(kind), decision);
                assert_eq!((output.exit, output.stderr.as_str()), (0, ""));
                assert!(output.stdout.is_empty() || answer(&output).is_object());
            }
        }
    }

    #[test]
    fn quotes_and_line_breaks_in_a_text_are_escaped() {
        let reason = "say \"no\"\nand a backslash \\";
        let output = Copilot.render(&event(EventKind::PreToolUse), &block(reason));
        assert_eq!(answer(&output)["permissionDecisionReason"], reason);
    }

    // ---- lines of an event log ----

    #[test]
    fn a_usage_checkpoint_states_credits_and_premium_requests() {
        let nano = 80_388_000;
        let line = checkpoint(THIS_MONTH, nano, 1);
        let expected = Totals {
            at: instant(THIS_MONTH),
            credits: nano as f64 / NANO_PER_CREDIT,
            requests: 1.0,
        };
        assert_eq!(totals_of_line(&line), Some(expected));
    }

    #[test]
    fn a_shutdown_states_the_totals_of_its_accounting_snapshot() {
        let nano = 80_388_000;
        let line = shutdown(THIS_MONTH, nano, 2);
        let expected = Totals {
            at: instant(THIS_MONTH),
            credits: nano as f64 / NANO_PER_CREDIT,
            requests: 2.0,
        };
        assert_eq!(totals_of_line(&line), Some(expected));
    }

    #[test]
    fn a_line_of_conversation_states_no_totals() {
        assert_eq!(totals_of_line(&user_message(THIS_MONTH)), None);
    }

    #[test]
    fn totals_under_another_event_name_are_not_totals() {
        let line = checkpoint(THIS_MONTH, CREDIT, 1).replace("usage_checkpoint", "usage_report");
        assert_eq!(totals_of_line(&line), None);
    }

    #[test]
    fn a_line_that_is_not_json_states_no_totals() {
        let line = checkpoint(THIS_MONTH, CREDIT, 1);
        let cut = &line[..line.len() - 1];
        assert_eq!(totals_of_line(cut), None);
    }

    #[test]
    fn a_line_without_a_readable_timestamp_states_no_totals() {
        assert_eq!(totals_of_line(&checkpoint("yesterday", CREDIT, 1)), None);
        let without = r#"{"type":"session.usage_checkpoint","data":{"totalNanoAiu":1,"totalPremiumRequests":1}}"#;
        assert_eq!(totals_of_line(without), None);
    }

    #[test]
    fn a_line_that_lacks_one_of_its_two_totals_states_none() {
        let line = checkpoint(THIS_MONTH, CREDIT, 1);
        assert!(totals_of_line(&line).is_some());
        let without = line.replace(r#","totalPremiumRequests":1"#, "");
        assert_eq!(totals_of_line(&without), None);
    }

    #[test]
    fn a_negative_total_is_not_a_total() {
        let line = checkpoint(THIS_MONTH, CREDIT, 1);
        let negative = line.replace(
            r#""totalPremiumRequests":1"#,
            r#""totalPremiumRequests":-1"#,
        );
        assert_eq!(totals_of_line(&negative), None);
    }

    #[test]
    fn a_usage_record_states_the_units_and_the_premium_requests_of_one_call() {
        let nano = 80_388_000;
        let expected = Call {
            at: instant(THIS_MONTH),
            nano: nano as f64,
            requests: 0.33,
        };
        let line = usage_record(THIS_MONTH, nano, 0.33, "user");
        assert_eq!(call_of_line(&line), Some(expected));
    }

    #[test]
    fn a_call_the_assistant_made_on_its_own_has_its_units_and_no_premium_request() {
        let call = call_of_line(&agent_call(THIS_MONTH, CREDIT)).unwrap();
        assert_eq!((call.nano, call.requests), (CREDIT as f64, 0.0));
    }

    #[test]
    fn a_record_states_no_totals_and_a_checkpoint_records_no_call() {
        assert_eq!(totals_of_line(&user_call(THIS_MONTH, CREDIT)), None);
        assert_eq!(call_of_line(&checkpoint(THIS_MONTH, CREDIT, 1)), None);
    }

    #[test]
    fn a_record_without_its_units_is_no_call() {
        let line = user_call(THIS_MONTH, CREDIT);
        assert!(call_of_line(&line).is_some());
        let without = line.replace("totalNanoAiu", "totalTokens");
        assert_eq!(call_of_line(&without), None);
    }

    #[test]
    fn a_record_of_the_user_without_its_cost_is_no_call() {
        let line = user_call(THIS_MONTH, CREDIT);
        let without = line.replace(r#""cost":1.0,"#, "");
        assert_ne!(without, line);
        assert_eq!(call_of_line(&without), None);
    }

    #[test]
    fn a_record_with_a_negative_number_is_no_call() {
        let line = usage_record(THIS_MONTH, CREDIT, -1.0, "user");
        assert_eq!(call_of_line(&line), None);
    }

    #[test]
    fn a_record_without_a_readable_timestamp_is_no_call() {
        assert_eq!(call_of_line(&user_call("yesterday", CREDIT)), None);
    }

    #[test]
    fn the_scan_cache_of_a_pot_is_keyed_by_its_safe_name() {
        assert_eq!(scan_key("copilot-work"), "copilot/copilot-work.scan.json");
        assert_eq!(scan_key("../other"), "copilot/.._other.scan.json");
    }

    // ---- the reading ----

    #[test]
    fn without_a_session_state_directory_there_is_no_reading() {
        let machine = Machine::new();
        fs::create_dir_all(machine.home().join(DEFAULT_HOME)).unwrap();
        assert_eq!(machine.usage(&credit_pot(), None), None);
    }

    #[test]
    fn a_session_state_without_sessions_reads_as_nothing_used() {
        let machine = Machine::new();
        fs::create_dir_all(machine.sessions()).unwrap();
        assert_eq!(machine.share(), 0.0);
    }

    #[test]
    fn a_session_state_that_cannot_be_listed_is_an_io_error_naming_it() {
        let machine = Machine::new();
        fs::create_dir_all(machine.home().join(DEFAULT_HOME)).unwrap();
        // A file where the directory should be: it is there, and has no listing.
        fs::write(machine.sessions(), "").unwrap();
        let ctx = SourceCtx {
            store: &machine.store,
            home: &machine.home(),
            now: now(),
            max_bytes: None,
        };
        let error = Copilot.read_usage(&credit_pot(), &ctx).unwrap_err();
        assert!(matches!(error, Error::Io { path, .. } if path == machine.sessions()));
    }

    #[test]
    fn a_session_counts_with_the_highest_totals_any_of_its_lines_state() {
        let machine = Machine::new();
        let lines = [
            checkpoint(THIS_MONTH, CREDIT, 1),
            checkpoint(THIS_MONTH, 3 * CREDIT, 2),
            checkpoint(THIS_MONTH, 2 * CREDIT, 2),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(3.0));
    }

    #[test]
    fn the_usage_of_the_month_is_the_sum_over_its_sessions() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        machine.write_log(OTHER_SESSION, &[shutdown(THIS_MONTH, 4 * CREDIT, 1)]);
        assert_eq!(machine.share(), of_limit(3.0 + 4.0));
    }

    #[test]
    fn a_session_of_an_earlier_month_does_not_count() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(LAST_MONTH, 3 * CREDIT, 1)]);
        machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
        assert_eq!(machine.share(), of_limit(4.0));
    }

    #[test]
    fn a_session_that_goes_on_in_a_later_month_counts_there_with_what_it_added_only() {
        let machine = Machine::new();
        let lines = [
            checkpoint(LAST_MONTH, 3 * CREDIT, 1),
            checkpoint(THIS_MONTH, 5 * CREDIT, 2),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(5.0 - 3.0));
    }

    #[test]
    fn a_session_resumed_in_a_later_month_leaves_its_premium_requests_in_the_earlier_one() {
        let machine = Machine::new();
        // A long session of last month, closed, and one more request today.
        let lines = [
            checkpoint(LAST_MONTH, 40 * CREDIT, 200),
            shutdown(LAST_MONTH, 40 * CREDIT, 200),
            checkpoint(THIS_MONTH, 41 * CREDIT, 201),
        ];
        machine.write_log(SESSION, &lines);
        let reading = machine.usage(&request_pot(), None).unwrap();
        assert_eq!(reading.windows[0].used, (201.0 - 200.0) / REQUEST_LIMIT);
    }

    #[test]
    fn what_a_session_adds_in_a_month_is_measured_from_what_it_had_reached_before_it() {
        let machine = Machine::new();
        let lines = [
            checkpoint("2026-09-30T08:00:00.000Z", CREDIT, 1),
            checkpoint(LAST_MONTH, 3 * CREDIT, 2),
            checkpoint(THIS_MONTH, 4 * CREDIT, 3),
            checkpoint(THIS_MONTH, 6 * CREDIT, 4),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(6.0 - 3.0));
    }

    #[test]
    fn a_session_killed_in_the_middle_of_a_turn_counts_with_the_records_of_its_calls() {
        let machine = Machine::new();
        // No checkpoint follows: the turn never reached its end.
        let lines = [
            user_call(THIS_MONTH, CREDIT),
            agent_call(THIS_MONTH, 2 * CREDIT),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(1.0 + 2.0));
    }

    #[test]
    fn the_checkpoint_of_a_turn_does_not_count_the_records_of_that_turn_again() {
        let machine = Machine::new();
        let lines = [
            user_call(THIS_MONTH, CREDIT),
            agent_call(THIS_MONTH, 2 * CREDIT),
            checkpoint(THIS_MONTH, 3 * CREDIT, 1),
            shutdown(THIS_MONTH, 3 * CREDIT, 1),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(3.0));
    }

    #[test]
    fn the_records_of_an_open_turn_count_on_top_of_the_turns_before_it() {
        let machine = Machine::new();
        let lines = [
            user_call(THIS_MONTH, CREDIT),
            checkpoint(THIS_MONTH, CREDIT, 1),
            user_call(THIS_MONTH, 2 * CREDIT),
            agent_call(THIS_MONTH, 4 * CREDIT),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(1.0 + 2.0 + 4.0));
    }

    #[test]
    fn a_checkpoint_that_states_more_than_the_records_add_up_to_is_believed() {
        let machine = Machine::new();
        let lines = [
            user_call(THIS_MONTH, CREDIT),
            checkpoint(THIS_MONTH, 5 * CREDIT, 1),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(5.0));
    }

    #[test]
    fn only_a_call_the_user_started_is_a_premium_request() {
        let machine = Machine::new();
        let lines = [
            user_call(THIS_MONTH, CREDIT),
            agent_call(THIS_MONTH, CREDIT),
            agent_call(THIS_MONTH, CREDIT),
            user_call(THIS_MONTH, CREDIT),
        ];
        machine.write_log(SESSION, &lines);
        let reading = machine.usage(&request_pot(), None).unwrap();
        assert_eq!(reading.windows[0].used, (1.0 + 1.0) / REQUEST_LIMIT);
    }

    #[test]
    fn the_premium_requests_of_a_call_are_its_cost() {
        let machine = Machine::new();
        // A model that is billed at a third of a request.
        let line = usage_record(THIS_MONTH, CREDIT, 0.33, "user");
        machine.write_log(SESSION, &[line]);
        let reading = machine.usage(&request_pot(), None).unwrap();
        assert_eq!(reading.windows[0].used, 0.33 / REQUEST_LIMIT);
    }

    #[test]
    fn the_records_of_a_session_of_last_month_do_not_count() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[user_call(LAST_MONTH, 3 * CREDIT)]);
        machine.write_log(OTHER_SESSION, &[user_call(THIS_MONTH, 4 * CREDIT)]);
        assert_eq!(machine.share(), of_limit(4.0));
    }

    #[test]
    fn totals_stated_again_stay_with_the_line_that_stated_them_first() {
        let machine = Machine::new();
        // The session used everything last month and was only closed in this one.
        let lines = [
            checkpoint(LAST_MONTH, 3 * CREDIT, 1),
            shutdown(THIS_MONTH, 3 * CREDIT, 1),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), 0.0);
    }

    #[test]
    fn the_window_counts_premium_requests_when_the_limit_names_them() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 7 * CREDIT, 12)]);
        let reading = machine.usage(&request_pot(), None).unwrap();
        assert_eq!(reading.windows[0].used, 12.0 / REQUEST_LIMIT);
        assert_eq!(
            reading.windows[0].detail.as_deref(),
            Some("12.0 of 300 requests")
        );
    }

    #[test]
    fn the_window_counts_credits_when_the_limit_names_them() {
        let machine = Machine::new();
        let nano = 80_388_000;
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, nano, 12)]);
        let reading = machine.usage(&credit_pot(), None).unwrap();
        assert_eq!(
            reading.windows[0].used,
            nano as f64 / NANO_PER_CREDIT / CREDIT_LIMIT
        );
        assert_eq!(
            reading.windows[0].detail.as_deref(),
            Some("0.1 of 1000 credits")
        );
    }

    #[test]
    fn the_one_window_is_the_utc_month_and_resets_at_the_start_of_the_next() {
        let machine = Machine::new();
        fs::create_dir_all(machine.sessions()).unwrap();
        let reading = machine.usage(&request_pot(), None).unwrap();
        let (start, end) = (
            instant("2026-11-01T00:00:00Z"),
            instant("2026-12-01T00:00:00Z"),
        );
        assert_eq!(reading.windows.len(), 1);
        let window = &reading.windows[0];
        assert_eq!(window.name, "month");
        assert_eq!(window.resets_at, Some(end));
        assert_eq!(window.length_secs, Some(end - start));
        assert_eq!(reading.note, None);
    }

    #[test]
    fn without_a_limit_the_reading_has_no_window_and_a_note_with_both_counts() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 80_388_000, 1)]);
        let reading = machine.usage(&pot(""), None).unwrap();
        assert_eq!(reading.windows, []);
        assert_eq!(
            reading.note.as_deref(),
            Some("0.1 credits and 1 premium requests used since 2026-11-01, limit unknown")
        );
    }

    #[test]
    fn a_reading_is_an_estimate_from_the_session_logs_as_of_now() {
        let machine = Machine::new();
        fs::create_dir_all(machine.sessions()).unwrap();
        let reading = machine.usage(&credit_pot(), None).unwrap();
        assert_eq!(
            (reading.pot.as_str(), reading.source.as_str()),
            ("copilot-work", "copilot-sessions")
        );
        assert!(reading.estimate);
        assert_eq!(reading.observed_at, now());
    }

    #[test]
    fn the_logs_are_those_of_the_pots_own_directory() {
        let machine = Machine::new();
        // The default directory holds a session of another account.
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        let own = machine.home().join(".copilot-work").join(SESSION_STATE);
        fs::create_dir_all(own.join(SESSION)).unwrap();
        let line = checkpoint(THIS_MONTH, 9 * CREDIT, 12);
        fs::write(own.join(SESSION).join(EVENT_LOG), text(&[line])).unwrap();
        let pot = pot("home = \"~/.copilot-work\"");
        assert_eq!(
            machine.usage(&pot, None).unwrap().note.as_deref(),
            Some("9.0 credits and 12 premium requests used since 2026-11-01, limit unknown")
        );
    }

    // ---- the scan ----

    #[test]
    fn the_cache_keeps_size_time_offset_and_the_highest_totals_of_each_log() {
        let machine = Machine::new();
        let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 2)]);
        date(&log, now());
        machine.share();
        let size = fs::metadata(&log).unwrap().len();
        let expected = LogState {
            size,
            modified: now(),
            offset: size,
            at: Some(instant(THIS_MONTH)),
            credits: 3.0,
            requests: 2.0,
            ..LogState::default()
        };
        let cache = machine.cache(&credit_pot());
        assert_eq!(
            cache.logs,
            BTreeMap::from([(SESSION.to_string(), expected)])
        );
    }

    #[test]
    fn the_cache_keeps_the_sums_of_the_records_and_what_was_reached_before_the_month() {
        let machine = Machine::new();
        let lines = [
            user_call(LAST_MONTH, 3 * CREDIT),
            checkpoint(LAST_MONTH, 3 * CREDIT, 1),
            user_call(THIS_MONTH, 2 * CREDIT),
        ];
        machine.write_log(SESSION, &lines);
        machine.share();
        let state = machine.cache(&credit_pot()).logs[SESSION];
        let sums = (state.record_nano, state.record_requests);
        assert_eq!(sums, ((3 * CREDIT + 2 * CREDIT) as f64, 1.0 + 1.0));
        assert_eq!((state.earlier_credits, state.earlier_requests), (3.0, 1.0));
        assert_eq!((state.credits, state.requests), (3.0 + 2.0, 1.0 + 1.0));
        assert_eq!(state.at, Some(instant(THIS_MONTH)));
    }

    #[test]
    fn a_cache_written_before_the_sums_of_the_records_were_kept_is_built_again() {
        let machine = Machine::new();
        let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        let size = fs::metadata(&log).unwrap().len();
        // The state of a log as it was kept before: read to its end, with a
        // count the log does not hold. Believed, it would give nine credits.
        let old = json!({"logs": {SESSION: {
            "size": size, "modified": 0, "offset": size, "in_long_line": false,
            "at": instant(THIS_MONTH), "credits": 9.0, "requests": 1.0,
        }}});
        let file = machine.cache_file(&credit_pot());
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, old.to_string()).unwrap();
        assert_eq!(machine.share(), of_limit(3.0));
    }

    #[test]
    fn only_bytes_after_the_offset_are_read() {
        let machine = Machine::new();
        let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
        assert_eq!(machine.share(), of_limit(1.0));
        // The line that was read now states more, and a line follows it. A
        // scan that started over would find the nine.
        let lines = [
            checkpoint(THIS_MONTH, 9 * CREDIT, 1),
            checkpoint(THIS_MONTH, 2 * CREDIT, 1),
        ];
        fs::write(&log, text(&lines)).unwrap();
        assert_eq!(machine.share(), of_limit(2.0));
    }

    #[test]
    fn a_log_that_shrank_is_read_from_the_start() {
        let machine = Machine::new();
        let first = text(&[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
        let log = machine.write_log(SESSION, &[]);
        // A second line is still being written, so the offset stays behind
        // the first one, which is exactly as long as the log that replaces it.
        fs::write(&log, format!("{first}{{\"type\":\"session.usage_che")).unwrap();
        assert_eq!(machine.share(), of_limit(5.0));
        fs::write(&log, text(&[checkpoint(THIS_MONTH, CREDIT, 1)])).unwrap();
        assert_eq!(machine.share(), of_limit(1.0));
    }

    #[test]
    fn a_log_whose_modification_time_went_backwards_is_read_from_the_start() {
        let machine = Machine::new();
        let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 6 * CREDIT, 1)]);
        date(&log, now());
        assert_eq!(machine.share(), of_limit(6.0));
        // The same size, so nothing but the time tells that it is another log.
        fs::write(&log, text(&[checkpoint(THIS_MONTH, 2 * CREDIT, 1)])).unwrap();
        date(&log, now() - 3_600);
        assert_eq!(machine.share(), of_limit(2.0));
    }

    #[test]
    fn an_offset_beyond_the_end_of_its_log_is_not_believed() {
        let machine = Machine::new();
        let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 2 * CREDIT, 1)]);
        date(&log, now());
        let stale = LogState {
            size: 1,
            modified: now(),
            offset: 1_000_000,
            ..LogState::default()
        };
        let cache = Cache {
            logs: BTreeMap::from([(SESSION.to_string(), stale)]),
        };
        machine
            .store
            .write(&scan_key(&credit_pot().id), &cache)
            .unwrap();
        assert_eq!(machine.share(), of_limit(2.0));
    }

    #[test]
    fn a_scan_cache_of_fifty_thousand_sessions_is_written_and_read_back() {
        let machine = Machine::new();
        let pot = credit_pot();
        let state = |session: u64| LogState {
            size: 4_096 + session,
            modified: now(),
            offset: 4_096 + session,
            at: Some(now()),
            credits: 0.080_388,
            requests: 1.0,
            ..LogState::default()
        };
        // Session directories are named by a UUID, 36 characters long.
        let name = |session: u64| format!("0a1b2c3d-0000-4000-8000-{session:012}");
        let cache = Cache {
            logs: (0..50_000).map(|n| (name(n), state(n))).collect(),
        };
        machine.store.write(&scan_key(&pot.id), &cache).unwrap();
        assert!(fs::metadata(machine.cache_file(&pot)).unwrap().len() > 1024 * 1024);
        assert_eq!(machine.cache(&pot), cache);
    }

    #[test]
    fn a_log_that_is_gone_keeps_its_count_and_drops_its_offset() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
        assert_eq!(machine.share(), of_limit(3.0 + 4.0));
        fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
        assert_eq!(machine.share(), of_limit(3.0 + 4.0));
        let gone = machine.cache(&credit_pot()).logs[SESSION];
        assert!(gone.gone);
        assert_eq!((gone.size, gone.offset, gone.modified), (0, 0, 0));
    }

    #[test]
    fn a_log_that_is_gone_drops_out_once_its_month_is_over() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        machine.write_log(OTHER_SESSION, &[]);
        machine.share();
        fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
        machine.share();
        let next_month = time::next_month_start(now()) + 86_400;
        let ctx = SourceCtx {
            store: &machine.store,
            home: &machine.home(),
            now: next_month,
            max_bytes: None,
        };
        Copilot.read_usage(&credit_pot(), &ctx).unwrap();
        let cache = machine.cache(&credit_pot());
        assert_eq!(cache.logs.keys().collect::<Vec<_>>(), [OTHER_SESSION]);
    }

    #[test]
    fn a_log_that_was_moved_to_another_name_is_counted_once() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        assert_eq!(machine.share(), of_limit(3.0));
        let to = machine.sessions().join(OTHER_SESSION);
        fs::rename(machine.sessions().join(SESSION), &to).unwrap();
        assert_eq!(machine.share(), of_limit(3.0));
        let cache = machine.cache(&credit_pot());
        assert_eq!(cache.logs.keys().collect::<Vec<_>>(), [OTHER_SESSION]);
    }

    #[cfg(unix)]
    #[test]
    fn a_log_whose_replacement_cannot_be_opened_keeps_its_state_until_it_can() {
        use std::os::unix::fs::PermissionsExt;
        let machine = Machine::new();
        let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
        date(&log, now() - 60);
        assert_eq!(machine.share(), of_limit(5.0));
        let before = machine.cache(&credit_pot()).logs[SESSION];
        let lines = [
            user_message(THIS_MONTH),
            checkpoint(THIS_MONTH, 2 * CREDIT, 1),
        ];
        fs::write(&log, text(&lines)).unwrap();
        date(&log, now());
        fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();
        if File::open(&log).is_ok() {
            // Whoever runs this may open any file; nothing can be tried.
            fs::set_permissions(&log, fs::Permissions::from_mode(0o644)).unwrap();
            eprintln!("skipped: a file without permissions can still be opened here");
            return;
        }
        machine.share();
        let kept = machine.cache(&credit_pot()).logs[SESSION];
        fs::set_permissions(&log, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(kept, before);
        assert_eq!(machine.share(), of_limit(2.0));
    }

    #[test]
    fn a_gone_log_that_turns_up_again_is_counted_once() {
        let machine = Machine::new();
        let lines = [checkpoint(THIS_MONTH, 3 * CREDIT, 1)];
        machine.write_log(SESSION, &lines);
        machine.write_log(OTHER_SESSION, &[]);
        assert_eq!(machine.share(), of_limit(3.0));
        fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
        assert_eq!(machine.share(), of_limit(3.0));
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(3.0));
    }

    #[test]
    fn a_log_written_anew_with_a_later_time_and_more_bytes_is_read_from_the_start() {
        let machine = Machine::new();
        let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
        date(&log, now() - 60);
        assert_eq!(machine.share(), of_limit(5.0));
        // Another log in its place: a longer first line, so a newline does
        // not end where the old one ended, and a count below the old one.
        let lines = [
            user_message(THIS_MONTH),
            checkpoint(THIS_MONTH, 2 * CREDIT, 1),
        ];
        fs::write(&log, text(&lines)).unwrap();
        date(&log, now());
        assert_eq!(machine.share(), of_limit(2.0));
    }

    #[test]
    fn a_last_line_without_a_newline_waits_for_the_next_scan() {
        let machine = Machine::new();
        let first = text(&[checkpoint(THIS_MONTH, CREDIT, 1)]);
        let log = machine.write_log(SESSION, &[]);
        // The second line is complete but for its newline.
        let second = checkpoint(THIS_MONTH, 2 * CREDIT, 1);
        fs::write(&log, format!("{first}{second}")).unwrap();
        assert_eq!(machine.share(), of_limit(1.0));
        assert_eq!(
            machine.cache(&credit_pot()).logs[SESSION].offset,
            first.len() as u64
        );
        append(&log, "\n");
        assert_eq!(machine.share(), of_limit(2.0));
    }

    #[test]
    fn an_unfinished_last_line_is_charged_to_the_limit_once_and_not_on_every_scan() {
        let machine = Machine::new();
        let log = machine.write_log(SESSION, &[]);
        let unfinished = checkpoint(THIS_MONTH, 2 * CREDIT, 1);
        fs::write(&log, &unfinished).unwrap();
        machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
        // The limit is used up by the unfinished line of the first log.
        let limit = Some(unfinished.len() as u64);
        assert_eq!(machine.usage(&credit_pot(), limit), None);
        let reading = machine.usage(&credit_pot(), limit).unwrap();
        assert_eq!(reading.windows[0].used, of_limit(4.0));
    }

    #[test]
    fn a_line_that_does_not_contain_the_name_of_a_totals_event_is_not_parsed() {
        let machine = Machine::new();
        // An escaped underscore: the same event name to a JSON parser, and
        // not the name to a search of the text.
        let hidden = checkpoint(THIS_MONTH, 9 * CREDIT, 1)
            .replace("usage_checkpoint", "usage\\u005fcheckpoint");
        assert!(totals_of_line(&hidden).is_some());
        machine.write_log(SESSION, &[hidden, checkpoint(THIS_MONTH, CREDIT, 1)]);
        assert_eq!(machine.share(), of_limit(1.0));
    }

    #[test]
    fn a_line_that_is_not_utf8_is_passed_over() {
        let machine = Machine::new();
        let log = machine.write_log(SESSION, &[]);
        let mut bytes = b"\xff session.shutdown \xfe\n".to_vec();
        bytes.extend(text(&[checkpoint(THIS_MONTH, CREDIT, 1)]).as_bytes());
        fs::write(&log, bytes).unwrap();
        assert_eq!(machine.share(), of_limit(1.0));
    }

    #[test]
    fn a_line_longer_than_one_mebibyte_is_passed_over() {
        let machine = Machine::new();
        let too_long = MEBIBYTE + 1;
        let lines = [
            padded_checkpoint(THIS_MONTH, 9 * CREDIT, too_long),
            checkpoint(THIS_MONTH, CREDIT, 1),
        ];
        assert!(totals_of_line(&lines[0]).is_some());
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(1.0));
    }

    #[test]
    fn a_line_of_exactly_one_mebibyte_is_read() {
        let machine = Machine::new();
        let lines = [
            padded_checkpoint(THIS_MONTH, 9 * CREDIT, MEBIBYTE),
            checkpoint(THIS_MONTH, CREDIT, 1),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(9.0));
    }

    #[test]
    fn the_rest_of_a_long_line_is_not_a_line_of_its_own() {
        let machine = Machine::new();
        let filler = "x".repeat(MEBIBYTE + 1);
        // Cut after the filler, what remains of the first line is a totals line.
        let lines = [
            format!("{filler}{}", checkpoint(THIS_MONTH, 9 * CREDIT, 1)),
            checkpoint(THIS_MONTH, CREDIT, 1),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.share(), of_limit(1.0));
    }

    #[test]
    fn a_scan_that_stops_inside_a_long_line_goes_on_passing_it_over() {
        let machine = Machine::new();
        let filler = "x".repeat(MEBIBYTE + 1);
        let first_piece = filler.len() as u64;
        let lines = [
            format!("{filler}{}", checkpoint(THIS_MONTH, 9 * CREDIT, 1)),
            checkpoint(THIS_MONTH, CREDIT, 1),
        ];
        machine.write_log(SESSION, &lines);
        assert_eq!(machine.usage(&credit_pot(), Some(first_piece)), None);
        let state = machine.cache(&credit_pot()).logs[SESSION];
        assert_eq!((state.offset, state.in_long_line), (first_piece, true));
        assert_eq!(machine.share(), of_limit(1.0));
    }

    #[test]
    fn a_scan_that_reaches_its_limit_gives_no_reading_and_stores_how_far_it_came() {
        let machine = Machine::new();
        let first = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
        let limit = fs::metadata(&first).unwrap().len();
        assert_eq!(machine.usage(&credit_pot(), Some(limit)), None);
        let cache = machine.cache(&credit_pot());
        assert_eq!(
            (cache.logs[SESSION].offset, cache.logs[OTHER_SESSION].offset),
            (limit, 0)
        );
    }

    #[test]
    fn a_scan_that_stopped_goes_on_where_it_stopped() {
        let machine = Machine::new();
        let first = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
        let limit = fs::metadata(&first).unwrap().len();
        assert_eq!(machine.usage(&credit_pot(), Some(limit)), None);
        // The same limit is enough now: only the second log is still unread.
        let reading = machine.usage(&credit_pot(), Some(limit)).unwrap();
        assert_eq!(reading.windows[0].used, of_limit(3.0 + 4.0));
    }

    #[test]
    fn a_limit_that_is_exactly_enough_does_not_stop_the_scan() {
        let machine = Machine::new();
        let first = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        let second = machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
        let both = fs::metadata(&first).unwrap().len() + fs::metadata(&second).unwrap().len();
        let reading = machine.usage(&credit_pot(), Some(both)).unwrap();
        assert_eq!(reading.windows[0].used, of_limit(3.0 + 4.0));
    }

    #[test]
    fn a_limit_of_nothing_reads_nothing() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        assert_eq!(machine.usage(&credit_pot(), Some(0)), None);
        assert_eq!(machine.cache(&credit_pot()).logs[SESSION].offset, 0);
    }

    #[test]
    fn a_scan_with_nothing_new_to_read_is_not_stopped_by_its_limit() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        assert_eq!(machine.share(), of_limit(3.0));
        let reading = machine.usage(&credit_pot(), Some(0)).unwrap();
        assert_eq!(reading.windows[0].used, of_limit(3.0));
    }

    #[test]
    fn a_scan_stops_at_the_end_of_a_line_and_never_inside_one() {
        let machine = Machine::new();
        let lines = [
            checkpoint(THIS_MONTH, CREDIT, 1),
            checkpoint(THIS_MONTH, 2 * CREDIT, 1),
        ];
        machine.write_log(SESSION, &lines);
        // One byte is less than any line, and still the first one is taken in.
        assert_eq!(machine.usage(&credit_pot(), Some(1)), None);
        let state = machine.cache(&credit_pot()).logs[SESSION];
        assert_eq!(state.offset, text(&lines[..1]).len() as u64);
        assert_eq!(state.credits, 1.0);
        let reading = machine.usage(&credit_pot(), Some(1)).unwrap();
        assert_eq!(reading.windows[0].used, of_limit(2.0));
    }

    #[test]
    fn sessions_are_read_in_sorted_order() {
        let machine = Machine::new();
        let names: Vec<String> = (0..12).map(|n| format!("session-{n:02}")).collect();
        // Created last to first, so that no file system lists them sorted by
        // the order they were made in.
        for name in names.iter().rev() {
            machine.write_log(name, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
        }
        let one = fs::metadata(machine.log("session-00")).unwrap().len();
        assert_eq!(machine.usage(&credit_pot(), Some(4 * one)), None);
        let cache = machine.cache(&credit_pot());
        let read: Vec<&String> = names
            .iter()
            .filter(|name| cache.logs[*name].offset > 0)
            .collect();
        assert_eq!(read, names.iter().take(4).collect::<Vec<_>>());
    }

    #[cfg(unix)]
    #[test]
    fn a_log_behind_a_symbolic_link_is_not_read() {
        let machine = Machine::new();
        let elsewhere = machine.root.path().join("elsewhere.jsonl");
        fs::write(&elsewhere, text(&[checkpoint(THIS_MONTH, 9 * CREDIT, 1)])).unwrap();
        fs::create_dir_all(machine.sessions().join(SESSION)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, machine.log(SESSION)).unwrap();
        machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
        assert_eq!(machine.share(), of_limit(1.0));
    }

    #[cfg(unix)]
    #[test]
    fn a_session_directory_behind_a_symbolic_link_is_not_read() {
        let machine = Machine::new();
        let elsewhere = machine.root.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        let line = checkpoint(THIS_MONTH, 9 * CREDIT, 1);
        fs::write(elsewhere.join(EVENT_LOG), text(&[line])).unwrap();
        machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
        std::os::unix::fs::symlink(&elsewhere, machine.sessions().join(SESSION)).unwrap();
        assert_eq!(machine.share(), of_limit(1.0));
    }

    #[test]
    fn a_log_that_is_not_a_regular_file_is_not_read() {
        let machine = Machine::new();
        fs::create_dir_all(machine.log(SESSION)).unwrap();
        machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
        assert_eq!(machine.share(), of_limit(1.0));
        let cache = machine.cache(&credit_pot());
        assert_eq!(cache.logs.keys().collect::<Vec<_>>(), [OTHER_SESSION]);
    }

    #[test]
    fn a_file_directly_in_session_state_is_not_a_session() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
        let stray = machine.sessions().join(EVENT_LOG);
        fs::write(stray, text(&[checkpoint(THIS_MONTH, 9 * CREDIT, 1)])).unwrap();
        assert_eq!(machine.share(), of_limit(1.0));
    }

    #[test]
    fn a_cache_that_cannot_be_read_is_built_again() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        let file = machine.cache_file(&credit_pot());
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{ not json").unwrap();
        assert_eq!(machine.share(), of_limit(3.0));
        assert_eq!(machine.cache(&credit_pot()).logs[SESSION].credits, 3.0);
    }

    #[test]
    fn a_scan_that_learned_nothing_leaves_the_cache_file_alone() {
        let machine = Machine::new();
        machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
        machine.share();
        // The same cache in another spelling: a write would bring back the
        // store's own.
        let file = machine.cache_file(&credit_pot());
        let compact = serde_json::to_string(&machine.cache(&credit_pot())).unwrap();
        fs::write(&file, &compact).unwrap();
        assert_eq!(machine.share(), of_limit(3.0));
        assert_eq!(fs::read_to_string(&file).unwrap(), compact);
    }

    // ---- usage command ----

    #[test]
    fn the_client_has_no_usage_command() {
        let home = Path::new("/home/example-user");
        assert_eq!(Copilot.usage_command(&credit_pot(), home), None);
    }

    #[test]
    fn output_of_a_usage_command_holds_no_usage() {
        let machine = Machine::new();
        let ctx = SourceCtx {
            store: &machine.store,
            home: &machine.home(),
            now: now(),
            max_bytes: None,
        };
        let absorbed = Copilot.absorb_usage(&credit_pot(), "Example output", &ctx);
        assert_eq!(absorbed.unwrap(), None);
    }

    // ---- handing over a task ----

    /// The home directory of the fixtures that touch no file.
    fn home() -> &'static Path {
        Path::new("/home/example-user")
    }

    #[test]
    fn a_task_goes_to_the_program_copilot() {
        assert_eq!(Copilot.program(), "copilot");
        let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
        assert_eq!(plan.program, "copilot");
    }

    #[test]
    fn the_prompt_is_handed_over_on_standard_input_and_not_as_an_argument() {
        let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
        assert_eq!(plan.stdin.as_deref(), Some(PROMPT));
        assert!(!plan.args.iter().any(|arg| arg.contains(PROMPT)));
    }

    #[test]
    fn a_reading_task_may_neither_run_commands_nor_write() {
        let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
        assert_eq!(
            plan.args,
            [
                "--no-ask-user",
                "-s",
                "--deny-tool=shell",
                "--deny-tool=write"
            ]
        );
    }

    #[test]
    fn a_writing_task_may_write_and_not_run_commands() {
        let plan = Copilot.exec_plan(&pot(""), RunMode::Write, PROMPT, home());
        assert_eq!(
            plan.args,
            [
                "--no-ask-user",
                "-s",
                "--allow-tool=write",
                "--deny-tool=shell"
            ]
        );
    }

    #[test]
    fn a_full_task_may_use_every_tool() {
        let plan = Copilot.exec_plan(&pot(""), RunMode::Full, PROMPT, home());
        assert_eq!(plan.args, ["--no-ask-user", "-s", "--allow-all-tools"]);
    }

    #[test]
    fn the_arguments_of_the_pot_come_last_with_the_home_directory_filled_in() {
        let pot = pot("args = [\"--model\", \"example-model\", \"--agent\", \"~/shared\"]");
        let plan = Copilot.exec_plan(&pot, RunMode::Full, PROMPT, home());
        let shared = home().join("shared").to_string_lossy().into_owned();
        let tail: Vec<&str> = plan.args.iter().skip(3).map(String::as_str).collect();
        assert_eq!(tail, ["--model", "example-model", "--agent", &shared]);
    }

    #[test]
    fn a_task_always_gets_the_directory_of_its_pot() {
        let own = Copilot.exec_plan(
            &pot("home = \"~/.copilot-work\""),
            RunMode::Read,
            PROMPT,
            home(),
        );
        let default = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
        let variable = |dir: &str| {
            let dir = home().join(dir).to_string_lossy().into_owned();
            BTreeMap::from([("COPILOT_HOME".to_string(), dir)])
        };
        assert_eq!(own.env, variable(".copilot-work"));
        assert_eq!(default.env, variable(DEFAULT_HOME));
    }

    #[test]
    fn a_plan_removes_no_variable_itself() {
        let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
        assert_eq!(plan.env_remove, Vec::<String>::new());
    }

    // ---- accounts and sessions ----

    #[test]
    fn the_account_variables_are_tokens_hosts_the_directory_and_the_provider() {
        let expected = [
            "COPILOT_GITHUB_TOKEN",
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "COPILOT_HOME",
            "GH_HOST",
            "COPILOT_GH_HOST",
            "COPILOT_PROVIDER_BASE_URL",
            "COPILOT_PROVIDER_TYPE",
            "COPILOT_PROVIDER_API_KEY",
            "COPILOT_PROVIDER_API_KEY_COMMAND",
            "COPILOT_PROVIDER_BEARER_TOKEN",
            "COPILOT_PROVIDERS_CONFIG",
            "COPILOT_ALLOW_ALL",
        ];
        assert_eq!(Copilot.account_env(), expected);
    }

    #[test]
    fn a_providers_file_chooses_the_provider_and_is_removed_like_the_provider_variables() {
        assert!(Copilot.account_env().contains(&"COPILOT_PROVIDERS_CONFIG"));
    }

    #[test]
    fn a_task_does_not_inherit_the_permission_to_run_every_tool() {
        assert!(Copilot.account_env().contains(&"COPILOT_ALLOW_ALL"));
    }

    #[test]
    fn a_command_inside_a_session_learns_the_session_from_the_agent_session_variable() {
        assert_eq!(Copilot.session_env(), Some("COPILOT_AGENT_SESSION_ID"));
    }

    /// An environment in which `COPILOT_HOME` has this value and nothing else
    /// is set.
    fn copilot_home(value: &'static str) -> impl Fn(&str) -> Option<String> {
        move |name| (name == "COPILOT_HOME").then(|| value.to_string())
    }

    /// An environment without any variable.
    fn nothing_set(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn the_directory_variable_is_copilot_home() {
        assert_eq!(Copilot.dir_env(), Some("COPILOT_HOME"));
    }

    #[test]
    fn a_session_without_the_variable_draws_from_the_pot_in_the_default_directory() {
        assert!(Copilot.owns_session(&pot(""), &nothing_set, home()));
        let elsewhere = pot("home = \"~/.copilot-work\"");
        assert!(!Copilot.owns_session(&elsewhere, &nothing_set, home()));
    }

    #[test]
    fn a_session_draws_from_the_pot_whose_directory_the_variable_names() {
        let env = copilot_home("/home/example-user/.copilot-work");
        assert!(Copilot.owns_session(&pot("home = \"~/.copilot-work\""), &env, home()));
        assert!(!Copilot.owns_session(&pot(""), &env, home()));
    }

    #[test]
    fn the_two_directories_are_compared_in_normalized_form() {
        let env = copilot_home("/home/example-user/./.copilot-work/");
        assert!(Copilot.owns_session(&pot("home = \"~/.copilot-work\""), &env, home()));
    }

    #[test]
    fn an_empty_variable_counts_as_unset() {
        assert!(Copilot.owns_session(&pot(""), &copilot_home(""), home()));
    }

    #[test]
    fn on_windows_two_directories_are_the_same_whatever_their_case() {
        let (one, other) = (
            Path::new("C:\\Users\\Example\\.copilot"),
            Path::new("c:/users/example/.COPILOT"),
        );
        assert!(same_dir(one, other, true));
    }

    #[test]
    fn off_windows_case_tells_two_directories_apart() {
        let (one, other) = (
            Path::new("/home/example-user/.copilot"),
            Path::new("/home/example-user/.Copilot"),
        );
        assert!(!same_dir(one, other, false));
        assert!(same_dir(one, one, false));
    }

    // ---- the hook file ----

    /// Where the program is installed in the fixtures.
    fn exe() -> &'static Path {
        Path::new("/usr/local/bin/tokendealer")
    }

    /// The hook file for a configuration that refuses nothing.
    const HOOK_FILE_TEXT: &str = r#"{
  "version": 1,
  "hooks": {
    "userPromptSubmitted": [
      {
        "type": "command",
        "bash": "/usr/local/bin/tokendealer hook copilot userPromptSubmitted",
        "powershell": "/usr/local/bin/tokendealer hook copilot userPromptSubmitted",
        "timeoutSec": 5
      }
    ]
  }
}
"#;

    /// The plans for installing into `home`.
    fn install(config: &Config, home: &Path) -> Vec<FilePlan> {
        Copilot.install_plan(config, exe(), home, false).unwrap()
    }

    /// The names of the events a planned hook file asks for, in file order.
    fn hooked(plan: &FilePlan) -> Vec<String> {
        let file: Value = serde_json::from_str(&plan.content).unwrap();
        file["hooks"].as_object().unwrap().keys().cloned().collect()
    }

    #[test]
    fn without_a_copilot_pot_the_hook_file_goes_into_the_default_directory() {
        let plans = install(&config(""), home());
        let expected = home().join(DEFAULT_HOME).join("hooks").join(HOOK_FILE);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].path, expected);
    }

    #[test]
    fn each_distinct_directory_of_the_copilot_pots_gets_one_hook_file() {
        let pots = [
            pot_table("copilot-work", "home = \"~/.copilot-work\""),
            pot_table("copilot-other", "home = \"~/.copilot-other\""),
            // The same directory as the first, written another way.
            pot_table("copilot-again", "home = \"~/.copilot-work/\""),
        ];
        let plans = install(&config(&pots.concat()), home());
        let paths: Vec<PathBuf> = plans.into_iter().map(|plan| plan.path).collect();
        let hook_file = |dir: &str| home().join(dir).join("hooks").join(HOOK_FILE);
        assert_eq!(
            paths,
            [hook_file(".copilot-work"), hook_file(".copilot-other")]
        );
    }

    #[test]
    fn the_pots_of_other_clients_get_no_copilot_hook_file() {
        let kiro = "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\nhome = \"~/.kiro-work\"\n";
        let plans = install(&config(kiro), home());
        let expected = home().join(DEFAULT_HOME).join("hooks").join(HOOK_FILE);
        assert_eq!(
            plans.into_iter().map(|plan| plan.path).collect::<Vec<_>>(),
            [expected]
        );
    }

    #[test]
    fn the_hook_file_is_pretty_json_with_both_shells_and_a_final_newline() {
        let plans = install(&config(""), home());
        assert_eq!(plans[0].content, HOOK_FILE_TEXT);
    }

    #[test]
    fn each_command_is_quoted_for_the_shell_that_will_read_it() {
        let exe = Path::new("/home/example user/bin/tokendealer");
        let plans = Copilot
            .install_plan(&config(""), exe, home(), false)
            .unwrap();
        let file: Value = serde_json::from_str(&plans[0].content).unwrap();
        let entry = &file["hooks"]["userPromptSubmitted"][0];
        let command = |shell| {
            let event = Some("userPromptSubmitted");
            install::hook_command(exe, shell, ClientKind::Copilot, event).unwrap()
        };
        assert_eq!(entry["bash"], command(Shell::Posix));
        assert_eq!(entry["powershell"], command(Shell::PowerShell));
        assert_ne!(entry["bash"], entry["powershell"]);
    }

    #[test]
    fn a_configuration_that_refuses_nothing_gets_no_tool_hook() {
        let plans = install(&config(""), home());
        assert_eq!(hooked(&plans[0]), ["userPromptSubmitted"]);
    }

    #[test]
    fn every_hook_that_is_installed_can_say_something_or_refuse_something() {
        // A session-start hook can do neither: what it answers reaches nobody.
        let settings = "[settings]\non_mismatch = \"block\"\n";
        for config in [config(""), config(settings)] {
            for name in hooked(&install(&config, home())[0]) {
                let kind = Copilot.parse_event(Some(&name), "{}").unwrap().kind;
                assert!(
                    Copilot.takes_context(kind) || Copilot.can_block(kind),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn blocking_without_a_profile_adds_the_tool_hook() {
        let settings = "[settings]\nunknown_profile = \"block\"\n";
        let plans = install(&config(settings), home());
        assert_eq!(hooked(&plans[0]), ["userPromptSubmitted", "preToolUse"]);
    }

    #[test]
    fn blocking_on_a_mismatch_adds_the_tool_hook() {
        let settings = "[settings]\non_mismatch = \"block\"\n";
        let plans = install(&config(settings), home());
        assert_eq!(hooked(&plans[0]), ["userPromptSubmitted", "preToolUse"]);
    }

    #[test]
    fn every_event_the_hook_file_names_is_read_back_as_that_event() {
        let settings = "[settings]\non_mismatch = \"block\"\n";
        let plans = install(&config(settings), home());
        let file: Value = serde_json::from_str(&plans[0].content).unwrap();
        let kinds = [EventKind::PromptSubmit, EventKind::PreToolUse];
        for ((name, entries), kind) in file["hooks"].as_object().unwrap().iter().zip(kinds) {
            let command = entries[0]["bash"].as_str().unwrap();
            let event_arg = command.split(' ').next_back();
            assert_eq!(event_arg, Some(name.as_str()));
            let event = Copilot.parse_event(event_arg, "{}").unwrap();
            assert_eq!(event.kind, kind);
        }
    }

    #[test]
    fn a_plan_for_a_missing_file_was_computed_from_nothing() {
        let machine = Machine::new();
        let plans = install(&config(""), &machine.home());
        assert_eq!(plans[0].before, None);
    }

    #[test]
    fn a_plan_carries_the_content_the_file_has() {
        let machine = Machine::new();
        let file = machine
            .home()
            .join(DEFAULT_HOME)
            .join("hooks")
            .join(HOOK_FILE);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{\"version\":1,\"hooks\":{}}\n").unwrap();
        let plans = install(&config(""), &machine.home());
        assert_eq!(
            plans[0].before.as_deref(),
            Some("{\"version\":1,\"hooks\":{}}\n")
        );
    }

    #[test]
    fn the_hook_file_is_ours_alone_and_gets_no_backup() {
        let plans = install(&config(""), home());
        assert!(!plans[0].backup);
    }

    #[test]
    fn a_plan_says_in_one_line_what_the_file_is_for() {
        let plans = install(&config(""), home());
        assert!(!plans[0].what.is_empty());
        assert_eq!(plans[0].what.lines().count(), 1);
    }

    #[test]
    fn installing_twice_changes_nothing_the_second_time() {
        let machine = Machine::new();
        for plan in install(&config(""), &machine.home()) {
            assert!(install::apply(&plan, now()).unwrap().changed);
        }
        let again = install(&config(""), &machine.home());
        assert_eq!(again[0].before.as_deref(), Some(HOOK_FILE_TEXT));
        assert!(!install::apply(&again[0], now()).unwrap().changed);
    }

    #[test]
    fn removing_deletes_the_hook_file() {
        let machine = Machine::new();
        let installed = install(&config(""), &machine.home());
        install::apply(&installed[0], now()).unwrap();
        let removal = Copilot
            .install_plan(&config(""), exe(), &machine.home(), true)
            .unwrap();
        assert_eq!(removal.len(), 1);
        assert_eq!(
            (removal[0].content.as_str(), removal[0].backup),
            ("", false)
        );
        assert_eq!(removal[0].before.as_deref(), Some(HOOK_FILE_TEXT));
        assert!(install::apply(&removal[0], now()).unwrap().changed);
        assert!(!installed[0].path.exists());
    }

    #[test]
    fn removing_a_hook_file_that_is_not_there_is_no_plan_at_all() {
        let machine = Machine::new();
        let removal = Copilot
            .install_plan(&config(""), exe(), &machine.home(), true)
            .unwrap();
        assert_eq!(removal, []);
    }

    #[test]
    fn a_program_path_no_hook_file_can_hold_is_a_usage_error() {
        let error = Copilot
            .install_plan(&config(""), Path::new(""), home(), false)
            .unwrap_err();
        assert!(matches!(error, Error::Usage(_)));
    }
}
