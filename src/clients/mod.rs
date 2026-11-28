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

pub mod claude;
pub mod copilot;
pub mod kiro;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{Config, Pot};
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
}

/// What a hook answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decision {
    /// Refuse the prompt or tool call, with this reason for the user.
    pub block: Option<String>,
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

    /// The official command that prints this pot's usage, if the client has one.
    fn usage_command(&self, pot: &Pot, home: &Path) -> Option<ExecPlan>;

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
    /// follows from it, or `Ok(None)` when the text holds no usage.
    fn absorb_usage(&self, pot: &Pot, output: &str, ctx: &SourceCtx) -> Result<Option<Reading>>;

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

/// A pot's extra arguments with a leading `~/`, on Windows also `~\\`,
/// replaced by the home directory.
pub fn pot_args(pot: &Pot, home: &Path) -> Vec<String> {
    pot.args
        .iter()
        .map(|arg| crate::paths::home_text(arg, home))
        .collect()
}

/// A pot's variables with a leading `~/` in each value, on Windows also
/// `~\\`, replaced by the home directory.
pub fn pot_env(pot: &Pot, home: &Path) -> BTreeMap<String, String> {
    pot.env
        .iter()
        .map(|(name, value)| (name.clone(), crate::paths::home_text(value, home)))
        .collect()
}

/// A pot's own data directory: its `home` with `~` expanded, or `default`
/// below the home directory.
pub fn pot_home(pot: &Pot, default: &str, home: &Path) -> PathBuf {
    match &pot.home {
        Some(dir) => crate::paths::expand_tilde(dir, home),
        None => home.join(default),
    }
}

/// Whether two directories are the same one, compared as
/// [`crate::paths::normalize`]d text for the platform `windows` names.
/// Windows does not tell upper case from lower case in a path, so the
/// comparison does not either there. The platform is passed in so that a
/// test on any system can check both rules.
pub(crate) fn same_dir(one: &Path, other: &Path, windows: bool) -> bool {
    let normalized = |dir: &Path| crate::paths::normalize_on(dir, windows);
    crate::paths::same_dir(&normalized(one), &normalized(other), windows)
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
mod tests {
    use super::*;

    /// Every kind of event there is.
    const KINDS: [EventKind; 6] = [
        EventKind::SessionStart,
        EventKind::PromptSubmit,
        EventKind::PreToolUse,
        EventKind::Stop,
        EventKind::SessionEnd,
        EventKind::Other,
    ];

    #[test]
    fn the_adapter_of_a_client_says_that_it_is_that_client() {
        for kind in ClientKind::ALL {
            assert_eq!(client(kind).kind(), kind);
        }
    }

    #[test]
    fn a_client_is_written_by_the_name_the_configuration_uses() {
        for kind in ClientKind::ALL {
            assert_eq!(kind.to_string(), kind.as_str());
        }
    }

    #[test]
    fn a_client_takes_context_on_session_start_and_on_a_prompt_unless_it_says_otherwise() {
        for kind in [ClientKind::ClaudeCode, ClientKind::Kiro] {
            let taking: Vec<EventKind> = KINDS
                .into_iter()
                .filter(|event| client(kind).takes_context(*event))
                .collect();
            assert_eq!(
                taking,
                [EventKind::SessionStart, EventKind::PromptSubmit],
                "{kind}"
            );
        }
    }

    #[test]
    fn a_client_names_no_directory_variable_unless_it_says_otherwise() {
        assert_eq!(client(ClientKind::Kiro).dir_env(), None);
    }

    #[test]
    fn a_client_names_no_further_session_variable_unless_it_says_otherwise() {
        for kind in [ClientKind::Kiro, ClientKind::Copilot] {
            assert_eq!(client(kind).session_extras(), [""; 0], "{kind}");
        }
    }
}
