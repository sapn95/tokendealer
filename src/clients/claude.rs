//! Claude Code.
//!
//! **Hooks** are entries in `settings.json` in the client's directory
//! (`~/.claude`, or `CLAUDE_CONFIG_DIR`). A hook gets JSON on standard input
//! with `session_id`, `cwd` and `hook_event_name` (`SessionStart`,
//! `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`,
//! `Stop`, `SessionEnd`); a tool event also carries `tool_use_id`, the same
//! before and after the call, and a prompt event carries `prompt`, which is
//! only looked at for `settings.override_words`. It answers with JSON on
//! standard output and exit code 0:
//!
//! - context, on session start and prompt:
//!   `{"hookSpecificOutput":{"hookEventName":"<event>","additionalContext":"<text>"}}`
//! - refuse a prompt: `{"decision":"block","reason":"<text>"}`
//! - refuse a tool call:
//!   `{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"<text>"}}`
//! - put a tool call to the user: the same with `"permissionDecision":"ask"`.
//!   Claude Code 2.1.332 shows the text in its permission prompt, also under
//!   `--dangerously-skip-permissions`, and refuses the call under `claude -p`.
//!   A `PostToolUse` or `PostToolUseFailure` with the same `tool_use_id`
//!   follows only when the call ran, that is when the user said yes.
//!
//! **Usage** comes from the status line: Claude Code hands the status line
//! command JSON that, for subscription accounts, holds
//! `rate_limits.<window>.used_percentage` (0 to 100) and
//! `rate_limits.<window>.resets_at` (Unix seconds). `five_hour` and
//! `seven_day` are the windows of the subscription as a whole; any other
//! member, such as `seven_day_opus`, counts one model only and is kept as a
//! remark. `tokendealer statusline` stores them as the pot's reading, so
//! [`Client::read_usage`] has no file of its own to read.
//!
//! **Without a terminal** the client runs as `claude -p` and takes the prompt
//! on standard input. The command line of [`Client::exec_plan`] was run on
//! Claude Code 2.1.332: read mode answered, and had neither a shell tool nor
//! a tool that writes files.

mod entries;
mod form;
mod hooks;
mod install_plan;
mod jsonc;
mod run_plan;
mod statusline;

use std::path::{Path, PathBuf};

use crate::clients::pots::owns_session;
use crate::clients::{
    Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput, Model, RunMode,
    Siblings, SourceCtx,
};
use crate::config::{Config, Pot};
use crate::error::Result;
use crate::paths::Env;
use crate::quota::Reading;

pub use self::statusline::{SOURCE, StatusInput, parse_statusline, reading};

/// The adapter for Claude Code.
pub struct Claude;

/// The program that is started.
const PROGRAM: &str = "claude";

/// The client's directory when neither the pot nor `CLAUDE_CONFIG_DIR` names one.
const DEFAULT_HOME: &str = ".claude";

/// The variable that moves the client's directory. [`Client::dir_env`] hands
/// it out, and that is where a reader of the variable asks for it.
const CONFIG_DIR_ENV: &str = "CLAUDE_CONFIG_DIR";

/// The variables that choose an account or a backend; see
/// [`Client::account_env`].
const ACCOUNT_ENV: [&str; 8] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    CONFIG_DIR_ENV,
];

/// The variable through which a command learns the id of the session it
/// was started in.
const SESSION_ENV: &str = "CLAUDE_CODE_SESSION_ID";

/// The variables, besides [`SESSION_ENV`], through which a session hands its
/// identity and its control channel to the programs it starts; see
/// [`Client::session_extras`]. All of them were seen, by name, in the
/// environment of shells that Claude Code started, the first five on 2.1.332:
///
/// - `CLAUDE_CODE_BRIDGE_SESSION_ID`: the session on the other side of a
///   bridge, such as the desktop app.
/// - `CLAUDE_CODE_CHILD_SESSION`: marks a session that another one started.
/// - `CLAUDE_CODE_CHILD_NOTES_DIR`: the directory such a session keeps its
///   notes for the calling one in.
/// - `CLAUDE_CODE_MESSAGING_SOCKET` and `CLAUDE_CODE_MESSAGING_TOKEN`: the
///   socket through which sessions send each other messages, and the token
///   that opens it.
/// - `CLAUDE_CODE_ENTRYPOINT`: how the calling session was started.
/// - `CLAUDE_PID`: the process of the calling session.
///
/// The names are spelled out one by one. A prefix such as `CLAUDE_CODE_*`
/// would also take away what the user set on purpose, for instance
/// `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` or `CLAUDE_CODE_SUBAGENT_MODEL`,
/// and a restricted hand-over does not get those back from a settings file.
const SESSION_EXTRAS: [&str; 7] = [
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_PID",
];

impl Client for Claude {
    /// Claude Code.
    fn kind(&self) -> ClientKind {
        ClientKind::ClaudeCode
    }

    /// `claude`.
    fn program(&self) -> &'static str {
        PROGRAM
    }

    /// `Bash`, and `PowerShell` for the Windows shell tool.
    ///
    /// Measured on this machine: `claude --help` names "Bash, PowerShell" as
    /// the tools that run commands (under `--restricted`), and `Bash` is the
    /// `tool_name` of every shell call in its session transcripts. `PowerShell`
    /// is taken from that help text alone: no PowerShell call was seen here.
    fn shell_tools(&self) -> &'static [&'static str] {
        &["Bash", "PowerShell"]
    }

    /// `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_BASE_URL`,
    /// `CLAUDE_CODE_OAUTH_TOKEN`, `CLAUDE_CODE_USE_BEDROCK`,
    /// `CLAUDE_CODE_USE_VERTEX`, `CLAUDE_CODE_USE_FOUNDRY` and
    /// `CLAUDE_CONFIG_DIR`.
    fn account_env(&self) -> &'static [&'static str] {
        &ACCOUNT_ENV
    }

    /// `CLAUDE_CODE_SESSION_ID`.
    fn session_env(&self) -> Option<&'static str> {
        Some(SESSION_ENV)
    }

    /// The seven names of `SESSION_EXTRAS`: the bridge and child session,
    /// the notes directory, the messaging socket and its token, the entry
    /// point and the process id of the calling session. A task handed over
    /// from inside a Claude Code session must not arrive as a part of that
    /// session, in this client or in another vendor's.
    fn session_extras(&self) -> &'static [&'static str] {
        &SESSION_EXTRAS
    }

    /// `CLAUDE_CONFIG_DIR`.
    fn dir_env(&self) -> Option<&'static str> {
        Some(CONFIG_DIR_ENV)
    }

    /// `~/.claude-<suffix>`, where there is a `settings.json`: the file
    /// this adapter writes its hooks into.
    fn home_siblings(&self) -> Option<Siblings> {
        Some(Siblings {
            prefix: ".claude-",
            markers: &[install_plan::SETTINGS_FILE],
        })
    }

    /// The `settings.json` of the directory, where the hooks and the status
    /// line are written.
    fn hook_files(&self, dir: &Path) -> Vec<PathBuf> {
        vec![dir.join(install_plan::SETTINGS_FILE)]
    }

    /// True when `CLAUDE_CONFIG_DIR`, or `.claude` below the home
    /// directory without it, is the pot's directory. The two are compared in
    /// [`crate::paths::normalize`]d form, on Windows without regard to ASCII
    /// case. An empty variable counts as unset. The variable is asked of
    /// [`Client::dir_env`], so that this rule and `doctor` read the same one.
    fn owns_session(&self, pot: &Pot, env: Env, home: &Path) -> bool {
        owns_session(pot, self.dir_env(), DEFAULT_HOME, env, home, cfg!(windows))
    }

    /// Reads `session_id`, `cwd` and `hook_event_name`, and of a tool call
    /// `tool_name`, `tool_use_id` and the `command` of `tool_input`; the prompt is never
    /// touched, and a tool input that is no object has no command. Each
    /// counts only when it is text that is not empty. The command is held in
    /// memory for the decision and never stored or printed.
    ///
    /// The event is named by `hook_event_name` in the payload; `event_arg` is
    /// only used when the payload has none. `SessionStart`,
    /// `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`
    /// (both [`EventKind::PostToolUse`]), `Stop` and `SessionEnd` are known,
    /// and any other name is [`EventKind::Other`].
    fn parse_event(&self, event_arg: Option<&str>, payload: &str) -> Result<Event> {
        hooks::parse_event(event_arg, payload)
    }

    /// Prompts and tool calls.
    fn can_block(&self, kind: EventKind) -> bool {
        matches!(kind, EventKind::PromptSubmit | EventKind::PreToolUse)
    }

    /// Tool calls: `permissionDecision` `ask` puts the call to the user in
    /// the permission prompt, which `bypassPermissions` shows as well.
    fn can_ask(&self, kind: EventKind) -> bool {
        kind == EventKind::PreToolUse
    }

    /// Always exit code 0, and either nothing or one JSON object on standard
    /// output:
    ///
    /// - context on session start and prompt is `additionalContext`;
    /// - a block on a prompt is `{"decision":"block","reason":…}` and wins
    ///   over context given with it;
    /// - a block on a tool call is a denied permission, and context for a
    ///   tool call is dropped;
    /// - a session start cannot be refused, so a block there is said as
    ///   context, on a line before any context given with it;
    /// - every other event gets no answer, whatever the decision.
    fn render(&self, event: &Event, decision: &Decision) -> HookOutput {
        hooks::render(event, decision)
    }

    /// Always `Ok(None)`: the status line delivers the reading.
    fn read_usage(&self, _pot: &Pot, _ctx: &SourceCtx) -> Result<Option<Reading>> {
        Ok(None)
    }

    /// The aliases `claude --help` names for `--model` (2.1.332), each for
    /// the latest model of its kind. The client also takes a model's full
    /// name, which no command of its own lists.
    fn known_models(&self) -> Vec<Model> {
        ["fable", "opus", "sonnet"]
            .map(|id| Model {
                id: id.to_string(),
                note: Some("alias".to_string()),
            })
            .to_vec()
    }

    /// `claude -p --output-format text`, the prompt on standard input, then:
    ///
    /// - read: `--restricted --safe-mode --strict-mcp-config --permission-prompts none --permission-mode manual --tools Read,Grep,Glob`
    /// - write: the same with `--permission-mode acceptEdits --tools Read,Grep,Glob,Edit,Write`
    /// - full: nothing more, so the client's own settings apply.
    ///
    /// Restricted mode ignores the user's settings files, which matters where
    /// those switch permission prompts off. The pot's `args` come last. With a
    /// pot `home`, `CLAUDE_CONFIG_DIR` is set to it; without one the variable
    /// is not set at all. `env_remove` and `env_keep` are left empty for
    /// [`crate::exec::plan`] to fill.
    fn exec_plan(&self, pot: &Pot, mode: RunMode, prompt: &str, home: &Path) -> ExecPlan {
        run_plan::exec_plan(pot, mode, prompt, home)
    }

    /// See [`Client::client_dirs`].
    fn client_dirs(&self, config: &Config, home: &Path) -> Vec<PathBuf> {
        install_plan::settings_dirs(config, home, cfg!(windows))
    }

    /// One `settings.json` per distinct directory of the configured Claude
    /// pots, or for the default directory when there is none. Two spellings
    /// of one directory are one, compared as in [`Client::owns_session`].
    ///
    /// In each, `hooks.SessionStart` and `hooks.UserPromptSubmit` get one
    /// entry `{"hooks":[{"type":"command","command":"<exe> hook claude-code","timeout":5}]}`,
    /// replacing an earlier one of ours and leaving every other entry and key
    /// alone. `hooks.PreToolUse` gets the same entry, whatever the global
    /// settings say: a project file may tighten a setting to a refusal, and
    /// the hook decides at run time.
    /// `statusLine` becomes `{"type":"command","command":"<exe> statusline"}`
    /// and keeps its other keys; a status line command that was there before
    /// and is not ours is carried along as `--chain-b64 <command in
    /// base64url>`, and a chain already in place is kept. `exe` is quoted for
    /// a POSIX shell, and for `cmd.exe` on Windows; which shell the client
    /// uses there has not been measured.
    ///
    /// With `remove`, our commands are taken out of every event. An event
    /// list that this empties goes, and so does a `hooks` object it empties.
    /// `statusLine` gets the chained command back; when ours carried none,
    /// its `command` and `type` go, and the entry with them when nothing
    /// else is in it. A file that is not there is no plan at all.
    ///
    /// Every plan carries the file's text as it was read and asks for a
    /// backup. A file that is already right keeps its text to the byte. A
    /// file that has to change is written as pretty JSON in the form it has,
    /// detected from its text: its indentation (two spaces, four, tabs), its
    /// line ends (`\n` or `\r\n`), a final newline only where it had one,
    /// and its key order. So `install` followed by `install --remove` gives a
    /// file that was pretty JSON back byte for byte. A file on one line has
    /// no indentation to keep and gets two spaces; a new file gets two
    /// spaces and a final newline.
    ///
    /// Two things the file itself cannot tell are not brought back by a
    /// removal: a `hooks` object and a `statusLine` entry that were there
    /// and empty, and a `type` of a status line that had no command. A
    /// number is written as the JSON parser of this build holds it: as long
    /// as that is built without its `arbitrary_precision` feature, `1e2`
    /// comes back as `100.0` and an integer beyond 64 bits as a float. The
    /// backup holds the file as it was.
    ///
    /// A file that is not a JSON object is [`crate::Error::Config`] rather
    /// than overwritten. So is JSON with comments or a trailing comma, with
    /// a message that says so, because writing it again would lose the
    /// comments; so is a file whose `hooks` or `statusLine` cannot take our
    /// entries, and one whose `statusLine` is of another `type` than
    /// `command`.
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
