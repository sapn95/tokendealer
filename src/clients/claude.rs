//! Claude Code.
//!
//! **Hooks** are entries in `settings.json` in the client's directory
//! (`~/.claude`, or `CLAUDE_CONFIG_DIR`). A hook gets JSON on standard input
//! with `session_id`, `cwd` and `hook_event_name` (`SessionStart`,
//! `UserPromptSubmit`, `PreToolUse`, `Stop`, `SessionEnd`); a prompt event also
//! carries `prompt`, which is never read here. It answers with JSON on
//! standard output and exit code 0:
//!
//! - context, on session start and prompt:
//!   `{"hookSpecificOutput":{"hookEventName":"<event>","additionalContext":"<text>"}}`
//! - refuse a prompt: `{"decision":"block","reason":"<text>"}`
//! - refuse a tool call:
//!   `{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"<text>"}}`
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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::de::{Deserializer, IgnoredAny};
use serde::{Deserialize, Serialize};
use serde_json::ser::{PrettyFormatter, Serializer};
use serde_json::{Map, Value, json};

use crate::clients::{
    Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput, RunMode,
    SourceCtx, pot_args, pot_home, same_dir,
};
use crate::config::{Config, Pot};
use crate::error::{Error, Result};
use crate::install::{self, Shell};
use crate::paths::Env;
use crate::quota::{Reading, Window};
use crate::render::percent;
use crate::time::Unix;

/// The adapter for Claude Code.
pub struct Claude;

/// The client's directory when neither the pot nor `CLAUDE_CONFIG_DIR` names one.
pub const DEFAULT_HOME: &str = ".claude";

/// The source name of readings taken from the status line.
pub const SOURCE: &str = "claude-statusline";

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

/// The client's name for the start of a session.
const SESSION_START: &str = "SessionStart";

/// The client's name for a prompt the user sent.
const PROMPT_SUBMIT: &str = "UserPromptSubmit";

/// The client's name for a tool call that is about to happen.
const PRE_TOOL_USE: &str = "PreToolUse";

/// The events `install` hooks into. A tool hook is not among them: this
/// client can refuse the prompt itself.
const HOOK_EVENTS: [&str; 2] = [SESSION_START, PROMPT_SUBMIT];

/// Seconds the client waits for one of our hooks.
const HOOK_TIMEOUT_SECS: u64 = 5;

/// The file in the client's directory that holds hooks and the status line.
const SETTINGS_FILE: &str = "settings.json";

/// The key of the hooks in the settings file.
const HOOKS: &str = "hooks";

/// The key of the status line in the settings file.
const STATUS_LINE: &str = "statusLine";

/// The `type` of a status line that runs a command, the only one `install`
/// can chain and give back.
const COMMAND_TYPE: &str = "command";

/// One level of indentation in a settings file that `install` creates, and
/// in one that has no indented line to tell its own from.
const DEFAULT_INDENT: &str = "  ";

/// The flag that carries a replaced status line command, encoded with
/// [`install::b64_encode`], along to `tokendealer statusline`.
const CHAIN_FLAG: &str = "--chain-b64";

/// What a plan of this adapter says its file is for.
const WHAT: &str = "Claude Code hooks and status line";

/// The members of `rate_limits` that become windows: the member, the window's
/// name and its length in seconds.
const WINDOWS: [(&str, &str, i64); 2] = [
    ("five_hour", "5h", 5 * 3_600),
    ("seven_day", "7d", 7 * 86_400),
];

/// The most extras kept from one status line. The client sends a handful; the
/// limit keeps a made-up payload from filling a state file.
const MAX_EXTRAS: usize = 8;

/// The longest member name kept as an extra, in characters.
const MAX_EXTRA_NAME_CHARS: usize = 40;

/// The arguments of every hand-over: print mode, with the answer as plain text.
const PRINT_ARGS: [&str; 3] = ["-p", "--output-format", "text"];

/// The arguments that shut a read or write hand-over off from the user's own
/// settings, servers and permission prompts.
const LOCKED_ARGS: [&str; 5] = [
    "--restricted",
    "--safe-mode",
    "--strict-mcp-config",
    "--permission-prompts",
    "none",
];

/// What the status line JSON says that tokendealer uses.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusInput {
    /// The session the status line belongs to.
    pub session_id: Option<String>,
    /// The session's directory: `workspace.current_dir`, else `cwd`.
    pub cwd: Option<PathBuf>,
    /// The windows of the subscription as a whole: `5h`, then `7d`.
    pub windows: Vec<Window>,
    /// Every other member of `rate_limits` that reports a share: its name as
    /// the client wrote it and the share used, sorted by name. These count
    /// one model or one kind of use, so they are remarks and never windows.
    pub extras: Vec<(String, f64)>,
}

/// Read the status line JSON. Anything that is not a JSON object gives an
/// input with nothing in it, and a member of an unexpected shape is skipped:
/// this never fails.
///
/// Of `rate_limits`, `five_hour` becomes the window `5h`, 18000 seconds long,
/// and `seven_day` the window `7d`, 604800 seconds long, each when it is an
/// object with a numeric `used_percentage`. `used` is the percentage divided
/// by 100, and `resets_at` is taken when it is a number.
///
/// Every other member that is an object with a numeric `used_percentage` goes
/// into `extras` with its name and its share, sorted by name. A window of one
/// model at 100% must not make the whole pot look empty while the general
/// week still has room. The name is text from outside, so a name that is
/// empty or longer than 40 characters is skipped, and at most 8 are kept.
///
/// A session id and a directory count only when they are text that is not
/// empty.
pub fn parse_statusline(payload: &str) -> StatusInput {
    let root: Value = serde_json::from_str(payload).unwrap_or(Value::Null);
    let limits = root.get("rate_limits").and_then(Value::as_object);
    let workspace_dir = text(root.pointer("/workspace/current_dir"));
    StatusInput {
        session_id: text(root.get("session_id")),
        cwd: workspace_dir
            .or_else(|| text(root.get("cwd")))
            .map(PathBuf::from),
        windows: limits.map(windows).unwrap_or_default(),
        extras: limits.map(extras).unwrap_or_default(),
    }
}

/// A member of the status line JSON as text, when it is text and not empty.
/// An empty id or directory names nothing, so it counts as absent.
fn text(member: Option<&Value>) -> Option<String> {
    let text = member?.as_str()?;
    (!text.is_empty()).then(|| text.to_string())
}

/// The windows of the subscription as a whole, in the order of [`WINDOWS`]
/// whatever order the client wrote them in.
fn windows(limits: &Map<String, Value>) -> Vec<Window> {
    let window = |&(member, name, length): &(&str, &str, i64)| {
        let limit = limits.get(member)?;
        Some(Window {
            name: name.to_string(),
            used: used_share(limit)?,
            resets_at: limit.get("resets_at").and_then(unix_seconds),
            length_secs: Some(length),
            detail: None,
        })
    };
    WINDOWS.iter().filter_map(window).collect()
}

/// The members of `rate_limits` that report a share and are not one of the
/// [`WINDOWS`], by name. See [`parse_statusline`] for why they are kept apart
/// and why they are bounded.
fn extras(limits: &Map<String, Value>) -> Vec<(String, f64)> {
    let mut extras: Vec<(String, f64)> = limits
        .iter()
        .filter(|(name, _)| is_extra_name(name))
        .filter_map(|(name, limit)| Some((name.clone(), used_share(limit)?)))
        .collect();
    extras.sort_by(|a, b| a.0.cmp(&b.0));
    extras.truncate(MAX_EXTRAS);
    extras
}

/// Whether a member of `rate_limits` may be kept as an extra: it is not one
/// of the [`WINDOWS`], and its name is short enough to be shown to a person.
fn is_extra_name(name: &str) -> bool {
    let is_window = WINDOWS.iter().any(|(member, _, _)| *member == name);
    !is_window && (1..=MAX_EXTRA_NAME_CHARS).contains(&name.chars().count())
}

/// The share one member of `rate_limits` reports as used: its
/// `used_percentage` divided by 100. `None` when the member is not an object
/// or the percentage is not a number.
fn used_share(limit: &Value) -> Option<f64> {
    let percentage = limit.get("used_percentage")?.as_f64()?;
    Some(percentage / 100.0)
}

/// A JSON number as a time in Unix seconds; `None` for anything else.
fn unix_seconds(value: &Value) -> Option<Unix> {
    if let Some(whole) = value.as_i64() {
        return Some(whole);
    }
    // A time with a fraction is cut to its second. The comparison keeps out
    // what an i64 cannot hold; the conversion would pin that to its limit.
    let seconds = value.as_f64()?;
    (seconds.abs() < i64::MAX as f64).then_some(seconds as i64)
}

/// The reading that follows from a status line, or `None` when it shows no
/// window. The caller must then keep the reading it has: the JSON carries no
/// limits before the first answer of a session.
///
/// The reading is the client's own count, so it is no estimate and its source
/// is [`SOURCE`]. The windows are the parsed ones, without a `detail`. The
/// extras go into the `note`, as `seven_day_opus 100% used`, several joined
/// with `, `: a person sees them, and the ranking does not.
pub fn reading(pot: &Pot, input: &StatusInput, now: Unix) -> Option<Reading> {
    if input.windows.is_empty() {
        return None;
    }
    let without_detail = |window: &Window| Window {
        detail: None,
        ..window.clone()
    };
    Some(Reading {
        pot: pot.id.clone(),
        observed_at: now,
        source: SOURCE.to_string(),
        estimate: false,
        windows: input.windows.iter().map(without_detail).collect(),
        note: extras_note(&input.extras),
    })
}

/// The extras of a status line in words, or `None` when there are none.
fn extras_note(extras: &[(String, f64)]) -> Option<String> {
    let parts: Vec<String> = extras
        .iter()
        .map(|(name, used)| format!("{name} {} used", percent(*used)))
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// What a hook payload says that tokendealer uses. Only these members are
/// read. The parser steps over every other one, the prompt first of all,
/// without keeping it.
#[derive(Deserialize)]
struct HookPayload {
    /// The client's id for the session.
    #[serde(default, deserialize_with = "text_member")]
    session_id: Option<String>,
    /// The directory the session works in.
    #[serde(default, deserialize_with = "text_member")]
    cwd: Option<String>,
    /// The client's name for what happened.
    #[serde(default, deserialize_with = "text_member")]
    hook_event_name: Option<String>,
}

/// One member of a hook payload: text, or any other value, which is read
/// past and not kept.
#[derive(Deserialize)]
#[serde(untagged)]
enum Member {
    /// A JSON string.
    Text(String),
    /// Anything else.
    Other(IgnoredAny),
}

/// Read a payload member that should be text. A member of another type
/// counts as absent instead of failing the whole payload, and so does empty
/// text, which names nothing.
fn text_member<'de, D>(deserializer: D) -> std::result::Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(match Member::deserialize(deserializer)? {
        Member::Text(text) if !text.is_empty() => Some(text),
        Member::Text(_) | Member::Other(IgnoredAny) => None,
    })
}

/// Read a hook payload, which must be a JSON object.
fn read_payload(payload: &str) -> Result<HookPayload> {
    // The derived reader would take an array of three texts for the struct
    // as well, so the object is asked for by its opening brace.
    if !payload.trim_start().starts_with('{') {
        return Err(not_an_object());
    }
    serde_json::from_str(payload).map_err(|_| not_an_object())
}

/// The error for a hook payload that cannot be read. It says nothing about
/// the payload itself, and the parser's own message is not passed on: either
/// could carry the text of a prompt.
fn not_an_object() -> Error {
    Error::Client("the hook payload of Claude Code is not a JSON object".to_string())
}

/// What the client's name for an event means to tokendealer.
fn event_kind(name: &str) -> EventKind {
    match name {
        SESSION_START => EventKind::SessionStart,
        PROMPT_SUBMIT => EventKind::PromptSubmit,
        PRE_TOOL_USE => EventKind::PreToolUse,
        "Stop" => EventKind::Stop,
        "SessionEnd" => EventKind::SessionEnd,
        _ => EventKind::Other,
    }
}

/// The directory of the client a session runs in: what `variable` says,
/// which is the client's [`Client::dir_env`], or [`DEFAULT_HOME`] below the
/// home directory when the variable is unset or empty.
fn session_dir(variable: Option<&str>, env: Env, home: &Path) -> PathBuf {
    match variable.and_then(env).filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => home.join(DEFAULT_HOME),
    }
}

/// The answer that adds `text` to what the assistant knows, for the events
/// that take context.
fn context_answer(event_name: &str, text: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": event_name,
            "additionalContext": text,
        }
    })
}

/// The answer to a prompt. A refusal wins over context given with it: a
/// prompt that does not go through has no use for context.
fn prompt_answer(decision: &Decision) -> Option<Value> {
    match (&decision.block, &decision.context) {
        (Some(reason), _) => Some(json!({ "decision": "block", "reason": reason })),
        (None, Some(text)) => Some(context_answer(PROMPT_SUBMIT, text)),
        (None, None) => None,
    }
}

/// The answer to a tool call: a refusal, or nothing. Context is dropped
/// here, because a tool hook of this client is only asked for a permission.
fn tool_answer(decision: &Decision) -> Option<Value> {
    let reason = decision.block.as_ref()?;
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": PRE_TOOL_USE,
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
}

/// The answer to a session start, which cannot be refused: the reason of a
/// block is said as context, in front of any context given with it.
fn start_answer(decision: &Decision) -> Option<Value> {
    let parts = [decision.block.as_deref(), decision.context.as_deref()];
    let parts: Vec<&str> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| context_answer(SESSION_START, &parts.join("\n")))
}

/// The arguments that limit a hand-over to what `mode` allows; see
/// [`Client::exec_plan`].
fn mode_args(mode: RunMode) -> Vec<&'static str> {
    let (permission_mode, tools) = match mode {
        RunMode::Read => ("manual", "Read,Grep,Glob"),
        RunMode::Write => ("acceptEdits", "Read,Grep,Glob,Edit,Write"),
        // Nothing is added, so the client's own settings apply.
        RunMode::Full => return Vec::new(),
    };
    let limits = ["--permission-mode", permission_mode, "--tools", tools];
    LOCKED_ARGS.into_iter().chain(limits).collect()
}

/// The two command lines `install` writes into a settings file.
struct Commands {
    /// What the client runs for a hook event.
    hook: String,
    /// What the client runs for its status line, without a chain.
    status: String,
}

/// The command lines for `exe`, quoted for the shell the client runs them
/// in: a POSIX shell, and `cmd.exe` on Windows. The platform is passed in so
/// that a test on any system can check both.
fn commands(exe: &Path, windows: bool) -> Result<Commands> {
    let shell = if windows { Shell::Cmd } else { Shell::Posix };
    let program = install::quote_program(exe, shell)?;
    Ok(Commands {
        hook: install::hook_command(exe, shell, ClientKind::ClaudeCode, None)?,
        status: format!("{program} statusline"),
    })
}

/// The distinct directories of the configured Claude Code pots, in the order
/// of the configuration, or the default directory when there is no such pot.
/// Two spellings of one directory, as [`same_dir`] sees it, are one.
fn settings_dirs(config: &Config, home: &Path, windows: bool) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let pots = config.pots.iter();
    for pot in pots.filter(|pot| pot.client == ClientKind::ClaudeCode) {
        let dir = pot_home(pot, DEFAULT_HOME, home);
        if !dirs.iter().any(|known| same_dir(known, &dir, windows)) {
            dirs.push(dir);
        }
    }
    if dirs.is_empty() {
        dirs.push(home.join(DEFAULT_HOME));
    }
    dirs
}

/// How a settings file is laid out, as far as `install` keeps it when it
/// has to write the file again.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Form {
    /// The whitespace of one level of indentation: spaces, or a tab.
    indent: String,
    /// What ends a line: `\n`, or `\r\n` as editors on Windows write it.
    line_end: &'static str,
    /// Whether the last line is ended as well.
    final_newline: bool,
}

impl Form {
    /// The form of a file `install` creates: two spaces, `\n` between the
    /// lines and after the last one.
    fn of_new_file() -> Self {
        Self {
            indent: DEFAULT_INDENT.to_string(),
            line_end: "\n",
            final_newline: true,
        }
    }

    /// The form of the file that holds `text`, detected from the text
    /// itself. One level of indentation is the whitespace in front of the
    /// first indented line, and two spaces for a file that has none, which
    /// is a file on one line. The line end is `\r\n` when the text has one
    /// and `\n` otherwise, and the last line is ended when the text ends
    /// with a line break.
    fn of(text: &str) -> Self {
        Self {
            indent: indent_of(text).unwrap_or(DEFAULT_INDENT).to_string(),
            line_end: if text.contains("\r\n") { "\r\n" } else { "\n" },
            final_newline: text.ends_with('\n'),
        }
    }

    /// Write `settings` in this form: one member a line, as the pretty form
    /// of JSON has it, in the key order the map has. A file that was pretty
    /// JSON in this form comes out byte for byte where its settings are the
    /// same, which is what lets `install --remove` give a file back as it
    /// was. `path` is only named in the error.
    fn write(&self, settings: &Map<String, Value>, path: &Path) -> Result<String> {
        let mut json = Vec::new();
        let formatter = PrettyFormatter::with_indent(self.indent.as_bytes());
        let mut serializer = Serializer::with_formatter(&mut json, formatter);
        // Writing a JSON value into memory has no way to fail; the error is
        // passed on all the same instead of being assumed away.
        let written = settings.serialize(&mut serializer).ok();
        let text = written.and_then(|()| String::from_utf8(json).ok());
        let Some(text) = text else {
            return Err(Error::Config(format!(
                "the settings for {} could not be written as JSON, so the file is left as it is",
                path.display()
            )));
        };
        // A line break inside a JSON text is always written as `\n` in two
        // characters, so every real one here stands between two lines.
        let mut text = text.replace('\n', self.line_end);
        if self.final_newline {
            text.push_str(self.line_end);
        }
        Ok(text)
    }
}

/// The whitespace in front of the first indented line of `text`, which in
/// pretty JSON is a member of the outermost object and so stands one level
/// deep. `None` when no line is indented.
fn indent_of(text: &str) -> Option<&str> {
    let is_indented = |line: &&str| line.starts_with([' ', '\t']) && !line.trim().is_empty();
    let line = text.lines().find(is_indented)?;
    line.strip_suffix(line.trim_start_matches([' ', '\t']))
}

/// The text a settings file should have: with our entries when `ours` holds
/// the commands, without them when it is `None`. `before` is what the file
/// holds now.
///
/// A file whose settings are already what they should be keeps its text to
/// the byte, whatever its layout. Any other is written again in the
/// [`Form`] it has: its own indentation, its own line ends, a final newline
/// only where it had one, and the key order it had. The lines of others in
/// a file that was pretty JSON therefore stay what they were, which keeps a
/// preview from showing them as changed. A file that is not there yet gets
/// two spaces and a final newline.
fn planned_content(path: &Path, before: Option<&str>, ours: Option<&Commands>) -> Result<String> {
    let original = match before {
        Some(text) => parse_settings(path, text)?,
        None => Map::new(),
    };
    let mut settings = original.clone();
    match ours {
        Some(commands) => {
            put_hooks(&mut settings, &commands.hook, path)?;
            put_status_line(&mut settings, &commands.status, path)?;
        }
        None => {
            take_hooks(&mut settings);
            take_status_line(&mut settings);
        }
    }
    match before {
        Some(text) if settings == original => Ok(text.to_string()),
        Some(text) => Form::of(text).write(&settings, path),
        None => Form::of_new_file().write(&settings, path),
    }
}

/// Read a settings file, which must hold a JSON object. Anything else is an
/// error and not an empty start: the file belongs to the user, and a plan
/// made from nothing would overwrite it.
///
/// A file that is an object only in the dialect with comments and trailing
/// commas is refused as well, and told apart in the message: it could be
/// read, but writing it again would lose every comment in it.
fn parse_settings(path: &Path, text: &str) -> Result<Map<String, Value>> {
    // The parser's message can quote the file, so it is not passed on.
    if let Ok(Value::Object(settings)) = serde_json::from_str(text) {
        return Ok(settings);
    }
    let path = path.display();
    Err(Error::Config(if is_json_with_comments(text) {
        format!(
            "{path} is JSON with comments or a trailing comma, which tokendealer cannot write \
             again without losing them, so the file is left as it is"
        )
    } else {
        format!("{path} does not hold a JSON object and is left as it is")
    }))
}

/// Whether `text` holds a JSON object once its comments and trailing commas
/// are taken out, and only then: the dialect some editors keep settings
/// files in.
fn is_json_with_comments(text: &str) -> bool {
    let plain = without_trailing_commas(&without_comments(text));
    plain != text && matches!(serde_json::from_str(&plain), Ok(Value::Object(_)))
}

/// `text` without its `//` and `/* */` comments. What stands inside a JSON
/// text, between double quotes, is no comment and stays. A block comment
/// that never ends is left in, so that such a file stays unreadable.
fn without_comments(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text.chars();
    let mut in_text = false;
    while let Some(c) = rest.next() {
        let ahead = rest.as_str();
        if in_text {
            in_text = copy_in_text(c, &mut rest, &mut plain);
        } else if c == '/' && ahead.starts_with('/') {
            // The line break stays: it still parts two lines.
            let comment = ahead.find('\n').unwrap_or(ahead.len());
            rest = ahead.get(comment..).unwrap_or_default().chars();
        } else if let Some(after) = block_comment_end(c, ahead) {
            rest = after.chars();
        } else {
            in_text = c == '"';
            plain.push(c);
        }
    }
    plain
}

/// What follows a block comment, when `c` and the text `ahead` of it open
/// one that is also closed. `None` for anything else.
fn block_comment_end(c: char, ahead: &str) -> Option<&str> {
    let inside = ahead.strip_prefix('*').filter(|_| c == '/')?;
    let (_, after) = inside.split_once("*/")?;
    Some(after)
}

/// `text` without the commas that stand in front of a closing brace or
/// bracket, with nothing but whitespace in between. A comma inside a JSON
/// text stays.
fn without_trailing_commas(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text.chars();
    let mut in_text = false;
    while let Some(c) = rest.next() {
        if in_text {
            in_text = copy_in_text(c, &mut rest, &mut plain);
        } else if c != ',' || !rest.as_str().trim_start().starts_with(['}', ']']) {
            in_text = c == '"';
            plain.push(c);
        }
    }
    plain
}

/// Copy one character from inside a JSON text and say whether the text goes
/// on after it. A backslash is copied together with the character it
/// escapes, so that an escaped quote does not end the text.
fn copy_in_text(c: char, rest: &mut std::str::Chars, plain: &mut String) -> bool {
    plain.push(c);
    if c == '\\' {
        plain.extend(rest.next());
    }
    c != '"'
}

/// The error for a member of a settings file that has another type than the
/// client gives it. Our entries cannot be added to it without replacing what
/// is there, so the file is left alone.
fn wrong_shape(path: &Path, member: &str) -> Error {
    Error::Config(format!(
        "`{member}` in {} has an unexpected type, so the file is left as it is",
        path.display()
    ))
}

/// Put our entry into the list of every event in [`HOOK_EVENTS`]. Lists of
/// other events and entries of other tools stay as they are.
fn put_hooks(settings: &mut Map<String, Value>, command: &str, path: &Path) -> Result<()> {
    let hooks = settings
        .entry(HOOKS)
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(hooks) = hooks.as_object_mut() else {
        return Err(wrong_shape(path, HOOKS));
    };
    for event in HOOK_EVENTS {
        let entries = hooks
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()));
        let Some(entries) = entries.as_array_mut() else {
            return Err(wrong_shape(path, &format!("{HOOKS}.{event}")));
        };
        replace_ours(entries, Some(hook_entry(command)));
    }
    Ok(())
}

/// The entry that makes the client run `command` for an event.
fn hook_entry(command: &str) -> Value {
    json!({
        "hooks": [{
            "type": "command",
            "command": command,
            "timeout": HOOK_TIMEOUT_SECS,
        }]
    })
}

/// Take our commands out of the entries of one event and, when `new` is
/// given, put that entry in: where the first entry of ours stood, or at the
/// end when there was none. Doing both in one pass is what makes a second
/// `install` leave the list as the first one wrote it.
fn replace_ours(entries: &mut Vec<Value>, mut new: Option<Value>) {
    let mut kept = Vec::with_capacity(entries.len() + 1);
    for mut entry in entries.drain(..) {
        if !strip_ours(&mut entry) {
            kept.push(entry);
        } else {
            // Only the first entry of ours gets a successor; a second one
            // just goes.
            kept.extend(new.take());
        }
    }
    kept.extend(new);
    *entries = kept;
}

/// Take our commands out of one hook entry. True when the entry held
/// commands and all of them were ours, so that the entry itself has to go.
/// An entry that also runs somebody else's command keeps that command.
fn strip_ours(entry: &mut Value) -> bool {
    let Some(commands) = entry.get_mut(HOOKS).and_then(Value::as_array_mut) else {
        return false;
    };
    let had = commands.len();
    commands.retain(|hook| !command_of(hook).is_some_and(install::is_ours));
    had > 0 && commands.is_empty()
}

/// The command line of a hook or of a status line, when it has one.
fn command_of(holder: &Value) -> Option<&str> {
    holder.get("command")?.as_str()
}

/// Take our commands out of every event. A list that this leaves empty is
/// removed, and so is the `hooks` object when that leaves it empty; what was
/// empty before is not ours to tidy up.
fn take_hooks(settings: &mut Map<String, Value>) {
    let Some(hooks) = settings.get_mut(HOOKS).and_then(Value::as_object_mut) else {
        return;
    };
    let had = hooks.len();
    hooks.retain(|_, entries| !emptied_of_ours(entries));
    if had > 0 && hooks.is_empty() {
        settings.shift_remove(HOOKS);
    }
}

/// Take our commands out of the list of one event. True when the list held
/// entries and none is left.
fn emptied_of_ours(entries: &mut Value) -> bool {
    let Some(entries) = entries.as_array_mut() else {
        return false;
    };
    let had = entries.len();
    replace_ours(entries, None);
    had > 0 && entries.is_empty()
}

/// The error for a status line whose `type` is not `command`. Ours would
/// take its place, and since it has no command to chain, removing ours could
/// not bring it back. So the file is left alone, and nothing of the entry is
/// quoted.
fn not_a_command(path: &Path) -> Error {
    Error::Config(format!(
        "`{STATUS_LINE}` in {} is not of the type `{COMMAND_TYPE}` and would be lost, so the \
         file is left as it is",
        path.display()
    ))
}

/// Make `command` the status line and keep the other keys of the entry, such
/// as `padding`. The command that was there is not lost: `command` gets it
/// as a chain, and `tokendealer statusline` runs it first. An entry that
/// says it is of another type than `command` is refused; one that names no
/// type becomes a command.
fn put_status_line(settings: &mut Map<String, Value>, command: &str, path: &Path) -> Result<()> {
    let line = settings
        .entry(STATUS_LINE)
        .or_insert_with(|| Value::Object(Map::new()));
    let chain = command_of(line).and_then(chain_for);
    let Some(line) = line.as_object_mut() else {
        return Err(wrong_shape(path, STATUS_LINE));
    };
    let is_command = |kind: &Value| kind.as_str() == Some(COMMAND_TYPE);
    if !line.get("type").is_none_or(is_command) {
        return Err(not_a_command(path));
    }
    let command = match chain {
        Some(chain) => format!("{command} {CHAIN_FLAG} {chain}"),
        None => command.to_string(),
    };
    line.insert("type".to_string(), Value::from(COMMAND_TYPE));
    line.insert("command".to_string(), Value::from(command));
    Ok(())
}

/// The chain a new status line command carries for the command it replaces:
/// the chain that one has when it is ours, and the command itself, encoded,
/// when it is somebody else's. `None` when there is nothing to carry.
fn chain_for(old: &str) -> Option<String> {
    if install::is_ours(old) {
        return carried_chain(old).map(str::to_string);
    }
    (!old.trim().is_empty()).then(|| install::b64_encode(old))
}

/// The encoded chain in a status line command of ours: the word after
/// [`CHAIN_FLAG`].
fn carried_chain(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    words.find(|word| *word == CHAIN_FLAG)?;
    words.next()
}

/// Give the status line back. The chained command returns when ours carries
/// one that can be decoded. When it carries none, or one that cannot be
/// decoded, there is no command to give back: `command` and `type`, which
/// `install` wrote, go and the other keys of the entry stay; an entry that
/// this leaves empty goes whole. A status line that is not ours stays as it
/// is.
///
/// What the file cannot tell is not brought back: an entry that was `{}`
/// before, and one that had a `type` and no command, come out without them.
fn take_status_line(settings: &mut Map<String, Value>) {
    let Some(line) = settings.get_mut(STATUS_LINE).and_then(Value::as_object_mut) else {
        return;
    };
    let Some(command) = line.get("command").and_then(Value::as_str) else {
        return;
    };
    if !install::is_ours(command) {
        return;
    }
    match carried_chain(command).and_then(install::b64_decode) {
        Some(chained) => {
            line.insert("command".to_string(), Value::from(chained));
        }
        None => {
            line.shift_remove("command");
            line.shift_remove("type");
            if line.is_empty() {
                settings.shift_remove(STATUS_LINE);
            }
        }
    }
}

impl Client for Claude {
    /// Claude Code.
    fn kind(&self) -> ClientKind {
        ClientKind::ClaudeCode
    }

    /// `claude`.
    fn program(&self) -> &'static str {
        "claude"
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

    /// The seven names of [`SESSION_EXTRAS`]: the bridge and child session,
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

    /// True when `CLAUDE_CONFIG_DIR`, or [`DEFAULT_HOME`] below the home
    /// directory without it, is the pot's directory. The two are compared in
    /// [`crate::paths::normalize`]d form, on Windows without regard to ASCII
    /// case. An empty variable counts as unset. The variable is asked of
    /// [`Client::dir_env`], so that this rule and `doctor` read the same one.
    fn owns_session(&self, pot: &Pot, env: Env, home: &Path) -> bool {
        let pot_dir = pot_home(pot, DEFAULT_HOME, home);
        let session_dir = session_dir(self.dir_env(), env, home);
        same_dir(&session_dir, &pot_dir, cfg!(windows))
    }

    /// Reads `session_id`, `cwd` and `hook_event_name` and nothing else; the
    /// prompt is never touched. Each counts only when it is text that is not
    /// empty.
    ///
    /// The event is named by `hook_event_name` in the payload; `event_arg` is
    /// only used when the payload has none. `SessionStart`,
    /// `UserPromptSubmit`, `PreToolUse`, `Stop` and `SessionEnd` are known,
    /// and any other name is [`EventKind::Other`].
    fn parse_event(&self, event_arg: Option<&str>, payload: &str) -> Result<Event> {
        let payload = read_payload(payload)?;
        let name = payload.hook_event_name.as_deref().or(event_arg);
        Ok(Event {
            client: ClientKind::ClaudeCode,
            kind: name.map_or(EventKind::Other, event_kind),
            session_id: payload.session_id,
            cwd: payload.cwd.map(PathBuf::from),
        })
    }

    /// Prompts and tool calls.
    fn can_block(&self, kind: EventKind) -> bool {
        matches!(kind, EventKind::PromptSubmit | EventKind::PreToolUse)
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
        let answer = match event.kind {
            EventKind::SessionStart => start_answer(decision),
            EventKind::PromptSubmit => prompt_answer(decision),
            EventKind::PreToolUse => tool_answer(decision),
            EventKind::Stop | EventKind::SessionEnd | EventKind::Other => None,
        };
        HookOutput {
            stdout: answer.map(|answer| answer.to_string()).unwrap_or_default(),
            stderr: String::new(),
            exit: 0,
        }
    }

    /// Always `Ok(None)`: the status line delivers the reading.
    fn read_usage(&self, pot: &Pot, ctx: &SourceCtx) -> Result<Option<Reading>> {
        let _ = (pot, ctx);
        Ok(None)
    }

    /// None: the client has no command that prints usage without a terminal.
    fn usage_command(&self, pot: &Pot, home: &Path) -> Option<ExecPlan> {
        let _ = (pot, home);
        None
    }

    /// The aliases `claude --help` names for `--model` (2.1.332), each for
    /// the latest model of its kind. The client also takes a model's full
    /// name, which no command of its own lists.
    fn known_models(&self) -> Vec<crate::clients::Model> {
        ["fable", "opus", "sonnet"]
            .map(|id| crate::clients::Model {
                id: id.to_string(),
                note: Some("alias".to_string()),
            })
            .to_vec()
    }

    /// Always `Ok(None)`: without a usage command there is no output to read.
    fn absorb_usage(&self, pot: &Pot, output: &str, ctx: &SourceCtx) -> Result<Option<Reading>> {
        let _ = (pot, output, ctx);
        Ok(None)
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
        let fixed = PRINT_ARGS.into_iter().chain(mode_args(mode));
        let mut env = BTreeMap::new();
        if pot.home.is_some() {
            let dir = pot_home(pot, DEFAULT_HOME, home);
            env.insert(
                CONFIG_DIR_ENV.to_string(),
                dir.to_string_lossy().into_owned(),
            );
        }
        ExecPlan {
            program: self.program().to_string(),
            args: fixed
                .map(str::to_string)
                .chain(pot_args(pot, home))
                .collect(),
            stdin: Some(prompt.to_string()),
            env,
            env_remove: Vec::new(),
            env_keep: Vec::new(),
        }
    }

    /// See [`Client::client_dirs`].
    fn client_dirs(&self, config: &Config, home: &Path) -> Vec<PathBuf> {
        settings_dirs(config, home, cfg!(windows))
    }

    /// One `settings.json` per distinct directory of the configured Claude
    /// pots, or for the default directory when there is none. Two spellings
    /// of one directory are one, compared as in [`Client::owns_session`].
    ///
    /// In each, `hooks.SessionStart` and `hooks.UserPromptSubmit` get one
    /// entry `{"hooks":[{"type":"command","command":"<exe> hook claude-code","timeout":5}]}`,
    /// replacing an earlier one of ours and leaving every other entry and key
    /// alone. There is no tool hook: this client can refuse the prompt.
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
        let windows = cfg!(windows);
        // Taking our entries out needs no command, so a program path that
        // cannot be quoted does not stand in the way of a removal.
        let ours = if remove {
            None
        } else {
            Some(commands(exe, windows)?)
        };
        let mut plans = Vec::new();
        for dir in settings_dirs(config, home, windows) {
            let path = dir.join(SETTINGS_FILE);
            let before = install::read_text(&path)?;
            if remove && before.is_none() {
                continue;
            }
            plans.push(FilePlan {
                content: planned_content(&path, before.as_deref(), ours.as_ref())?,
                path,
                what: WHAT.to_string(),
                before,
                backup: true,
            });
        }
        Ok(plans)
    }
}

#[cfg(test)]
mod tests;
