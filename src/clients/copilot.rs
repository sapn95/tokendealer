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
//! so the hook command does. Only `sessionId`, `cwd`, `toolName` and the
//! `command` of `toolArgs` are read here, never the prompt. `toolArgs` is
//! documented as a string that holds a JSON object; an object is read as well. A hook answers with JSON on standard output and exit code 0:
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

mod accounts;
mod hooks;
mod install_plan;
mod lines;
mod reading;
mod run_plan;
mod scan;
mod state;

use std::path::{Path, PathBuf};

use crate::clients::pots::owns_session;
use crate::clients::{
    Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput, Model, RunKey,
    RunMode, RunUsage, Siblings, SourceCtx, Tally,
};
use crate::config::{Config, Pot, Unit};
use crate::error::Result;
use crate::paths::Env;
use crate::quota::Reading;

/// The adapter for GitHub Copilot CLI.
pub struct Copilot;

/// The program that is started.
const PROGRAM: &str = "copilot";

/// The client's directory when neither the pot nor `COPILOT_HOME` names one.
const DEFAULT_HOME: &str = ".copilot";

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

impl Client for Copilot {
    /// GitHub Copilot CLI.
    fn kind(&self) -> ClientKind {
        ClientKind::Copilot
    }

    /// `copilot`.
    fn program(&self) -> &'static str {
        PROGRAM
    }

    /// `bash` and `powershell`.
    ///
    /// Measured on this machine with Copilot CLI 1.0.117: `copilot help
    /// hooks` shows the matcher `bash|powershell` for a `preToolUse` hook,
    /// which is a regular expression over the whole tool name, and the
    /// session state holds `bash` calls. `shell` is the name of a permission
    /// rule (`--allow-tool='shell(...)'`), not of a tool, so it is not listed.
    fn shell_tools(&self) -> &'static [&'static str] {
        &["bash", "powershell"]
    }

    /// `COPILOT_GITHUB_TOKEN`, `GH_TOKEN`, `GITHUB_TOKEN`, `COPILOT_HOME`,
    /// `GH_HOST`, `COPILOT_GH_HOST`, and the variables that switch to another
    /// model provider: `COPILOT_PROVIDER_BASE_URL`, `COPILOT_PROVIDER_TYPE`,
    /// `COPILOT_PROVIDER_API_KEY`, `COPILOT_PROVIDER_API_KEY_COMMAND`,
    /// `COPILOT_PROVIDER_BEARER_TOKEN` and the providers file,
    /// `COPILOT_PROVIDERS_CONFIG`. `COPILOT_ALLOW_ALL` is among them although
    /// it chooses no account: it would lift the limits of read and write
    /// mode. `ACCOUNT_ENV` gives the reason for each of the last two.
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
    /// without confirmation"; see `ACCOUNT_ENV`.
    fn mode_env(&self) -> &'static [&'static str] {
        &[ALLOW_ALL_ENV]
    }

    /// `COPILOT_HOME`.
    fn dir_env(&self) -> Option<&'static str> {
        Some(HOME_ENV)
    }

    /// `~/.copilot-<suffix>`, where there is a `config.json` or a
    /// `session-state`: the two things this adapter reads of a directory.
    fn home_siblings(&self) -> Option<Siblings> {
        Some(Siblings {
            prefix: ".copilot-",
            markers: &[accounts::CONFIG_FILE, reading::SESSION_STATE],
        })
    }

    /// The logins that `config.json` of the directory lists under
    /// `loggedInUsers`; the file a pot's `require` entry reads.
    fn accounts(&self, dir: &Path) -> Vec<String> {
        accounts::logins(dir)
    }

    /// `config.json` of the directory.
    fn account_file(&self, dir: &Path) -> Option<PathBuf> {
        Some(dir.join(accounts::CONFIG_FILE))
    }

    /// Premium requests, which most plans count, and credits, which
    /// usage-billed plans count.
    fn limit_units(&self) -> &'static [Unit] {
        &[Unit::Requests, Unit::Credits]
    }

    /// True when `COPILOT_HOME`, or `.copilot` below the home directory
    /// without it, is the pot's directory. The two are compared in
    /// [`crate::paths::normalize`]d form, on Windows without regard to ASCII
    /// case. The variable is asked of [`Client::dir_env`], so that this rule
    /// and `doctor` read the same one.
    fn owns_session(&self, pot: &Pot, env: Env, home: &Path) -> bool {
        owns_session(pot, self.dir_env(), DEFAULT_HOME, env, home, cfg!(windows))
    }

    /// The event is named by `event_arg`: `sessionStart`, `userPromptSubmitted`,
    /// `preToolUse`, `agentStop` and `sessionEnd`, matched without regard to
    /// ASCII case; anything else, and a missing name, is [`EventKind::Other`].
    /// The session id is `sessionId` and the directory is `cwd`; nothing else
    /// of the payload is read, and an empty text counts as absent like a
    /// member of the wrong type.
    fn parse_event(&self, event_arg: Option<&str>, payload: &str) -> Result<Event> {
        hooks::parse_event(event_arg, payload)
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
        hooks::render(event, decision)
    }

    /// The month's usage from the event logs below the pot's directory.
    ///
    /// **The scan.** The logs are the regular files
    /// `session-state/<session>/events.jsonl`, one level deep, in sorted
    /// order; symbolic links are not followed. Per log the cache at
    /// `copilot/<pot>.scan.json` in the state directory keeps size, modification time, the offset read so far and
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
        reading::read_usage(pot, ctx)
    }

    /// The month's and the day's counts from the same event logs. A
    /// handed-over task writes such a log too, so none is missing.
    fn tally(&self, pot: &Pot, ctx: &SourceCtx) -> Result<Option<Tally>> {
        reading::tally(pot, ctx)
    }

    /// The count of `session-state/<session>/events.jsonl`: the run was
    /// started with `--session-id`, so the log is its own. Each call of a
    /// model adds a usage record, so the count grows while the run is under
    /// way.
    fn run_usage(&self, pot: &Pot, home: &Path, run: &RunKey) -> Option<RunUsage> {
        reading::run_usage(pot, home, run)
    }

    /// `--session-id <session>` and, on a pot counted in credits,
    /// `--max-ai-credits <cap>`, both listed by `copilot --help` (1.0.129).
    /// The client takes no limit below 30, and it learns what a call cost
    /// only after the call, so one call can go past the limit before the next
    /// one is refused (`copilot help limits`).
    fn run_args(&self, pot: &Pot, session: &str, cap: f64) -> Vec<String> {
        run_plan::run_args(pot, session, cap)
    }

    /// One and a half credits.
    fn credits_per_call(&self) -> f64 {
        1.5
    }

    /// `copilot help config`, whose entry for `model` lists the models the
    /// client takes; it asks no model anything.
    fn models_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
        Some(run_plan::models_command())
    }

    /// The quoted names below the line that starts with `` `model`: ``, as
    /// 1.0.117 prints them: `    - "claude-sonnet-5.5"`.
    fn parse_models(&self, output: &str) -> Vec<Model> {
        run_plan::parse_model_list(output)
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
        run_plan::exec_plan(pot, mode, prompt, home)
    }

    /// See [`Client::client_dirs`].
    fn client_dirs(&self, config: &Config, home: &Path) -> Vec<PathBuf> {
        install_plan::client_dirs(config, home)
    }

    /// One `tokendealer.json` in `hooks/` of each distinct directory of the
    /// configured Copilot pots, or of the default directory when there is
    /// none. It holds a `userPromptSubmitted` hook that runs
    /// `<exe> hook copilot userPromptSubmitted` with `timeoutSec` 5, written
    /// once for `bash` and once for `powershell`, on every system. A
    /// `preToolUse` hook is always added, whatever the global settings say,
    /// because a project file may tighten a setting to a refusal and the hook
    /// decides at run time; it runs before every tool call and a tool hook
    /// that fails denies the call. There is no `sessionStart`
    /// hook: its answer would not reach the model.
    ///
    /// The file is ours alone: it is written whole, as pretty JSON, and is
    /// never backed up. With `remove` its content is empty, which
    /// [`crate::install::apply`] takes as "delete", and a file that is not there is
    /// no plan at all.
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
