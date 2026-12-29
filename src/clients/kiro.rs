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

mod cache;
mod calibration;
mod hooks;
mod install_plan;
mod lines;
mod period;
mod run_plan;
mod runs;
mod scan;
mod usage;

use std::path::{Path, PathBuf};

use crate::clients::{
    Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput, Model, RunKey,
    RunMode, RunUsage, SourceCtx, Tally,
};
use crate::config::{Config, Pot, Unit};
use crate::error::Result;
use crate::paths::Env;
use crate::quota::Reading;

/// The adapter for Kiro.
pub struct Kiro;

/// The program that is started.
const PROGRAM: &str = "kiro-cli";

/// The client's directory below the home directory.
const DEFAULT_HOME: &str = ".kiro";

impl Client for Kiro {
    /// Kiro, the IDE and the command-line client alike.
    fn kind(&self) -> ClientKind {
        ClientKind::Kiro
    }

    /// `kiro-cli`.
    fn program(&self) -> &'static str {
        PROGRAM
    }

    /// `execute_bash` and `shell`.
    ///
    /// Measured on this machine with `kiro-cli` 3.7.0: the session logs in
    /// `~/.kiro/sessions` hold `execute_bash` calls (the name in the local
    /// `PreToolUse` hook that matches shell calls) and `shell` calls with a
    /// `command` input, which is the name of the v3 engine and of the tool
    /// list in the example agent file. That a hook payload carries `shell`
    /// under `tool_name` was not captured: it is an assumption, and listing
    /// both only costs that a custom tool of this name could use the
    /// allowance.
    fn shell_tools(&self) -> &'static [&'static str] {
        &["execute_bash", "shell"]
    }

    /// Credits, which is all Kiro counts.
    fn limit_units(&self) -> &'static [Unit] {
        &[Unit::Credits]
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

    /// The payload is read into a struct of exactly `session_id`, `cwd`,
    /// `hook_event_name`, `tool_name` and the `command` of `tool_input`; the
    /// prompt and the other members of the tool input are skipped unread. A
    /// member of another type, or one that is empty, counts as absent.
    ///
    /// The event is named by `hook_event_name`; `event_arg` is only used when
    /// the payload has none. `SessionStart` and `AgentSpawn` are a session
    /// start, `UserPromptSubmit` a prompt, `PreToolUse`, `Stop` and
    /// `SessionEnd` themselves, and every other name, or none, is
    /// [`EventKind::Other`].
    fn parse_event(&self, event_arg: Option<&str>, payload: &str) -> Result<Event> {
        hooks::parse_event(event_arg, payload)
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
        hooks::render(event, decision)
    }

    /// The credits of the current period, from the session logs below the
    /// pot's directory and, when there is one, the calibration at
    /// `kiro/<pot>.calibration.json` in the state directory.
    ///
    /// **The scan** covers `sessions/<workspace>/<session>/messages.jsonl`,
    /// two levels and no deeper. Listings are sorted, only regular files are
    /// opened, and no symbolic link inside `sessions` is followed. It is
    /// incremental: per log the cache at `kiro/<pot>.scan.json` keeps size,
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
        usage::read_usage(pot, ctx)
    }

    /// The counts of the current period and of the day from the same logs.
    /// A handed-over task runs on the v2 engine, whose sessions the scan does
    /// not read, so runs are missing from the end of the client's own count
    /// on, or from the start of the period.
    fn tally(&self, pot: &Pot, ctx: &SourceCtx) -> Result<Option<Tally>> {
        usage::tally(pot, ctx)
    }

    /// What the session of the run in `sessions/cli` was metered at once its
    /// turn has ended, and until then the number of answers in its message
    /// log. The client takes no id for a new session, so the session is the
    /// earliest one created in the run's directory since the run began.
    fn run_usage(&self, pot: &Pot, home: &Path, run: &RunKey) -> Option<RunUsage> {
        runs::run_usage(pot, home, run)
    }

    /// Half a credit, before the multiplier of the model.
    fn credits_per_call(&self) -> f64 {
        0.5
    }

    /// `kiro-cli chat --v2 --no-interactive /usage`, with nothing on standard
    /// input: the v2 engine prints the plan's count and ends.
    fn usage_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
        Some(run_plan::usage_command())
    }

    /// `kiro-cli chat --list-models --format json`, which prints the models
    /// with their credit multiplier and asks no model anything.
    fn models_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
        Some(run_plan::models_command())
    }

    /// The `models` of that JSON: `model_id`, with the multiplier and the
    /// unit as the note, and `default` in front for `default_model`.
    fn parse_models(&self, output: &str) -> Vec<Model> {
        run_plan::parse_model_list(output)
    }

    /// Store the calibration found in the output at
    /// `kiro/<pot>.calibration.json` and return the reading that [`Client::read_usage`] now gives. Text
    /// without usage is `Ok(None)` and stores nothing.
    fn absorb_usage(&self, pot: &Pot, output: &str, ctx: &SourceCtx) -> Result<Option<Reading>> {
        usage::absorb_usage(pot, output, ctx)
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
        run_plan::exec_plan(pot, mode, prompt, home)
    }

    /// See [`Client::client_dirs`].
    fn client_dirs(&self, config: &Config, home: &Path) -> Vec<PathBuf> {
        install_plan::client_dirs(config, home, cfg!(windows))
    }

    /// One `tokendealer.json` in `hooks/` of each distinct directory of the
    /// configured Kiro pots, or of the default directory when there is none,
    /// with a `SessionStart` and a `UserPromptSubmit` hook that run
    /// `<exe> hook kiro`, and a `PreToolUse` hook, which is always added,
    /// whatever the global settings say, because a project file may tighten a
    /// setting to a refusal and the hook decides at run time.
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
        install_plan::plans(config, exe, home, remove)
    }
}

#[cfg(test)]
mod tests;
