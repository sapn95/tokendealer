//! One adapter per client, behind one trait.
//!
//! An adapter knows three things about its client and nothing else: how its
//! hooks speak, where its usage can be read, and how it is started without a
//! terminal. Everything that decides something lives outside, in
//! [`crate::dealer`] and [`crate::exec`].
//!
//! Only official surfaces are used: documented hooks, documented command-line
//! flags, and files the client writes on this machine. No adapter calls a
//! service, and none touches a credential.
//!
//! Each adapter is a module with a directory of its own, split by what it
//! does: reading hook payloads and answering them, reading usage, planning
//! `install`, and planning `run`. What the adapters have in common lives
//! beside them: `pots` (a pot's directories), `payload` and `answer` (hook input
//! and output), `logs` (the byte budget of a log scan), `hook_files`
//! (hook files that are ours alone) and `discover` (what `setup` asks of an
//! adapter to find its client).

mod answer;
pub mod claude;
pub mod copilot;
mod discover;
mod hook_files;
pub mod kiro;
mod logs;
mod payload;
mod spend;

pub(crate) use payload::prompt_names_any;
mod pots;

pub use discover::Siblings;
pub use pots::{pot_args, pot_env, pot_home};
pub use spend::{RunKey, RunUsage, Tally};

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{Config, Pot, Unit};
use crate::error::Result;
use crate::paths::Env;
use crate::quota::Reading;
use crate::store::Store;
use crate::time::Unix;

/// The clients tokendealer can speak to.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum ClientKind {
    /// Claude Code, in a terminal or inside the desktop app.
    ClaudeCode,
    /// Kiro: the IDE and `kiro-cli` share hooks and one credit pot.
    Kiro,
    /// GitHub Copilot CLI.
    Copilot,
}

impl ClientKind {
    /// Every client, in a fixed order.
    pub const ALL: [ClientKind; 3] = [Self::ClaudeCode, Self::Kiro, Self::Copilot];

    /// The name used in the configuration and on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Kiro => "kiro",
            Self::Copilot => "copilot",
        }
    }
}

impl fmt::Display for ClientKind {
    /// Write the client as [`ClientKind::as_str`] names it, so that a message
    /// calls a client what the configuration and the command line call it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What happened in a client, reduced to what a decision needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// A session began or was resumed.
    SessionStart,
    /// The user sent a prompt.
    PromptSubmit,
    /// The assistant is about to use a tool.
    PreToolUse,
    /// A tool call has run, whether or not it succeeded.
    PostToolUse,
    /// The assistant finished a turn.
    Stop,
    /// The session ended.
    SessionEnd,
    /// Anything else; never acted on.
    Other,
}

/// A hook event. The text of the prompt is deliberately not part of it: an
/// adapter reads the payload, keeps these fields, and drops the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The client that fired the hook.
    pub client: ClientKind,
    /// What happened.
    pub kind: EventKind,
    /// The client's own id for the session, exactly as it sent it.
    pub session_id: Option<String>,
    /// The directory the session works in.
    pub cwd: Option<PathBuf>,
    /// The tool a tool-use event is about, when the payload names one.
    pub tool: Option<Tool>,
    /// Whether the prompt of a prompt event holds one of
    /// `settings.override_words`. The prompt is looked at for that alone,
    /// inside the parser, and the answer is all that is kept of it.
    pub override_asked: bool,
    /// The client's id for the tool call of a tool event, as it sent it: what
    /// ties a tool call that ran to the question asked before it.
    pub tool_use_id: Option<String>,
}

/// The tool a [`EventKind::PreToolUse`] event is about. Only the name and,
/// for a tool that takes a command line, that command are kept, and only in
/// memory: the decision to allow or refuse a call needs them, and nothing
/// stores or prints them (ADR 0006).
#[derive(Clone, PartialEq, Eq)]
pub struct Tool {
    /// The client's name for the tool. Empty when the payload has none.
    pub name: String,
    /// The `command` of the tool input, when it is text: what marks a call
    /// as a shell call, whatever the client calls the tool.
    pub command: Option<String>,
}

impl fmt::Debug for Tool {
    /// The name only. A command line can hold anything a user typed, so it
    /// never reaches a log by way of a debug print.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tool")
            .field("name", &self.name)
            .field("has_command", &self.command.is_some())
            .finish()
    }
}

/// What a hook answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decision {
    /// Refuse the prompt or tool call, with this reason for the user.
    pub block: Option<String>,
    /// Whether a client that can ask the user about a tool call does so
    /// instead of refusing it, with `block` as the question. A client that
    /// cannot ask refuses the call, so the flag never lets a call through.
    pub ask: bool,
    /// Text to add to what the assistant knows.
    pub context: Option<String>,
}

impl Decision {
    /// A decision that changes nothing.
    pub fn nothing() -> Self {
        Self::default()
    }
}

/// What a hook process writes and how it exits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookOutput {
    /// Written to standard output.
    pub stdout: String,
    /// Written to standard error.
    pub stderr: String,
    /// The exit code.
    pub exit: i32,
}

/// How much a handed-over task may do.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum RunMode {
    /// Read and search files; change nothing, run nothing.
    #[default]
    Read,
    /// Also create and edit files in the working directory; no commands.
    Write,
    /// Commands included. On Kiro and Copilot this trusts every tool, whatever
    /// the client's own settings say.
    Full,
}

impl RunMode {
    /// The mode as the configuration and the command line spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Full => "full",
        }
    }
}

/// A command to start, without a shell in between.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExecPlan {
    /// The program, looked up on `PATH`.
    pub program: String,
    /// Its arguments, one per element.
    pub args: Vec<String>,
    /// Text for the program's standard input. `None` closes it.
    pub stdin: Option<String>,
    /// Variables to set.
    pub env: BTreeMap<String, String>,
    /// Variables to remove before `env` is applied: names, or prefixes ending
    /// in `*`, resolved against the real environment when the program starts.
    pub env_remove: Vec<String>,
    /// Variables that `env_remove` must spare: names, or prefixes ending in
    /// `*`. They are resolved against the real environment as well, because
    /// only there is it known which variables a prefix such as `AWS_*` means,
    /// and so which single one of them a name such as `AWS_PROFILE` spares.
    pub env_keep: Vec<String>,
}

/// A file `install` wants to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePlan {
    /// Where the file goes.
    pub path: PathBuf,
    /// The complete new content.
    pub content: String,
    /// One line for the user: what the file is for.
    pub what: String,
    /// The content the plan was computed from; `None` when there was no file.
    /// `apply` refuses to write when the file has changed since.
    pub before: Option<String>,
    /// Whether the content being replaced is kept as a backup. False for
    /// files that are ours alone.
    pub backup: bool,
}

/// One model a client offers, as `tokendealer models` lists it and
/// `run --model` takes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    /// The name the client takes with `--model`.
    pub id: String,
    /// What else the client said about it, for people: `default`,
    /// `1.3x credits`, `alias`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What an adapter may look at while reading usage.
pub struct SourceCtx<'a> {
    /// The state directory, for scan caches and calibrations.
    pub store: &'a Store,
    /// The user's home directory.
    pub home: &'a Path,
    /// The current time.
    pub now: Unix,
    /// How many new bytes of the client's logs this call may read; `None` is
    /// no limit. A scan that stops at the limit stores how far it came and
    /// returns `Ok(None)`, so the caller keeps the reading it has.
    pub max_bytes: Option<u64>,
}

/// Everything tokendealer needs to know about one client.
pub trait Client: Sync {
    /// Which client this is.
    fn kind(&self) -> ClientKind;

    /// The name of the official command-line program on `PATH`.
    fn program(&self) -> &'static str;

    /// The names this client gives its shell tool in a tool-call hook: the
    /// tools whose `command` input is a command line that the client runs in
    /// a shell. A session outside its profile may run the hand-over command
    /// through one of these and through no other tool, whatever input a call
    /// to another tool carries. A name that is not listed here never gets
    /// that allowance, so an unknown name fails closed.
    fn shell_tools(&self) -> &'static [&'static str];

    /// The environment variables that choose an account or a backend. A
    /// handed-over task starts with all of them cleared, so that a token from
    /// one profile cannot ride along into the other.
    fn account_env(&self) -> &'static [&'static str];

    /// The environment variable through which a command started inside a
    /// session of this client learns the session's id, if there is one.
    fn session_env(&self) -> Option<&'static str>;

    /// Further variables through which a session of this client hands its
    /// identity or its control channel to the programs it starts: the ids of
    /// the sessions around it, its notes directory, a socket and the token
    /// for it. None of them names the session for [`crate::dealer`], which
    /// reads [`Client::session_env`] alone. A handed-over task has to start
    /// without them all the same: with them the client that gets the task,
    /// of whatever vendor, could take itself for a part of the calling
    /// session and reach back into it.
    ///
    /// A setting the user chooses is never listed here, whatever its prefix:
    /// clearing it would change behaviour behind the user's back. Most
    /// clients have no such variable, so the default is none.
    fn session_extras(&self) -> &'static [&'static str] {
        &[]
    }

    /// Variables that lift the limits of a mode, so that a task that has one
    /// would not be held to `read` or `write`. A handed-over task starts
    /// without them, and no pot may set or pass one. Most clients have none,
    /// so the default is none.
    fn mode_env(&self) -> &'static [&'static str] {
        &[]
    }

    /// The environment variable that names the client's own directory, if
    /// the client has one: what a pot's `home` stands for, and what
    /// [`Client::owns_session`] reads. `doctor` asks for it as well, because
    /// this one account variable is expected to be set wherever it names the
    /// directory of a configured pot. The name stands here and nowhere else,
    /// so that the hooks and `doctor` cannot come to judge two variables.
    /// Most clients keep one directory for all, so the default is none.
    fn dir_env(&self) -> Option<&'static str> {
        None
    }

    /// The names the client's program may have on `PATH`, the usual one
    /// first. `setup` looks for each and takes the first it finds. Most
    /// clients have one name, so the default is [`Client::program`] alone.
    fn program_names(&self) -> Vec<&'static str> {
        vec![self.program()]
    }

    /// The arguments with which the program prints its version. `setup`
    /// starts the program with them, for a moment, and reads the first line.
    fn version_args(&self) -> &'static [&'static str] {
        &["--version"]
    }

    /// The directory the client uses when nothing names another one, below
    /// `home`. It need not exist.
    fn default_home(&self, home: &Path) -> PathBuf {
        discover::default_home(self, home)
    }

    /// How the client names other directories of its own next to the default
    /// one, for [`Client::discover_homes`]. Only a directory that holds one
    /// of the markers counts, so that it is a place the adapter can read.
    /// Most clients have none, so the default is `None`.
    fn home_siblings(&self) -> Option<Siblings> {
        None
    }

    /// The directories of this client that exist on this machine, for
    /// `setup`: the default one, the one [`Client::dir_env`] names in `env`,
    /// and what [`Client::home_siblings`] recognises. Only directories the
    /// adapter can read belong here. An adapter overrides this only when its
    /// client keeps its directories in a way those three cannot say.
    fn discover_homes(&self, home: &Path, env: Env) -> Vec<PathBuf> {
        discover::homes(self, home, env)
    }

    /// The accounts the files in `dir` already say the client is signed in
    /// to, for people to recognise: a login name, never a secret. Offline,
    /// and only from files the adapter reads anyway. Most clients keep no
    /// such file that is documented, so the default is none.
    fn accounts(&self, _dir: &Path) -> Vec<String> {
        Vec::new()
    }

    /// The file in `dir` that [`Client::accounts`] reads, which a pot's
    /// `require` entry can name to prove which account the pot is. Most
    /// clients have none, so the default is none.
    fn account_file(&self, _dir: &Path) -> Option<PathBuf> {
        None
    }

    /// The units a pot of this client may state its `limit` in, for `setup`
    /// to ask about a limit; the first is the usual one. A client that
    /// reports its own limits, or whose limit nobody has stated how to
    /// count, has none, so the default is none and `setup` asks nothing.
    fn limit_units(&self) -> &'static [Unit] {
        &[]
    }

    /// The files in `dir` in which `install` writes entries of ours. Most
    /// clients take a file of ours alone in `hooks/`, which is the default.
    fn hook_files(&self, dir: &Path) -> Vec<PathBuf> {
        vec![dir.join("hooks").join("tokendealer.json")]
    }

    /// Whether the hooks of tokendealer are installed in `dir`: one of
    /// [`Client::hook_files`] holds a command of ours.
    fn hooks_installed(&self, dir: &Path) -> bool {
        discover::hooks_installed(self, dir)
    }

    /// Whether a session whose hooks see `env` draws from `pot`, as far as the
    /// client's own directory variable tells, which is the one
    /// [`Client::dir_env`] names. A client without such a variable answers
    /// `true` and leaves the choice to the pot's `when_env`.
    fn owns_session(&self, pot: &Pot, env: Env, home: &Path) -> bool;

    /// Turn a hook payload into an event. `event_arg` is the event name given
    /// on the command line, for clients whose payload does not carry one. The
    /// payload is read into a struct that declares only the fields named in
    /// the adapter's module doc; every other member, the prompt first of all,
    /// is skipped unread, and a field of the wrong type counts as absent. A
    /// payload that is not a JSON object is [`crate::error::Error::Client`],
    /// and the error never quotes the payload.
    fn parse_event(&self, event_arg: Option<&str>, payload: &str) -> Result<Event>;

    /// Whether a hook of this client can refuse an event of this kind. This
    /// states the rule the adapter's own [`Client::render`] follows: a block
    /// on any other event is written as context, or dropped where the event
    /// takes no answer at all. Nothing outside the adapters asks it:
    /// [`crate::dealer`] decides by the kind of the event and by the
    /// settings, and leaves the form of the answer to `render`.
    fn can_block(&self, kind: EventKind) -> bool;

    /// Whether a hook of this client can put a tool call of this kind to the
    /// user, who then lets it run or not, instead of refusing it outright.
    /// The user answers it; the assistant cannot.
    fn can_ask(&self, kind: EventKind) -> bool {
        let _ = kind;
        false
    }

    /// Whether what a hook says on an event of this kind reaches the
    /// assistant as context. A notice is only given, and only remembered as
    /// given, on an event that takes it.
    fn takes_context(&self, kind: EventKind) -> bool {
        matches!(kind, EventKind::SessionStart | EventKind::PromptSubmit)
    }

    /// Write a decision the way this client reads hook results. A decision
    /// that changes nothing is empty output and exit code 0. A block the
    /// client cannot enforce for this event is delivered as context instead.
    fn render(&self, event: &Event, decision: &Decision) -> HookOutput;

    /// The usage of `pot` according to files the client keeps on this machine.
    /// Offline, and bounded by `ctx.max_bytes`. Only regular files are opened,
    /// a line longer than 1 MiB is skipped without being held in memory, and
    /// directory listings are sorted before use. `Ok(None)` when there is
    /// nothing to read or the scan stopped at the limit.
    fn read_usage(&self, pot: &Pot, ctx: &SourceCtx) -> Result<Option<Reading>>;

    /// The amounts behind the reading of `pot`, by the same scan and the same
    /// rules as [`Client::read_usage`]. `Ok(None)` when there is nothing to
    /// read, when the scan stopped at the limit, and for a client that
    /// reports no amounts, which is the default.
    fn tally(&self, _pot: &Pot, _ctx: &SourceCtx) -> Result<Option<Tally>> {
        Ok(None)
    }

    /// What the handed-over run `run` on `pot` has used so far, by the files
    /// the client keeps on this machine. Asked while the run is under way and
    /// once more when it has ended. `None` while the client has written
    /// nothing that belongs to the run, and by default.
    fn run_usage(&self, _pot: &Pot, _home: &Path, _run: &RunKey) -> Option<RunUsage> {
        None
    }

    /// The arguments that make a run on `pot` the session `session` and that
    /// tell the client itself to stop at `cap`, as far as its command line
    /// has them. None by default.
    fn run_args(&self, _pot: &Pot, _session: &str, _cap: f64) -> Vec<String> {
        Vec::new()
    }

    /// What one call of an ordinary model costs in a session of this client,
    /// roughly, in credits: what an estimate starts from while no run has
    /// been measured.
    fn credits_per_call(&self) -> f64 {
        1.0
    }

    /// The official command that prints this pot's usage, if the client has
    /// one. Most clients have none, so the default is none.
    fn usage_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
        None
    }

    /// The official command that prints the models the client offers, if it
    /// has one that asks no model anything. `tokendealer models` runs it.
    fn models_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
        None
    }

    /// The models in what [`Client::models_command`] printed, in the order
    /// the client gave them; none when the text is not what was expected.
    fn parse_models(&self, _output: &str) -> Vec<Model> {
        Vec::new()
    }

    /// The models a client is known to take without a command that lists
    /// them, such as the aliases its help names. Used where
    /// [`Client::models_command`] is `None`.
    fn known_models(&self) -> Vec<Model> {
        Vec::new()
    }

    /// Take in what [`Client::usage_command`] printed. Returns the reading that
    /// follows from it, or `Ok(None)` when the text holds no usage. A client
    /// without a usage command has no output to take in, so the default is
    /// `Ok(None)`.
    fn absorb_usage(&self, _pot: &Pot, _output: &str, _ctx: &SourceCtx) -> Result<Option<Reading>> {
        Ok(None)
    }

    /// The command that hands `prompt` to this client without a terminal,
    /// limited to what `mode` allows. Includes the pot's own `args` and the
    /// client's directory variable. The environment is completed by
    /// [`crate::exec::plan`], which clears every account variable first.
    fn exec_plan(&self, pot: &Pot, mode: RunMode, prompt: &str, home: &Path) -> ExecPlan;

    /// The client's own directories, one per distinct directory of its
    /// configured pots, or the default one when it has none: where its hook
    /// files go, and where `install` writes the `/td` chat command below
    /// `skills` ([`crate::install::command_plan`]).
    fn client_dirs(&self, config: &Config, home: &Path) -> Vec<PathBuf>;

    /// The hook files this client needs so that `exe hook …` is called, one
    /// set per distinct directory of the client's configured pots, or for the
    /// default directory when it has none. `exe` is the program's path; the
    /// adapter quotes it for the shell its client runs hooks in, through
    /// [`crate::install::hook_command`]. Each plan carries the content it was
    /// computed from; an entry that is already right is returned unchanged.
    ///
    /// With `remove` the same files are planned without our entries: a file
    /// that is ours alone gets empty content, which `apply` takes as "delete".
    fn install_plan(
        &self,
        config: &Config,
        exe: &Path,
        home: &Path,
        remove: bool,
    ) -> Result<Vec<FilePlan>>;
}

/// The variables a handed-over task starts without whatever its pot says:
/// what lifts the limits of a mode ([`Client::mode_env`]) and what names or
/// reaches the calling session ([`Client::session_env`],
/// [`Client::session_extras`]), of every client `lookup` gives. A pot may
/// neither set nor pass one of them.
pub fn always_absent(lookup: fn(ClientKind) -> &'static dyn Client) -> Vec<&'static str> {
    ClientKind::ALL
        .into_iter()
        .map(lookup)
        .flat_map(|adapter| {
            let mode = adapter.mode_env().iter().copied();
            let extras = adapter.session_extras().iter().copied();
            mode.chain(adapter.session_env()).chain(extras)
        })
        .collect()
}

/// The adapter for a client.
pub fn client(kind: ClientKind) -> &'static dyn Client {
    match kind {
        ClientKind::ClaudeCode => &claude::Claude,
        ClientKind::Kiro => &kiro::Kiro,
        ClientKind::Copilot => &copilot::Copilot,
    }
}

#[cfg(test)]
mod tests;
