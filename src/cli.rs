//! The command line.
//!
//! Each subcommand is a thin layer: read the configuration, call into the
//! library, print. Two of them are started by other programs and follow rules
//! of their own; see [`run`].

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use serde_json::json;

use crate::clients::claude;
use crate::clients::{
    self, Client, ClientKind, Decision, EventKind, FilePlan, HookOutput, RunMode,
};
use crate::config::{self, Config, Cost, OnMismatch, Pot, Settings, UnknownProfile};
use crate::dealer::{self, ClientLookup, SessionPot, World};
use crate::doctor;
use crate::error::{Error, Result};
use crate::exec::{self, RunRequest};
use crate::install::{self, Outcome};
use crate::paths::{self, Dirs, Env};
use crate::process;
use crate::profile::{PathRule, PathRules, Resolved};
use crate::quota::Reading;
use crate::rank::{self, Ranked};
use crate::render;
use crate::store::{self, Store};
use crate::time::{self, Unix};

/// The parsed command line.
#[derive(Debug, Parser)]
#[command(
    name = "tokendealer",
    version,
    about = "Knows what each coding-assistant subscription has left, keeps work and private apart, and hands tasks to the official CLIs"
)]
pub struct Cli {
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// The subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show the pots of the current profile: what is left, when it resets, and the order to use them in
    Status {
        /// Print JSON instead of a table
        #[arg(long)]
        json: bool,
        /// Look at this profile instead of the one of the current directory
        #[arg(long)]
        profile: Option<String>,
        /// Show the pots of every profile
        #[arg(long, conflicts_with = "profile")]
        all: bool,
    },
    /// Print the id of the pot to turn to next
    ///
    /// This is the first usable pot of the profile in the order `status`
    /// shows: the subscription to turn to when the one in use runs low.
    /// It is not always where `run` sends a task: `run` also asks that the
    /// pot takes tasks, is not paid per use (unless settings.run_metered
    /// is on), has its client installed and holds its `require` entries.
    /// `run --dry-run` shows the pot a task would go to.
    Next {
        /// Look at this profile instead of the one of the current directory
        #[arg(long)]
        profile: Option<String>,
    },
    /// Show which profile applies here, or pin one
    Profile {
        /// What to do; without it the profile of the current directory is shown
        #[command(subcommand)]
        action: Option<ProfileAction>,
    },
    /// Hand a task to the best pot of the current profile and print its answer
    Run(RunArgs),
    /// List the models each pot's client offers, for `run --model`
    Models {
        /// The pots to ask; all of them when left out
        pots: Vec<String>,
        /// Print JSON instead of lines
        #[arg(long)]
        json: bool,
    },
    /// Ask the clients themselves how much is used, and store the answer
    Refresh {
        /// The pots to refresh; all of them when left out
        pots: Vec<String>,
    },
    /// Show the hook files a client needs, and write them with --apply
    Install {
        /// The client to wire up
        #[arg(value_enum)]
        client: ClientKind,
        /// Write the files; without it they are only shown
        #[arg(long)]
        apply: bool,
        /// Plan the files without our entries, to take the wiring out again
        #[arg(long)]
        remove: bool,
    },
    /// Check configuration, clients and hook files
    Doctor,
    /// Work with the configuration file
    Config {
        /// What to do
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Answer a client hook; reads the hook's JSON on standard input
    Hook {
        /// The client that fired the hook
        #[arg(value_enum)]
        client: ClientKind,
        /// The event name, for clients whose JSON does not carry one
        event: Option<String>,
    },
    /// Print the status line for Claude Code; reads its JSON on standard input
    Statusline {
        /// A status line command to run first, as `install` encodes it
        /// (base64url, so that it needs no quoting in any shell)
        #[arg(long = "chain-b64")]
        chain_b64: Option<String>,
    },
}

/// What `tokendealer run` is given on the command line.
#[derive(Debug, clap::Args)]
pub struct RunArgs {
    /// The profile to run under, where the directory has none
    #[arg(long)]
    pub profile: Option<String>,
    /// Use this pot instead of the best one
    #[arg(long)]
    pub pot: Option<String>,
    /// How much the task may do
    #[arg(long, value_enum, default_value_t = RunMode::Read)]
    pub mode: RunMode,
    /// Seconds the task may run, at least 1
    #[arg(long, value_parser = timeout_secs)]
    pub timeout: Option<u64>,
    /// Show what would be started and start nothing
    #[arg(long)]
    pub dry_run: bool,
    /// The model the client uses; needs --pot, and `tokendealer models`
    /// lists what each pot offers
    #[arg(long, requires = "pot")]
    pub model: Option<String>,
    /// The task; read from standard input when left out
    #[arg(last = true)]
    pub task: Vec<String>,
}

/// Read the value of `--timeout`: whole seconds, and at least one. Zero is
/// refused here as the configuration refuses `run_timeout_secs = 0`: a task
/// needs time to run, and a client that is started only to be ended at once
/// has still drawn on its pot. The error is clap's to print, as a usage
/// error.
fn timeout_secs(text: &str) -> std::result::Result<u64, String> {
    match text.parse::<u64>() {
        Ok(0) => Err("a task needs time to run; give it at least 1 second".to_string()),
        Ok(seconds) => Ok(seconds),
        Err(_) => Err("this is not a whole number of seconds".to_string()),
    }
}

/// What `tokendealer profile` can do.
#[derive(Debug, Subcommand)]
pub enum ProfileAction {
    /// Show which profile applies to a directory and why
    Show {
        /// The directory; the current one when left out
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Pin a profile to a directory, or to one client session
    Set {
        /// The profile
        name: String,
        /// The directory to pin; the current one when neither this nor a session is given
        #[arg(long, conflicts_with_all = ["session", "this_session"])]
        dir: Option<PathBuf>,
        /// The client session to pin; needs --client
        #[arg(long, requires = "client", value_parser = session_id)]
        session: Option<String>,
        /// The session of the chat this runs in, read from the client's
        /// session variable; with --client, from that client's variable only
        #[arg(long, conflicts_with = "session")]
        this_session: bool,
        /// The client the session belongs to; needs --session or --this-session
        #[arg(long, value_enum)]
        client: Option<ClientKind>,
    },
    /// Remove the pin of a directory, or of one client session
    Unset {
        /// The directory; the current one when neither this nor a session is given
        #[arg(long, conflicts_with_all = ["session", "this_session"])]
        dir: Option<PathBuf>,
        /// The client session whose pin goes; needs --client
        #[arg(long, requires = "client", value_parser = session_id)]
        session: Option<String>,
        /// The session of the chat this runs in, read from the client's
        /// session variable; with --client, from that client's variable only
        #[arg(long, conflicts_with = "session")]
        this_session: bool,
        /// The client the session belongs to; needs --session or --this-session
        #[arg(long, value_enum)]
        client: Option<ClientKind>,
    },
}

/// What `tokendealer config` can do.
#[derive(Debug, Subcommand)]
pub enum ConfigAction {
    /// Print where the configuration file is expected
    Path,
    /// Print a commented example configuration
    Example,
    /// Write the example configuration where `config path` says, unless a file is there
    Init,
    /// Read the file at `config path` and say what it holds; standard input is not read
    Check,
}

/// How long `hook` and `statusline` wait for their input.
pub const HOOK_STDIN_WAIT_MS: u64 = 1000;

/// How long `hook` and `statusline` may take in all before they give up.
pub const HOOK_DEADLINE_MS: u64 = 1500;

/// How much input `hook` and `statusline` read. A payload above the bound is
/// cut there, what is left is not JSON, and the hook answers with nothing:
/// exit code 0, no block and no context. A refusal that would have been due
/// is lost for that one event; a prompt or a tool input of this size is not
/// read in part to save it.
pub const MAX_PAYLOAD_BYTES: u64 = 16 * 1024 * 1024;

/// How much of [`HOOK_DEADLINE_MS`] a chained command never gets: the time it
/// takes to end one that is still running and to print the line after it,
/// with room to spare on a machine that is busy.
const CHAIN_RESERVE_MS: u64 = 500;

/// How long a chained status line command may take at most: what
/// [`HOOK_DEADLINE_MS`] leaves once the reserve for ending it and printing
/// the line is set aside. The watchdog ends the whole process at the
/// deadline, so no chained command can ever be given more.
pub const CHAIN_TIMEOUT_MS: u64 = HOOK_DEADLINE_MS - CHAIN_RESERVE_MS;

/// The variable through which a test that is not about time gives `hook` and
/// `statusline` a longer deadline, in milliseconds, so that a busy machine
/// does not fail it. Only a debug build reads it, and only a value above
/// [`HOOK_DEADLINE_MS`] counts: a release build keeps the deadline it
/// promises whatever the environment holds.
pub const TEST_DEADLINE_ENV: &str = "TOKENDEALER_TEST_DEADLINE_MS";

/// How long the watchdog waits, after the deadline, for output that is
/// being written. A write of a few lines takes far less; a reader that
/// stopped reading must not hold the process up for good.
const EMIT_PATIENCE: Duration = Duration::from_millis(500);

/// Held while [`emit`] writes, and `true` once it has written. The watchdog
/// takes it before it ends the process, so that it never cuts an answer in
/// half and never ends with 0 a process that has written an answer whose
/// exit code is another.
static EMITTED: Mutex<bool> = Mutex::new(false);

/// The deadline of `hook` and `statusline`: [`HOOK_DEADLINE_MS`], or in a
/// debug build what [`TEST_DEADLINE_ENV`] names where that is longer.
fn deadline_ms() -> u64 {
    deadline_from(std::env::var(TEST_DEADLINE_ENV).ok().as_deref())
}

/// The rule behind [`deadline_ms`], with the value of [`TEST_DEADLINE_ENV`]
/// passed in: a number of milliseconds above [`HOOK_DEADLINE_MS`] counts in a
/// debug build, and nothing else does.
fn deadline_from(test_value: Option<&str>) -> u64 {
    #[cfg(debug_assertions)]
    if let Some(longer) = test_value.and_then(|text| text.parse::<u64>().ok()) {
        return longer.max(HOOK_DEADLINE_MS);
    }
    #[cfg(not(debug_assertions))]
    let _ = test_value;
    HOOK_DEADLINE_MS
}

/// Run the command line and return the exit code.
///
/// Errors are printed to standard error as `tokendealer: <message>` and exit
/// with [`crate::Error::exit_code`]. The command line is parsed with
/// `try_parse_from`, so that this function decides how a mistake ends.
///
/// **`hook` and `statusline`** are started by a client on every prompt, so a
/// broken tokendealer must never stand between a user and their assistant.
/// When the first argument is one of the two, looked at before clap sees
/// anything:
///
/// - a command line that does not parse, any error and any panic end in exit
///   code 0 with at most one line on standard error; a panic hook that prints
///   nothing is installed first. The only non-zero exit a hook ever makes is
///   the one [`crate::clients::Client::render`] returned for a decision;
/// - input is read on a thread of its own, up to [`MAX_PAYLOAD_BYTES`]. If it
///   has not ended after [`HOOK_STDIN_WAIT_MS`], or standard input is a
///   terminal, the answer is nothing;
/// - a watchdog ends the process with exit code 0 after
///   [`HOOK_DEADLINE_MS`], whatever it is doing, except that an answer being
///   written then is let finish and keeps its exit code;
/// - usage is read with [`crate::dealer::HOOK_MAX_BYTES`];
/// - without a configuration file both are silent. With one that cannot be
///   read, a session-start hook answers with the context line
///   `[tokendealer] The configuration cannot be read, so no profile rules are
///   applied. Run: <program> config check`, written through the adapter, and
///   the status line shows `tokendealer: config error`. The line never quotes
///   the file.
///
/// **`statusline`** reads Claude Code's JSON, stores the reading it holds for
/// the session's pot, and prints the chained command's output followed by
/// [`crate::render::statusline`] for the session's profile, on stored
/// readings only. The chained command is started through the platform shell
/// (`sh -c`, on Windows `cmd /D /S /C`), gets the same input, and may
/// take [`CHAIN_TIMEOUT_MS`] less the time this process has used before it
/// starts the command, the wait for its own input included: about a second
/// at best. A command that needs longer loses its output, never ours. Its
/// last line and ours are joined with ` | `.
///
/// **The other commands**: `status`, `next`, `profile show` and `run` use the
/// profile of the calling session ([`crate::dealer::calling_session`]) and
/// else of the current directory. `status` and `next` read usage afresh and
/// without a byte limit. `status --all` ranks every pot. `next` prints the id
/// of the first usable pot of the profile in ranked order
/// ([`crate::rank::best`]), the subscription to turn to, and exits with a
/// policy error when there is none; where a task would go is another
/// question, which `run --dry-run` answers
/// ([`crate::exec::handover_pot`]). `profile set` without `--dir` and
/// `--session` pins the current directory, and `profile unset` takes the
/// same options to remove that pin again. `run` takes the task from its
/// arguments, joined with spaces, or from standard input when there are
/// none; `--timeout 0` is a usage error. `install` prints
/// [`crate::install::preview`] of every planned file and writes only with
/// `--apply`. `config check` prints the profiles and pots it understood, and
/// `config init` writes the example configuration where `config path` says,
/// creating the directory, and refuses when a file is there. `doctor` exits
/// 1 when a check fails.
pub fn run(args: impl IntoIterator<Item = OsString>) -> i32 {
    let args: Vec<OsString> = args.into_iter().collect();
    let output = if is_guarded(&args) {
        guarded(&args)
    } else {
        command(&args)
    };
    emit(&output)
}

/// The name this program is installed under and is looked for on `PATH`.
const NAME: &str = "tokendealer";

/// What the status line shows where the pots would be when the configuration
/// cannot be read.
const CONFIG_ERROR: &str = "tokendealer: config error";

/// What stands between the last line of a chained command and our own.
const CHAIN_SEPARATOR: &str = " | ";

/// What `status --profile` gives as the reason for the profile it shows.
const NAMED_BECAUSE: &str = "named with --profile";

/// What a command leaves behind. Every handler returns one and only [`run`]
/// prints it, so that a test can look at an answer without capturing a
/// stream. The one exception is the client a task is handed to: it writes to
/// the streams it inherits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Output {
    /// Written to standard output.
    stdout: String,
    /// Written to standard error.
    stderr: String,
    /// The exit code.
    code: i32,
}

impl Output {
    /// Text for standard output, and success.
    fn text(stdout: String) -> Self {
        Self {
            stdout,
            ..Self::default()
        }
    }

    /// An error as every command but the two guarded ones ends on it:
    /// `tokendealer: <message>` on standard error and the error's exit code.
    fn failure(error: &Error) -> Self {
        Self {
            stdout: String::new(),
            stderr: format!("{NAME}: {error}\n"),
            code: error.exit_code(),
        }
    }
}

impl From<HookOutput> for Output {
    /// What an adapter wants a hook process to write is written as it is.
    fn from(answer: HookOutput) -> Self {
        Self {
            stdout: answer.stdout,
            stderr: answer.stderr,
            code: answer.exit,
        }
    }
}

/// Print what a command left behind and return its exit code. A reader that
/// has gone away is no reason to fail, and `print!` would even panic on it,
/// so the write is allowed to fail in silence.
///
/// The write happens under [`EMITTED`], so that the watchdog of a guarded
/// command waits for it instead of ending the process in the middle of it.
fn emit(output: &Output) -> i32 {
    let mut emitted = EMITTED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut stdout = io::stdout().lock();
    let _ = stdout.write_all(output.stdout.as_bytes());
    let _ = stdout.flush();
    let _ = io::stderr().lock().write_all(output.stderr.as_bytes());
    *emitted = true;
    output.code
}

/// Whether the command line starts one of the two commands a client runs on
/// every prompt. Only the raw first argument is looked at: whatever follows
/// it, and however badly it parses, the rules of [`run`] for the two apply.
fn is_guarded(args: &[OsString]) -> bool {
    args.get(1)
        .is_some_and(|first| first == "hook" || first == "statusline")
}

/// Answer `hook` or `statusline` under the rules of [`run`]: no panic shows,
/// the watchdog runs before anything else is done, and whatever goes wrong
/// ends in exit code 0.
fn guarded(args: &[OsString]) -> Output {
    // The default hook prints a message and a backtrace hint; a client would
    // show that to the user in the middle of a prompt.
    std::panic::set_hook(Box::new(|_| {}));
    let started = Instant::now();
    start_watchdog();
    match std::panic::catch_unwind(|| parsed_answer(args, started)) {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => Output {
            stderr: fault_line(&error),
            ..Output::default()
        },
        Err(_) => Output::default(),
    }
}

/// Start the thread that ends this process with exit code 0 once
/// [`HOOK_DEADLINE_MS`] have passed, whatever the rest of it is doing by
/// then. A client waits for its hook; a hook that hangs on a lock, a pipe or
/// a slow disk would hold up the prompt, and letting the prompt through is
/// always the better answer.
///
/// An answer that is being written when the deadline comes is let finish:
/// the watchdog waits for [`EMITTED`] up to [`EMIT_PATIENCE`], and once the
/// answer is out it leaves the exit to the process, whose code may be a
/// decision. Only a write that hangs past that is cut off.
fn start_watchdog() {
    let watch = || {
        thread::sleep(Duration::from_millis(deadline_ms()));
        match at_deadline(&EMITTED, EMIT_PATIENCE) {
            // The guard is held to the end, so nothing is written after.
            AtDeadline::Unwritten(_guard) => std::process::exit(0),
            AtDeadline::Stuck => std::process::exit(0),
            AtDeadline::Written => {}
        }
    };
    // Without the thread there is no deadline, and still a hook that answers.
    let _ = thread::Builder::new().spawn(watch);
}

/// What the watchdog finds when the deadline has come.
#[derive(Debug)]
enum AtDeadline<'a> {
    /// Nothing has been written, and the guard keeps it that way.
    Unwritten(MutexGuard<'a, bool>),
    /// The answer is out; the process ends by itself.
    Written,
    /// An answer has been written for longer than the watchdog waits.
    Stuck,
}

/// Take `emitted` for the watchdog, trying for at most `patience` while an
/// answer is being written under it.
fn at_deadline(emitted: &Mutex<bool>, patience: Duration) -> AtDeadline<'_> {
    let waiting = Instant::now();
    loop {
        let guard = match emitted.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) if waiting.elapsed() < patience => {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(TryLockError::WouldBlock) => return AtDeadline::Stuck,
        };
        return if *guard {
            AtDeadline::Written
        } else {
            AtDeadline::Unwritten(guard)
        };
    }
}

/// Parse a command line that starts a guarded command and answer it. A
/// command line that does not parse is an error like any other here: clap's
/// own text is several lines long and would exit with 2.
fn parsed_answer(args: &[OsString], started: Instant) -> Result<Output> {
    let cli = Cli::try_parse_from(args)
        .map_err(|_| Error::Usage("the command line was not understood".to_string()))?;
    answer(cli.command, started)
}

/// Parse the command line of every other command, answer it, and turn an
/// error into the output [`run`] promises for it.
fn command(args: &[OsString]) -> Output {
    match Cli::try_parse_from(args) {
        Ok(cli) => {
            answer(cli.command, Instant::now()).unwrap_or_else(|error| Output::failure(&error))
        }
        Err(error) => usage_output(&error),
    }
}

/// A session id given with `--session`. One the store would keep under the
/// name `_` is refused: an empty one, which is what
/// `--session "$CLAUDE_CODE_SESSION_ID"` gives where the variable is not set,
/// one of blanks or of dots alone, and `_` itself. No client reports such a
/// session, so a pin on it would never be looked at.
fn session_id(text: &str) -> std::result::Result<String, String> {
    if crate::store::safe_name(text.trim()) == "_" {
        return Err("not a usable session id; an empty one usually means \
                    the variable that should hold it is not set"
            .into());
    }
    Ok(text.to_string())
}

/// What clap's verdict on a command line becomes: help and version go to
/// standard output and are a success, a mistake goes to standard error with
/// the exit code of a usage error.
fn usage_output(error: &clap::Error) -> Output {
    let text = error.render().to_string();
    if error.use_stderr() {
        Output::failure(&Error::Usage(text.trim_end().to_string()))
    } else {
        Output::text(text)
    }
}

/// The one line a guarded command writes to standard error about what went
/// wrong: `tokendealer: <message>`, with its line end. It is one line
/// whatever the message holds, because a client may show it to the user.
fn fault_line(error: &Error) -> String {
    format!("{}\n", render::printable(&format!("{NAME}: {error}")))
}

/// This program as it is written into hook files and named in commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Program {
    /// The path `install` writes into hook files: the entry on `PATH` when
    /// that is this very file, not resolved through symbolic links, so that
    /// an update which moves the link's target leaves the hooks working; else
    /// the path this process was started from.
    pub(crate) path: PathBuf,
    /// How a command shown to the assistant or the user names the program:
    /// the bare word `tokendealer` when `PATH` leads to this file, else its
    /// path as [`install::shown_word`] writes it for the shell of the
    /// platform.
    pub(crate) word: String,
}

/// This program on this machine; see [`Program`].
pub(crate) fn this_program(env: Env) -> Program {
    let exe = std::env::current_exe().ok();
    let on_path = process::find_program(NAME, env);
    program_from(exe, on_path, &same_file, cfg!(windows))
}

/// The rule behind [`this_program`], with the look at the file system handed
/// in. `exe` is where this process was started from, `on_path` what `PATH`
/// finds under our name, and `same` says whether two paths are one file.
/// `windows` says for which platform's shell the path is written as a word.
fn program_from(
    exe: Option<PathBuf>,
    on_path: Option<PathBuf>,
    same: &dyn Fn(&Path, &Path) -> bool,
    windows: bool,
) -> Program {
    match (on_path, exe) {
        (Some(found), Some(exe)) if same(&found, &exe) => Program {
            path: found,
            word: NAME.to_string(),
        },
        // Another file of our name on `PATH` is another build; a command
        // that named it would not reach this one.
        (_, Some(exe)) => Program {
            word: install::shown_word(&exe.to_string_lossy(), windows),
            path: exe,
        },
        // A process that cannot tell where it was started from can only go
        // by its name.
        (found, None) => Program {
            path: found.unwrap_or_else(|| PathBuf::from(NAME)),
            word: NAME.to_string(),
        },
    }
}

/// Whether two paths lead to the same file once every symbolic link is
/// followed. A path that cannot be followed is the same as nothing.
fn same_file(one: &Path, other: &Path) -> bool {
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    real(one).zip(real(other)).is_some_and(|(a, b)| a == b)
}

/// What a command knows of this machine before it reads the configuration.
/// A [`World`] is made of this, a configuration and the store; a test builds
/// one from a tempdir and a map of variables.
struct Scene<'a> {
    /// The environment of this process.
    env: Env<'a>,
    /// Where things are.
    dirs: Dirs,
    /// The directory this process was started in; empty when it has none,
    /// which matches no rule and no pin.
    cwd: PathBuf,
    /// This program.
    program: Program,
    /// The adapters.
    clients: ClientLookup,
    /// The current time.
    now: Unix,
}

impl Scene<'static> {
    /// The machine this process runs on.
    fn here() -> Result<Self> {
        let env: Env<'static> = &paths::process_env;
        Ok(Self {
            env,
            dirs: paths::dirs(env)?,
            cwd: std::env::current_dir().unwrap_or_default(),
            program: this_program(env),
            clients: clients::client,
            now: time::now(),
        })
    }
}

impl Scene<'_> {
    /// Run `act` in the world of this scene and `config`. The state
    /// directory is opened here, once per command. Usage is read up to
    /// `max_bytes`, and the lock of the store is waited for as long as
    /// `caller` can wait.
    fn with_world<R>(
        &self,
        config: &Config,
        max_bytes: Option<u64>,
        caller: Caller,
        act: impl FnOnce(&World) -> Result<R>,
    ) -> Result<R> {
        let store = Store::open(&self.dirs.state_dir)?;
        let store = match caller {
            Caller::Client => store,
            Caller::Person => store.patient(),
        };
        let world = World {
            config,
            store: &store,
            dirs: &self.dirs,
            env: self.env,
            clients: self.clients,
            program: &self.program.word,
            max_bytes,
            now: self.now,
        };
        act(&world)
    }

    /// Run `act` in the world a command of the user gets: the configuration
    /// must be there and readable, usage is read without a byte limit, and
    /// an update waits seconds for the lock of the store, not 250 ms.
    fn in_world(&self, act: impl FnOnce(&World) -> Result<Output>) -> Result<Output> {
        let config = Config::load(&self.dirs.config_file)?;
        self.with_world(&config, None, Caller::Person, act)
    }
}

/// Who started a command, which decides how long it may wait for the lock
/// of the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caller {
    /// A client, for a hook or its status line: 250 ms.
    Client,
    /// A person, for every other command: [`store::PATIENT_LOCK_WAIT`].
    Person,
}

/// What a hook finds where the configuration file should be.
enum Configuration {
    /// A configuration that can be used.
    Loaded(Box<Config>),
    /// No file: tokendealer is installed and not set up, which is nobody's
    /// mistake and nothing to talk about.
    Missing,
    /// A file that cannot be read or does not hold a valid configuration.
    Broken,
}

/// Look for the configuration the way a hook does, which has to tell a file
/// that is not there from one that is there and wrong. What is wrong with it
/// is not kept: the parser's message can quote the file, and nothing of the
/// file may reach a hook's output.
fn configuration(file: &Path) -> Configuration {
    match Config::load(file) {
        Ok(config) => Configuration::Loaded(Box::new(config)),
        Err(_) if matches!(file.try_exists(), Ok(false)) => Configuration::Missing,
        Err(_) => Configuration::Broken,
    }
}

/// Answer one parsed command: the dispatch table of the program, and
/// nothing else. `started` is when this process began to work, for the one
/// command that has to share out a deadline.
///
/// The configuration commands make no [`Scene`] and open no state
/// directory: looking at the configuration must not create anything, and the
/// example needs nothing of this machine, not even a home directory.
fn answer(command: Command, started: Instant) -> Result<Output> {
    match command {
        Command::Config { action } => config_command(&action),
        Command::Hook { client, event } => hook_command(client, event.as_deref()),
        Command::Statusline { chain_b64 } => statusline_command(chain_b64.as_deref(), started),
        Command::Status { json, profile, all } => {
            in_world(|scene, world| status(world, &scene.cwd, json, profile.as_deref(), all))
        }
        Command::Next { profile } => {
            in_world(|scene, world| next(world, &scene.cwd, profile.as_deref()))
        }
        Command::Profile { action } => {
            let action = action.unwrap_or(ProfileAction::Show { dir: None });
            in_world(|scene, world| profile_command(world, &scene.cwd, &action))
        }
        Command::Run(args) => in_world(|scene, world| run_command(world, &scene.cwd, args)),
        Command::Refresh { pots } => in_world(|_, world| refresh(world, &pots)),
        Command::Models { pots, json } => in_world(|_, world| models_command(world, &pots, json)),
        Command::Install {
            client,
            apply,
            remove,
        } => in_world(|scene, world| {
            install_command(world, &scene.program.path, client, apply, remove)
        }),
        Command::Doctor => doctor_entry(),
    }
}

/// Run `act` on this machine, in the world a command of the user gets; see
/// [`Scene::in_world`]. The scene is handed in as well, for what a world
/// does not hold: where the command was started and where this program is.
fn in_world(act: impl FnOnce(&Scene, &World) -> Result<Output>) -> Result<Output> {
    let scene = Scene::here()?;
    scene.in_world(|world| act(&scene, world))
}

/// `tokendealer hook`: answer the payload on standard input, or nothing
/// when none arrives.
fn hook_command(client: ClientKind, event_arg: Option<&str>) -> Result<Output> {
    let scene = Scene::here()?;
    match read_input() {
        Some(payload) => hook(&scene, client, event_arg, &payload),
        None => Ok(Output::default()),
    }
}

/// `tokendealer statusline`: draw the status line for the JSON on standard
/// input, or nothing when none arrives.
fn statusline_command(chain: Option<&str>, started: Instant) -> Result<Output> {
    let scene = Scene::here()?;
    match read_input() {
        Some(payload) => Ok(statusline(&scene, chain, &payload, started)),
        None => Ok(Output::default()),
    }
}

/// `tokendealer run`: make the request from what the command line gave and
/// hand it over from the directory `cwd`.
fn run_command(world: &World, cwd: &Path, args: RunArgs) -> Result<Output> {
    let request = RunRequest {
        profile: args.profile,
        pot: args.pot,
        mode: args.mode,
        task: task_text(&args.task, read_task)?,
        cwd: cwd.to_path_buf(),
        timeout_secs: args.timeout,
        model: args.model,
    };
    hand_over(world, &request, args.dry_run)
}

/// `tokendealer doctor` as the command line starts it: the full report with
/// a configuration, and without one the short report of
/// [`doctor::without_config`], exit code 1, so that the first command after
/// an install still says what is there and what to do.
fn doctor_entry() -> Result<Output> {
    let scene = Scene::here()?;
    match Config::load(&scene.dirs.config_file) {
        Ok(_) => scene.in_world(|world| Ok(doctor_command(world, &scene.cwd))),
        Err(error) => {
            let checks = doctor::without_config(&error, scene.env, scene.clients);
            Ok(Output {
                stdout: doctor::render(&checks),
                stderr: String::new(),
                code: 1,
            })
        }
    }
}

/// `tokendealer doctor`: the report, and exit code 1 when a check failed.
fn doctor_command(world: &World, cwd: &Path) -> Output {
    let checks = doctor::report(world, cwd);
    Output {
        stdout: doctor::render(&checks),
        stderr: String::new(),
        code: i32::from(!doctor::healthy(&checks)),
    }
}

/// Read what a client hands a hook or a status line on standard input, as
/// far as [`MAX_PAYLOAD_BYTES`]. `None` when standard input is a terminal,
/// where nobody will ever send a payload, or has not ended after
/// [`HOOK_STDIN_WAIT_MS`]; the thread that reads is then left behind and ends
/// with the process. Bytes that are not UTF-8 are replaced, not refused: they
/// can only stand in the text of a prompt, which nobody reads here.
fn read_input() -> Option<String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return None;
    }
    let (sender, receiver) = mpsc::channel();
    let read = move || {
        let mut bytes = Vec::new();
        let read = stdin.lock().take(MAX_PAYLOAD_BYTES).read_to_end(&mut bytes);
        // Nobody listens any more once the wait is over.
        let _ = sender.send(read.map(|_| bytes));
    };
    thread::Builder::new().spawn(read).ok()?;
    let wait = Duration::from_millis(HOOK_STDIN_WAIT_MS);
    let bytes = receiver.recv_timeout(wait).ok()?.ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Answer a client hook: nothing without a configuration file, the one line
/// about a broken one on session start, and otherwise what
/// [`dealer::handle`] decides, written the way the client reads it.
fn hook(
    scene: &Scene,
    client: ClientKind,
    event_arg: Option<&str>,
    payload: &str,
) -> Result<Output> {
    let adapter = (scene.clients)(client);
    let config = match configuration(&scene.dirs.config_file) {
        Configuration::Loaded(config) => config,
        Configuration::Missing => return Ok(Output::default()),
        Configuration::Broken => return broken_config_answer(scene, adapter, event_arg, payload),
    };
    scene.with_world(
        &config,
        Some(dealer::HOOK_MAX_BYTES),
        Caller::Client,
        |world| {
            let event = adapter.parse_event(event_arg, payload)?;
            let decision = dealer::handle(world, &event);
            Ok(adapter.render(&event, &decision).into())
        },
    )
}

/// What a hook answers while the configuration cannot be read: on session
/// start one line of context that says so, and nothing on any other event. A
/// prompt is never refused over it: without rules there is nothing to
/// refuse by. A handed-over task hears nothing, as from every hook.
fn broken_config_answer(
    scene: &Scene,
    adapter: &dyn Client,
    event_arg: Option<&str>,
    payload: &str,
) -> Result<Output> {
    let event = adapter.parse_event(event_arg, payload)?;
    if event.kind != EventKind::SessionStart || dealer::handed_over(scene.env) {
        return Ok(Output::default());
    }
    let context = format!(
        "[tokendealer] The configuration cannot be read, so no profile rules are applied. \
         Run: {} config check",
        scene.program.word
    );
    let decision = Decision {
        block: None,
        context: Some(context),
    };
    Ok(adapter.render(&event, &decision).into())
}

/// Print the status line: what the chained command printed, then our own
/// segment. The chained command is started first and runs while our
/// segment is made, so that the time ours takes, a wait for the lock of the
/// store included, does not come off what the command gets: what is left of
/// the deadline when it starts. A fault in our segment costs that segment
/// and one line on standard error, never the user's own status line.
fn statusline(scene: &Scene, chain: Option<&str>, payload: &str, started: Instant) -> Output {
    let running = chain.and_then(install::b64_decode).and_then(|command| {
        let limit = chain_limit(started.elapsed(), deadline_ms());
        start_chain(scene, &command, payload, limit)
    });
    let (ours, fault) = match own_segment(scene, payload) {
        Ok(ours) => (ours, None),
        Err(error) => (None, Some(error)),
    };
    let chained = running.and_then(|(running, limit)| running.finish(limit, scene.env).ok());
    Output {
        stdout: joined(chained.as_deref(), ours.as_deref()),
        stderr: fault.as_ref().map(fault_line).unwrap_or_default(),
        code: 0,
    }
}

/// Our segment of the status line: none without a configuration file,
/// [`CONFIG_ERROR`] with one that cannot be read, and else
/// [`status_segment`].
fn own_segment(scene: &Scene, payload: &str) -> Result<Option<String>> {
    match configuration(&scene.dirs.config_file) {
        Configuration::Missing => Ok(None),
        Configuration::Broken => Ok(Some(CONFIG_ERROR.to_string())),
        Configuration::Loaded(config) => scene.with_world(
            &config,
            Some(dealer::HOOK_MAX_BYTES),
            Caller::Client,
            |world| Ok(Some(status_segment(world, &scene.cwd, payload))),
        ),
    }
}

/// Take in what Claude Code's status line JSON says and make our segment
/// from it.
///
/// The reading is stored for the pot this session draws from, merged with
/// the stored one as [`dealer::keep_status_reading`] says, and only when the
/// JSON shows a window: before the first answer of a session it shows
/// none, and the reading the store has must then stay. The profile is that
/// of the session and the directory the JSON names, `cwd` standing in for a
/// directory it does not name. While the state cannot be read, the profile
/// is the one a rule gives, as the hooks decide then, and `?` only where no
/// rule answers ([`dealer::shown_profile`]). The pots are ranked on stored
/// readings alone: a status line is drawn many times a minute and reads no
/// logs.
fn status_segment<'a>(world: &World<'a>, cwd: &Path, payload: &str) -> String {
    let config: &'a Config = world.config;
    let client = ClientKind::ClaudeCode;
    let input = claude::parse_statusline(payload);
    let session = dealer::session_pot(world, client);
    if let Some(pot) = session.pot()
        && let Some(reading) = claude::reading(pot, &input, world.now)
    {
        dealer::keep_status_reading(world, pot, reading);
    }
    let id = input.session_id.as_deref().map(|id| (client, id));
    let dir = input.cwd.as_deref().unwrap_or(cwd);
    let profile = dealer::shown_profile(world, id, dir);
    let pots = profile
        .as_ref()
        .map(|profile| config.pots_for(&profile.profile))
        .unwrap_or_default();
    let stored = |pots: &[&Pot]| stored_readings(world, pots);
    let view = overview(&pots, profile.as_ref(), Some(session), stored, world.now);
    render::statusline(
        profile.as_ref(),
        view.own,
        view.mismatch,
        &view.ranked,
        &view.readings,
        world.now,
    )
}

/// The readings the store holds for `pots`, by pot id, without a look at any
/// client.
fn stored_readings(world: &World, pots: &[&Pot]) -> BTreeMap<String, Reading> {
    pots.iter()
        .filter_map(|pot| Some((pot.id.clone(), dealer::stored_reading(world, pot)?)))
        .collect()
}

/// The pots a table or a status line shows, with what is known of them.
struct Overview<'a> {
    /// The pot the session draws from, when that can be told.
    own: Option<&'a Pot>,
    /// Whether the session runs on a pot outside its profile.
    mismatch: bool,
    /// The pots in the order to use them.
    ranked: Vec<Ranked<'a>>,
    /// The readings of the pots, and of the session's own pot, by pot id.
    readings: BTreeMap<String, Reading>,
}

/// Rank `pots` for a session of `profile` that draws from `session`, on the
/// readings `read` gives. `session` is `None` for a command that no client
/// session started. The mismatch is judged by [`dealer::is_outside`], the
/// rule the hooks warn and refuse by, so that a table can never disagree
/// with a hook about it. The session's own pot is read as well, also where
/// it is not among `pots`.
fn overview<'a>(
    pots: &[&'a Pot],
    profile: Option<&Resolved>,
    session: Option<SessionPot<'a>>,
    read: impl FnOnce(&[&Pot]) -> BTreeMap<String, Reading>,
    now: Unix,
) -> Overview<'a> {
    let own = session.and_then(SessionPot::pot);
    let readings = read(&dealer::with_own(pots, own));
    let outside = |(profile, pot)| dealer::is_outside(profile, pot);
    Overview {
        own,
        mismatch: profile.zip(session).is_some_and(outside),
        ranked: rank::rank(pots, &readings, now),
        readings,
    }
}

/// How long a chained command may run when `elapsed` of the deadline is
/// used up already: what is left of `deadline_ms` once the reserve is set
/// aside, which for [`HOOK_DEADLINE_MS`] is [`CHAIN_TIMEOUT_MS`]. A command
/// that the watchdog cut off would take our own line with it and stay
/// behind as a process nobody waits for.
fn chain_limit(elapsed: Duration, deadline_ms: u64) -> Duration {
    let usable = deadline_ms.saturating_sub(CHAIN_RESERVE_MS);
    Duration::from_millis(usable).saturating_sub(elapsed)
}

/// Start the chained status line command with `input`, to be given `limit`
/// from now; `None` when there is no time left or it cannot be started. What
/// it prints is `None` too when it fails, prints nothing readable or runs
/// out of time. It is the user's own command, taken from the settings file
/// that `install` replaced it in.
fn start_chain(
    scene: &Scene,
    command: &str,
    input: &str,
    limit: Duration,
) -> Option<(process::Briefly, Duration)> {
    if limit.is_zero() {
        return None;
    }
    let running = process::start_shell_briefly(command, input, &scene.cwd, scene.env).ok()?;
    Some((running, limit))
}

/// The output of the status line: what the chained command printed, with our
/// segment joined onto its last line by [`CHAIN_SEPARATOR`]. Either may be
/// missing; without both nothing is printed, not even a line end.
fn joined(chained: Option<&str>, ours: Option<&str>) -> String {
    let chained = chained.map(str::trim_end).filter(|text| !text.is_empty());
    match (chained, ours) {
        (Some(chained), Some(ours)) => format!("{chained}{CHAIN_SEPARATOR}{ours}\n"),
        (Some(text), None) | (None, Some(text)) => format!("{text}\n"),
        (None, None) => String::new(),
    }
}

/// The profile a command of the user works under: that of the client session
/// it was started from, if any, in the directory `cwd`.
fn profile_here(world: &World, cwd: &Path) -> Result<Option<Resolved>> {
    let caller = dealer::calling_session(world);
    let session = caller.as_ref().map(|(client, id)| (*client, id.as_str()));
    dealer::session_profile(world, session, cwd)
}

/// The pot the calling session draws from, or `None` for a command that no
/// client session started.
fn calling_pot<'a>(world: &World<'a>) -> Option<SessionPot<'a>> {
    let (client, _) = dealer::calling_session(world)?;
    Some(dealer::session_pot(world, client))
}

/// `tokendealer status`: the pots of the profile, or of `named`, or with
/// `all` every pot, ranked on readings taken now.
///
/// The first line and the mismatch mark speak of the profile that applies
/// here. Only when `named` is another one does the first line name that
/// instead, with [`NAMED_BECAUSE`] as its reason: the table below it then
/// answers a question about that profile, not about this session.
fn status<'a>(
    world: &World<'a>,
    cwd: &Path,
    as_json: bool,
    named: Option<&str>,
    all: bool,
) -> Result<Output> {
    let config: &'a Config = world.config;
    if let Some(name) = named {
        dealer::require_profile(config, name)?;
    }
    let profile = profile_here(world, cwd)?;
    let here = profile.as_ref().map(|profile| profile.profile.as_str());
    let pots: Vec<&Pot> = match (all, named.or(here)) {
        (true, _) => config.pots.iter().collect(),
        (false, Some(name)) => config.pots_for(name),
        (false, None) => Vec::new(),
    };
    let fresh = |pots: &[&Pot]| dealer::readings(world, pots, 0);
    let view = overview(
        &pots,
        profile.as_ref(),
        calling_pot(world),
        fresh,
        world.now,
    );
    let named = named.filter(|name| Some(*name) != here);
    Ok(Output::text(if as_json {
        status_json(&view, profile.as_ref(), named)
    } else {
        status_table(&view, profile.as_ref(), named, world.now)
    }))
}

/// The status table of [`render::status`], with the first line rewritten
/// when the table is about a profile `named` on the command line.
fn status_table(
    view: &Overview,
    profile: Option<&Resolved>,
    named: Option<&str>,
    now: Unix,
) -> String {
    let table = render::status(
        profile,
        view.own,
        view.mismatch,
        &view.ranked,
        &view.readings,
        now,
    );
    let rest = table.split_once('\n').map_or("", |(_, rest)| rest);
    match named {
        Some(name) => format!("profile: {name} ({NAMED_BECAUSE})\n{rest}"),
        None => table,
    }
}

/// [`render::status_json`] as pretty text with a final newline, with the
/// `profile` member rewritten when the answer is about a profile `named` on
/// the command line.
fn status_json(view: &Overview, profile: Option<&Resolved>, named: Option<&str>) -> String {
    let mut value = render::status_json(
        profile,
        view.own,
        view.mismatch,
        &view.ranked,
        &view.readings,
    );
    if let (Some(name), Some(members)) = (named, value.as_object_mut()) {
        let profile = json!({ "name": name, "because": NAMED_BECAUSE });
        members.insert("profile".to_string(), profile);
    }
    format!("{value:#}\n")
}

/// `tokendealer next`: the id of the pot to turn to next, for the profile
/// `named` or the one that applies here. That is [`rank::best`] of all pots
/// of the profile on readings taken now: the first usable one in the order
/// `status` shows. The status line and a threshold notice name their next
/// pot by the same rule. Where `run` would send a task is the other
/// question, with checks of its own ([`exec::handover_pot`]). Without a
/// profile, and without a pot that can take work, the answer is a refusal
/// that says why.
fn next<'a>(world: &World<'a>, cwd: &Path, named: Option<&str>) -> Result<Output> {
    let config: &'a Config = world.config;
    let name = match named {
        Some(name) => {
            dealer::require_profile(config, name)?;
            name.to_string()
        }
        None => match profile_here(world, cwd)? {
            Some(profile) => profile.profile,
            None => return Err(no_profile(world)),
        },
    };
    let pots = config.pots_for(&name);
    let readings = dealer::readings(world, &pots, 0);
    let ranked = rank::rank(&pots, &readings, world.now);
    match rank::best(&ranked) {
        Some(best) => Ok(Output::text(format!("{}\n", best.pot.id))),
        None => Err(nothing_usable(&name, &ranked)),
    }
}

/// The refusal for a command that needs a profile where none applies.
fn no_profile(world: &World) -> Error {
    Error::Policy(format!(
        "no profile applies here; name one with --profile, or pin one with: \
         {} profile set <name>",
        world.program
    ))
}

/// The refusal of `next` for a profile none of whose pots can take work,
/// with the reason each pot gives.
fn nothing_usable(profile: &str, ranked: &[Ranked]) -> Error {
    if ranked.is_empty() {
        return Error::Policy(exec::no_pots(profile));
    }
    let reasons: Vec<String> = ranked
        .iter()
        .map(|entry| format!("{} ({})", entry.pot.id, entry.reason))
        .collect();
    Error::Policy(format!(
        "no pot of the profile {profile} can take work now: {}",
        render::printable(&reasons.join("; "))
    ))
}

/// `tokendealer profile`: show, pin or unpin.
fn profile_command(world: &World, cwd: &Path, action: &ProfileAction) -> Result<Output> {
    match action {
        ProfileAction::Show { dir } => profile_show(world, cwd, dir.as_deref()),
        ProfileAction::Set {
            name,
            dir,
            session,
            this_session,
            client,
        } => match session_target(world, session.as_deref(), *client, *this_session)? {
            Some((client, id)) => pin_session(world, client, &id, name),
            None => pin_dir(world, dir.as_deref().unwrap_or(cwd), name),
        },
        ProfileAction::Unset {
            dir,
            session,
            this_session,
            client,
        } => match session_target(world, session.as_deref(), *client, *this_session)? {
            Some((client, id)) => unpin_session(world, client, &id),
            None => unpin_dir(world, dir.as_deref().unwrap_or(cwd)),
        },
    }
}

/// The session a `profile set` or `profile unset` is about, or `None` for a
/// directory. `--this-session` reads the id from the session variable of the
/// client named with `--client`, or of the first client that has one set; it
/// is what the `/td` command of a chat runs, so the chat need not know its id.
fn session_target(
    world: &World,
    session: Option<&str>,
    client: Option<ClientKind>,
    this_session: bool,
) -> Result<Option<(ClientKind, String)>> {
    if this_session {
        let found = match client {
            Some(kind) => (world.clients)(kind)
                .session_env()
                .and_then(|name| (world.env)(name))
                .map(|id| (kind, id)),
            None => ClientKind::ALL.into_iter().find_map(|kind| {
                let name = (world.clients)(kind).session_env()?;
                let id = (world.env)(name).filter(|id| session_id(id).is_ok())?;
                Some((kind, id))
            }),
        };
        let Some((kind, id)) = found.filter(|(_, id)| session_id(id).is_ok()) else {
            return Err(Error::Usage(no_session_here(world, client)));
        };
        return Ok(Some((kind, id)));
    }
    match (session, client) {
        (Some(id), Some(kind)) => Ok(Some((kind, id.to_string()))),
        (None, Some(kind)) => Err(Error::Usage(format!(
            "--client {kind} needs --session <id> or --this-session"
        ))),
        _ => Ok(None),
    }
}

/// Why `--this-session` found no session: the variables it read, none of
/// which holds a usable id. Their values are never printed.
fn no_session_here(world: &World, client: Option<ClientKind>) -> String {
    let kinds: Vec<ClientKind> = client.map_or_else(|| ClientKind::ALL.to_vec(), |kind| vec![kind]);
    let names: Vec<String> = kinds
        .into_iter()
        .filter_map(|kind| (world.clients)(kind).session_env())
        .map(|name| format!("`{name}`"))
        .collect();
    format!(
        "--this-session found no session here: none of {} holds a session id; \
         run it inside a chat, or name the session with --session",
        names.join(", ")
    )
}

/// `profile show`: the profile and why, as `work (directory matches
/// ~/work/*)`, or `none` with the command that sets one. A directory named
/// with `--dir` is looked at on its own; without it the calling session's
/// pin counts as well. The reason can quote a remote or a directory, which
/// is not our text, so the line is made printable.
fn profile_show(world: &World, cwd: &Path, dir: Option<&Path>) -> Result<Output> {
    let profile = match dir {
        Some(dir) => dealer::session_profile(world, None, dir)?,
        None => profile_here(world, cwd)?,
    };
    let line = match profile {
        Some(profile) => format!("{} ({})", profile.profile, profile.because()),
        None => format!(
            "none (no rule matches and nothing is pinned; pin a profile with: \
             {} profile set <name>)",
            world.program
        ),
    };
    Ok(Output::text(format!("{}\n", render::printable(&line))))
}

/// `profile set <name> --client <client> --session <id>`: pin a session.
fn pin_session(world: &World, client: ClientKind, id: &str, name: &str) -> Result<Output> {
    dealer::pin_session(world, client, id, name)?;
    let id = store::safe_name(id);
    Ok(Output::text(format!(
        "pinned {name} to the {client} session {id}\n"
    )))
}

/// `profile set <name> [--dir <dir>]`: pin a directory.
fn pin_dir(world: &World, dir: &Path, name: &str) -> Result<Output> {
    dealer::pin_dir(world, dir, name)?;
    Ok(Output::text(format!(
        "pinned {name} to {}\n",
        shown_dir(dir)
    )))
}

/// `profile unset [--dir <dir>]`: remove the pin of a directory.
fn unpin_dir(world: &World, dir: &Path) -> Result<Output> {
    let dir_text = shown_dir(dir);
    Ok(Output::text(if dealer::unpin_dir(world, dir)? {
        format!("removed the pin of {dir_text}\n")
    } else {
        format!("{dir_text} has no pin\n")
    }))
}

/// `profile unset --client <client> --session <id>`: take the pin of a
/// session back. The id is shown as the state directory names it, so that
/// nothing from the command line is printed as it came.
fn unpin_session(world: &World, client: ClientKind, id: &str) -> Result<Output> {
    let removed = dealer::unpin_session(world, client, id)?;
    let id = store::safe_name(id);
    Ok(Output::text(if removed {
        format!("removed the pin of the {client} session {id}\n")
    } else {
        format!("the {client} session {id} has no pin\n")
    }))
}

/// A directory from the command line as a pin names it, on one line.
fn shown_dir(dir: &Path) -> String {
    render::printable(&paths::normalize(&dealer::resolved_dir(dir)))
}

/// The task of `run`: its arguments joined with spaces, or what `input`
/// reads when there are none. A task of nothing but white space is a usage
/// error: a client started on it would only burn quota.
fn task_text(words: &[String], input: impl FnOnce() -> Result<String>) -> Result<String> {
    let task = if words.is_empty() {
        input()?
    } else {
        words.join(" ")
    };
    if task.trim().is_empty() {
        return Err(Error::Usage(
            "no task: give it after `--`, or on standard input".to_string(),
        ));
    }
    Ok(task)
}

/// Read the task of `run` from standard input, as far as
/// [`MAX_PAYLOAD_BYTES`]; see [`bounded_task`]. A terminal is not waited on:
/// somebody who typed `tokendealer run` and nothing else should hear what is
/// missing.
fn read_task() -> Result<String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Ok(String::new());
    }
    bounded_task(stdin.lock(), MAX_PAYLOAD_BYTES)
}

/// Read a task from `input`, at most `limit` bytes. A task that reaches the
/// bound is a usage error rather than a task cut short: the client would
/// work on half of what was asked.
fn bounded_task(input: impl Read, limit: u64) -> Result<String> {
    let mut bytes = Vec::new();
    let could_not =
        |kind: io::ErrorKind| Error::Client(format!("the task could not be read: {kind}"));
    input
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| could_not(source.kind()))?;
    if !u64::try_from(bytes.len()).is_ok_and(|read| read <= limit) {
        const MIB: u64 = 1024 * 1024;
        let bound = if limit.is_multiple_of(MIB) {
            format!("{} MiB", limit / MIB)
        } else {
            format!("{limit} bytes")
        };
        return Err(Error::Usage(format!(
            "the task on standard input is longer than {bound}; give a shorter one"
        )));
    }
    String::from_utf8(bytes).map_err(|_| could_not(io::ErrorKind::InvalidData))
}

/// Hand the task of `tokendealer run` over and pass the client's exit code
/// on, or with `dry_run` say what would be started and start nothing. The
/// client writes its answer to the standard output it inherits.
fn hand_over(world: &World, request: &RunRequest, dry_run: bool) -> Result<Output> {
    if dry_run {
        let chosen = exec::choose(world, request)?;
        exec::check_model(world, &chosen, request)?;
        exec::check_installed(world, &chosen)?;
        let plan = exec::plan(world, &chosen, request);
        return Ok(Output::text(format!(
            "{}\n",
            exec::describe(&chosen, &plan)
        )));
    }
    Ok(Output {
        code: exec::run(world, request)?,
        ..Output::default()
    })
}

/// `tokendealer models`: for each pot, the models its client offers, one
/// line per pot as `kiro-work (kiro): auto (default, 1x credits),
/// claude-sonnet-5.5 (1.3x credits)`, or with `--json` an object from pot id
/// to its list. A pot whose client failed goes to standard error and decides
/// the exit code, the first failure winning; the others are still asked.
fn models_command(world: &World, pot_ids: &[String], json: bool) -> Result<Output> {
    let asked = exec::models(world, pot_ids)?;
    let mut output = Output::default();
    let mut found = serde_json::Map::new();
    for (id, result) in asked {
        match result {
            Ok(models) => {
                let client = world.config.pot(&id).map(|pot| pot.client);
                if json {
                    found.insert(id, serde_json::to_value(&models).unwrap_or_default());
                } else {
                    let line = format!(
                        "{id} ({}): {}",
                        client.map_or_else(String::new, |client| client.to_string()),
                        model_names(&models)
                    );
                    output
                        .stdout
                        .push_str(&format!("{}\n", render::printable(&line)));
                }
            }
            Err(error) => {
                output.stderr.push_str(&format!(
                    "{}\n",
                    render::printable(&format!("{NAME}: {id}: {error}"))
                ));
                if output.code == 0 {
                    output.code = error.exit_code();
                }
            }
        }
    }
    if json {
        let text =
            serde_json::to_string_pretty(&serde_json::Value::Object(found)).unwrap_or_default();
        output.stdout.push_str(&format!("{text}\n"));
    }
    Ok(output)
}

/// Models for one line: each name, with its note in brackets; `none known`
/// when the client named none.
fn model_names(models: &[clients::Model]) -> String {
    if models.is_empty() {
        return "none known".to_string();
    }
    let names: Vec<String> = models
        .iter()
        .map(|model| match &model.note {
            Some(note) => format!("{} ({note})", model.id),
            None => model.id.clone(),
        })
        .collect();
    names.join(", ")
}

/// `tokendealer refresh`: ask the clients and say, pot by pot, what came of
/// it. A pot that failed goes to standard error and decides the exit code,
/// the first failure winning; the others are still asked and shown.
///
/// A pot whose client has no command that prints usage is passed over when
/// every pot is asked, and said so by name when it was named: somebody who
/// asks about one pot should hear about that pot. Those lines come last.
fn refresh(world: &World, pot_ids: &[String]) -> Result<Output> {
    let asked = exec::refresh(world, pot_ids)?;
    let silent = not_asked(pot_ids, &asked);
    if asked.is_empty() && silent.is_empty() {
        let text = "no pot has a client that prints its usage\n";
        return Ok(Output::text(text.to_string()));
    }
    let mut output = Output::default();
    for (id, result) in asked {
        match result {
            Ok(reading) => output
                .stdout
                .push_str(&format!("{}\n", refreshed_line(world, &id, reading))),
            Err(error) => {
                output.stderr.push_str(&format!(
                    "{}\n",
                    render::printable(&format!("{NAME}: {id}: {error}"))
                ));
                if output.code == 0 {
                    output.code = error.exit_code();
                }
            }
        }
    }
    for id in silent {
        output
            .stdout
            .push_str(&format!("{}\n", no_usage_command_line(world, id)));
    }
    Ok(output)
}

/// The pots that were named to `refresh` and are not among those it asked,
/// in the order they were named. `exec::refresh` asks every pot whose client
/// has a command that prints usage, so these are the ones whose client has
/// none.
fn not_asked<'a>(
    pot_ids: &'a [String],
    asked: &[(String, Result<Option<Reading>>)],
) -> Vec<&'a str> {
    let was_asked = |id: &str| asked.iter().any(|(asked, _)| asked == id);
    let named = pot_ids.iter().map(String::as_str);
    named.filter(|id| !was_asked(id)).collect()
}

/// What `refresh` says about a named pot whose client has no command that
/// prints usage: the pot and the client, so that the answer cannot be read
/// as one about every pot.
fn no_usage_command_line(world: &World, id: &str) -> String {
    match world.config.pot(id) {
        Some(pot) => format!(
            "{id}: the client {} has no command that prints its usage",
            pot.client
        ),
        None => format!("{id}: its client has no command that prints its usage"),
    }
}

/// What `refresh` says about a pot whose client answered: the pot as
/// [`render::pot_summary`] writes it on its new reading, or that the answer
/// held no usage, with the pot, its client and the program that was asked.
fn refreshed_line(world: &World, id: &str, reading: Option<Reading>) -> String {
    let Some(pot) = world.config.pot(id) else {
        return format!("{id}: the client printed no usage");
    };
    let Some(reading) = reading else {
        let program = (world.clients)(pot.client).program();
        return format!(
            "{id}: the client {} ({program}) printed no usage",
            pot.client
        );
    };
    let readings = BTreeMap::from([(pot.id.clone(), reading)]);
    let ranked = rank::rank(&[pot], &readings, world.now);
    ranked.first().map_or_else(
        || id.to_string(),
        |entry| render::printable(&render::pot_summary(entry, world.now)),
    )
}

/// `tokendealer install`: show what each hook file would become, and with
/// `apply` write it and say what happened. Nothing is written without
/// `apply`. When a file cannot be written, what was done before it is still
/// shown, and the error ends the command.
fn install_command(
    world: &World,
    exe: &Path,
    client: ClientKind,
    apply: bool,
    remove: bool,
) -> Result<Output> {
    let plans = install::plans(world, client, exe, remove)?;
    if plans.is_empty() {
        return Ok(Output::text(format!(
            "nothing to do: no hook file of {client} holds an entry of ours\n"
        )));
    }
    let mut text = String::new();
    for plan in &plans {
        text.push_str(&install::preview(plan));
    }
    for path in install::foreign_commands(world, client)? {
        text.push_str(&format!(
            "{}: a /{} command of another author; left alone\n",
            path.display(),
            install::COMMAND_NAME
        ));
    }
    if !apply {
        if plans.iter().any(changes) {
            text.push_str("nothing was written; run again with --apply to write\n");
        }
        return Ok(Output::text(text));
    }
    for plan in &plans {
        match install::apply(plan, world.now) {
            Ok(outcome) => text.push_str(&outcome_line(plan, &outcome)),
            Err(error) => {
                return Ok(Output {
                    stdout: text,
                    ..Output::failure(&error)
                });
            }
        }
    }
    Ok(Output::text(text))
}

/// Whether applying a plan would change anything on disk.
fn changes(plan: &FilePlan) -> bool {
    match &plan.before {
        Some(before) => *before != plan.content,
        // No file and no content is a removal with nothing to remove.
        None => !plan.content.is_empty(),
    }
}

/// One line on what `apply` did with a planned file: whether it was written,
/// removed or left as it was, and where the content it replaced is kept.
fn outcome_line(plan: &FilePlan, outcome: &Outcome) -> String {
    let path = outcome.path.display();
    let line = match (&outcome.backup, outcome.changed) {
        (_, false) => format!("{path}: unchanged"),
        (Some(backup), true) => format!("{path}: written, backup at {}", backup.display()),
        (None, true) if plan.content.is_empty() => format!("{path}: removed"),
        (None, true) => format!("{path}: written"),
    };
    format!("{}\n", render::printable(&line))
}

/// `tokendealer config`: the example, the place of the file, what the file
/// holds, or a first file. None of them opens the state directory: looking
/// at the configuration must not create anything there. The example is
/// answered without a look at this machine; the others only need to know
/// where things are.
fn config_command(action: &ConfigAction) -> Result<Output> {
    let dirs = || paths::dirs(&paths::process_env);
    match action {
        ConfigAction::Example => Ok(Output::text(config::EXAMPLE.to_string())),
        ConfigAction::Path => Ok(config_path(&dirs()?)),
        ConfigAction::Check => config_check(&dirs()?),
        ConfigAction::Init => config_init(&dirs()?, &this_program(&paths::process_env).word),
    }
}

/// `config path`: where the configuration file is expected.
fn config_path(dirs: &Dirs) -> Output {
    Output::text(format!("{}\n", dirs.config_file.display()))
}

/// `config check`: read the file and say what it holds; see
/// [`config_report`].
fn config_check(dirs: &Dirs) -> Result<Output> {
    let config = Config::load(&dirs.config_file)?;
    let rules = dealer::path_rules(&config, &dirs.home);
    Ok(Output::text(config_report(
        &dirs.config_file,
        &config,
        &rules,
    )))
}

/// `config init`: write the example configuration where `config path` says,
/// creating the directory above it, and say what to do next. `program` is
/// how this program is named in a command.
///
/// A file that is there is never written over: it may be a configuration
/// somebody wrote, and the refusal names it. The file is written by this
/// program and not through a redirection of `config example`, because a
/// shell decides the encoding of what it redirects, and Windows PowerShell
/// writes UTF-16, which is then refused as a configuration.
///
/// Where the directory cannot be made because a file stands in its place or
/// above it, the answer names that file; see [`file_in_the_way`].
fn config_init(dirs: &Dirs, program: &str) -> Result<Output> {
    let file = &dirs.config_file;
    if let Some(dir) = file.parent() {
        create_private_dirs(dir).map_err(|source| no_directory(dir, file, source))?;
    }
    match write_new_file(file, config::EXAMPLE) {
        Ok(()) => {
            let path = file.display();
            let line = format!("{path}: written; edit it, then run: {program} config check");
            Ok(Output::text(format!("{}\n", render::printable(&line))))
        }
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => Err(already_there(file)),
        Err(source) => Err(Error::io(file, source)),
    }
}

/// Why the directory `dir` for the configuration `file` could not be made.
/// With a file in the way the system only says `File exists` or `Not a
/// directory`, and which of the two depends on the system; so the file is
/// looked for and named, with what to do about it. Anything else, such as a
/// directory that takes no write, is the system's own error with the path.
fn no_directory(dir: &Path, file: &Path, source: io::Error) -> Error {
    match file_in_the_way(dir) {
        Some(blocker) => Error::Config(format!(
            "{} is a file, so no directory can be made there for {}; move the file away, or \
             name another place for the configuration in TOKENDEALER_CONFIG",
            blocker.display(),
            file.display()
        )),
        None => Error::io(dir, source),
    }
}

/// The file that keeps the directory `dir` from being made: the nearest
/// path at or above it that exists, when that is no directory. `None` when
/// the nearest thing that exists is a directory, which leaves other reasons.
fn file_in_the_way(dir: &Path) -> Option<&Path> {
    let nearest = dir.ancestors().find(|path| path.exists())?;
    (!nearest.is_dir()).then_some(nearest)
}

/// The refusal of `config init` for a place that is taken.
fn already_there(file: &Path) -> Error {
    Error::Config(format!(
        "{} is there already and is not written over; move it away first, or print the example \
         with `tokendealer config example`",
        file.display()
    ))
}

/// Create `dir` and the directories above it that are missing. On Unix the
/// new ones are for their owner only, as the state directory is; directories
/// that exist are left alone.
fn create_private_dirs(dir: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Create the file `path` with `text` in it, on Unix readable and writable
/// by its owner only: a configuration may name accounts and directories that
/// are nobody else's business. A file, a link or anything else of that name
/// makes this fail with `AlreadyExists`, and nothing is written.
fn write_new_file(path: &Path, text: &str) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())
}

/// What `config check` prints: the profiles with their rules, the pots with
/// client, profiles and cost, and the settings that are not at their
/// defaults. A `paths` rule whose literal part is spelled otherwise on disk
/// than in the file, because it leads through a link or is written in
/// another letter case, is followed by what it is matched as; `rules` are
/// the rules of `config` as [`dealer::path_rules`] gives them. It never
/// prints a value of a pot's `env`: that is where a user may have put a
/// token.
fn config_report(file: &Path, config: &Config, rules: &PathRules) -> String {
    let rerouted = rules.rerouted(config, cfg!(windows));
    let profile_lines = config.profiles.iter();
    let mut lines = vec![format!("{}: ok", file.display())];
    lines.extend(section(
        "profiles",
        profile_lines
            .map(|profile| profile_line(profile, &rerouted))
            .collect(),
    ));
    lines.extend(section("pots", config.pots.iter().map(pot_line).collect()));
    lines.extend(section(
        "settings that differ from the defaults",
        changed_settings(&config.settings),
    ));
    lines
        .iter()
        .map(|line| format!("{}\n", render::printable(line)))
        .collect()
}

/// A titled list for [`config_report`], its entries indented, or the title
/// with `none` when the list is empty.
fn section(title: &str, entries: Vec<String>) -> Vec<String> {
    if entries.is_empty() {
        return vec![format!("{title}: none")];
    }
    let entries = entries.into_iter().map(|entry| format!("  {entry}"));
    std::iter::once(format!("{title}:"))
        .chain(entries)
        .collect()
}

/// A profile with its rules, as `work: remotes git.example.com/*; paths
/// ~/work/*`. A `paths` rule among `rerouted` says what it is matched as:
/// `paths /tmp/work/* (matched as /private/tmp/work/*)`.
fn profile_line(profile: &config::Profile, rerouted: &[(&str, &PathRule)]) -> String {
    let matched_as = |pattern: &String| {
        let same =
            |(name, rule): &&(&str, &PathRule)| *name == profile.name && rule.pattern == *pattern;
        match rerouted.iter().find(same) {
            Some((_, rule)) => format!("{pattern} (matched as {})", rule.matched),
            None => pattern.clone(),
        }
    };
    let paths: Vec<String> = profile.paths.iter().map(matched_as).collect();
    let rules = [("remotes", &profile.remotes), ("paths", &paths)];
    let rules: Vec<String> = rules
        .into_iter()
        .filter(|(_, globs)| !globs.is_empty())
        .map(|(kind, globs)| format!("{kind} {}", globs.join(", ")))
        .collect();
    if rules.is_empty() {
        format!(
            "{}: no rules, so only a pin or the default selects it",
            profile.name
        )
    } else {
        format!("{}: {}", profile.name, rules.join("; "))
    }
}

/// A pot with its client, its profiles and its cost, as `kiro-work: kiro,
/// profiles work, flat`, and with its longer name where the configuration
/// gives it one: `kiro-work (Kiro (Example team)): kiro, profiles work,
/// flat`.
fn pot_line(pot: &Pot) -> String {
    let cost = match pot.cost {
        Cost::Flat => "flat",
        Cost::Metered => "metered",
    };
    let label = pot
        .label
        .as_ref()
        .map_or_else(String::new, |label| format!(" ({label})"));
    format!(
        "{}{label}: {}, profiles {}, {cost}",
        pot.id,
        pot.client,
        pot.profiles.join(", ")
    )
}

/// One setting as [`config_report`] compares and shows it.
#[derive(PartialEq, Eq)]
struct Setting {
    /// Its key in the file.
    key: &'static str,
    /// Its value as text.
    value: String,
    /// Whether the value is a text of sentences, which is said to be changed
    /// and not repeated.
    long: bool,
}

/// The settings of a configuration that are not what [`Settings::default`]
/// gives, one line each: `on_mismatch = block`, and `template: changed` for
/// the texts.
fn changed_settings(settings: &Settings) -> Vec<String> {
    let defaults = setting_list(&Settings::default());
    let changed = setting_list(settings)
        .into_iter()
        .zip(defaults)
        .filter(|(set, default)| set != default);
    changed
        .map(|(set, _)| match set.long {
            true => format!("{}: changed", set.key),
            false => format!("{} = {}", set.key, set.value),
        })
        .collect()
}

/// Every setting in the order of the example configuration. Two lists made
/// by this function line up key by key, which is how a configuration is
/// compared with the defaults.
fn setting_list(settings: &Settings) -> Vec<Setting> {
    let short = |key, value: String| Setting {
        key,
        value,
        long: false,
    };
    let long = |key, value: &String| Setting {
        key,
        value: value.clone(),
        long: true,
    };
    let texts = &settings.texts;
    let default_profile = settings.default_profile.as_deref().unwrap_or("none");
    vec![
        short(
            "unknown_profile",
            unknown_name(settings.unknown_profile).to_string(),
        ),
        short("default_profile", default_profile.to_string()),
        short(
            "on_mismatch",
            mismatch_name(settings.on_mismatch).to_string(),
        ),
        short("brief", settings.brief.to_string()),
        short("warn_at", format!("{:?}", settings.warn_at)),
        short("run_timeout_secs", settings.run_timeout_secs.to_string()),
        short("max_mode", exec::mode_name(settings.max_mode).to_string()),
        short("run_metered", settings.run_metered.to_string()),
        short("env_clear", settings.env_clear.join(", ")),
        long("template", &settings.template),
        long("texts.ask", &texts.ask),
        long("texts.block", &texts.block),
        long("texts.block_notice", &texts.block_notice),
        long("texts.mismatch", &texts.mismatch),
        long("texts.unknown_pot", &texts.unknown_pot),
        long("texts.threshold", &texts.threshold),
        long("texts.handover", &texts.handover),
        long("texts.access_read", &texts.access_read),
        long("texts.access_write", &texts.access_write),
        long("texts.access_full", &texts.access_full),
    ]
}

/// `unknown_profile` as the configuration spells it.
fn unknown_name(setting: UnknownProfile) -> &'static str {
    match setting {
        UnknownProfile::Ask => "ask",
        UnknownProfile::Block => "block",
        UnknownProfile::Ignore => "ignore",
    }
}

/// `on_mismatch` as the configuration spells it.
fn mismatch_name(setting: OnMismatch) -> &'static str {
    match setting {
        OnMismatch::Warn => "warn",
        OnMismatch::Block => "block",
        OnMismatch::Ignore => "ignore",
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::quota::Window;

    /// The instant the tests call "now"; any value far from zero will do.
    const NOW: Unix = 1_800_000_000;

    /// The path the program has on the invented machine.
    const EXE: &str = "/opt/example/bin/tokendealer";

    /// A configuration as a user would write it: two profiles, a Kiro pot
    /// for work and a Claude Code pot for private.
    const CONFIG: &str = r#"
version = 1

[[profile]]
name = "work"
paths = ["~/work/*"]

[[profile]]
name = "private"
paths = ["~/src/*"]

[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
"#;

    /// An invented machine: a home directory, a state directory and a
    /// configuration file in a tempdir, and an environment of its own.
    struct Rig {
        /// Keeps the tempdir until the test is over.
        dir: TempDir,
        /// The variables a command sees.
        env: BTreeMap<String, String>,
    }

    impl Rig {
        /// A machine with this text as its configuration file, or without
        /// one.
        fn new(config: Option<&str>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(dir.path().join("home")).unwrap();
            if let Some(text) = config {
                fs::write(dir.path().join("config.toml"), text).unwrap();
            }
            Self {
                dir,
                env: BTreeMap::new(),
            }
        }

        /// A machine with the [`CONFIG`].
        fn configured() -> Self {
            Self::new(Some(CONFIG))
        }

        /// A directory below the home directory, created if need be.
        fn dir(&self, below_home: &str) -> PathBuf {
            let dir = self.dir.path().join("home").join(below_home);
            fs::create_dir_all(&dir).unwrap();
            dir
        }

        /// Run `act` as a command started in `cwd` would run.
        fn scene<R>(&self, cwd: &Path, act: impl FnOnce(&Scene) -> R) -> R {
            let env = |name: &str| self.env.get(name).cloned();
            let scene = Scene {
                env: &env,
                dirs: Dirs {
                    home: self.dir.path().join("home"),
                    config_file: self.dir.path().join("config.toml"),
                    state_dir: self.dir.path().join("state"),
                },
                cwd: cwd.to_path_buf(),
                program: Program {
                    path: PathBuf::from(EXE),
                    word: NAME.to_string(),
                },
                clients: clients::client,
                now: NOW,
            };
            act(&scene)
        }

        /// Run `act` in the world a command of the user gets in `cwd`.
        fn world<R>(&self, cwd: &Path, act: impl FnOnce(&World) -> R) -> R {
            self.scene(cwd, |scene| {
                let config = Config::load(&scene.dirs.config_file).unwrap();
                scene
                    .with_world(&config, None, Caller::Person, |world| Ok(act(world)))
                    .unwrap()
            })
        }
    }

    /// Put a client named `name` into `dir` that the search on `PATH` finds
    /// on this system.
    fn installed(dir: &Path, name: &str) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = dir.join(name);
            fs::write(&file, "#!/bin/sh\nexit 0\n").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(windows)]
        fs::write(dir.join(format!("{name}.cmd")), "@exit /b 0\r\n").unwrap();
    }

    /// A command line as the operating system hands it over.
    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    /// The JSON of a Claude Code hook for `event` in `cwd`.
    fn claude_payload(event: &str, cwd: &Path) -> String {
        json!({
            "session_id": "example-session-1",
            "hook_event_name": event,
            "cwd": cwd.to_string_lossy(),
        })
        .to_string()
    }

    /// A reading of `pot` with one window that has used `used`.
    fn reading(pot: &str, used: f64) -> Reading {
        Reading {
            pot: pot.to_string(),
            observed_at: NOW,
            source: "example-logs".to_string(),
            estimate: false,
            windows: vec![Window {
                name: "month".to_string(),
                used,
                resets_at: Some(NOW + 86_400),
                length_secs: Some(30 * 86_400),
                detail: None,
            }],
            note: None,
        }
    }

    #[test]
    fn the_first_argument_alone_decides_whether_a_command_is_guarded() {
        assert!(is_guarded(&args(&["tokendealer", "hook"])));
        assert!(is_guarded(&args(&[
            "tokendealer",
            "statusline",
            "--example"
        ])));
        assert!(!is_guarded(&args(&["tokendealer", "status", "hook"])));
        assert!(!is_guarded(&args(&["tokendealer", "--help", "hook"])));
        assert!(!is_guarded(&args(&["tokendealer"])));
    }

    /// Two paths are one file when they are spelled the same.
    fn same_text(one: &Path, other: &Path) -> bool {
        one == other
    }

    /// No two paths are one file.
    fn never_same(_: &Path, _: &Path) -> bool {
        false
    }

    #[test]
    fn a_program_that_path_finds_is_named_by_its_bare_word_and_installed_by_the_path_entry() {
        let link = PathBuf::from("/home/example-user/.local/bin/tokendealer");
        let real = PathBuf::from("/opt/example/versions/2/tokendealer");
        let always = |_: &Path, _: &Path| true;
        let program = program_from(Some(real), Some(link.clone()), &always, false);
        let expected = Program {
            path: link,
            word: "tokendealer".to_string(),
        };
        assert_eq!(program, expected);
    }

    #[test]
    fn another_file_of_our_name_on_path_is_not_this_program() {
        let other = PathBuf::from("/usr/local/bin/tokendealer");
        let program = program_from(Some(PathBuf::from(EXE)), Some(other), &never_same, false);
        let expected = Program {
            path: PathBuf::from(EXE),
            word: EXE.to_string(),
        };
        assert_eq!(program, expected);
    }

    #[test]
    fn a_program_that_is_not_on_path_is_named_by_its_path() {
        let program = program_from(Some(PathBuf::from(EXE)), None, &same_text, false);
        assert_eq!(program.word, EXE);
    }

    #[test]
    fn a_program_path_a_shell_would_act_on_is_named_as_the_shown_word_of_the_platform() {
        let text = "/home/Example User/it's $(example)/tokendealer";
        let exe = PathBuf::from(text);
        for windows in [false, true] {
            let program = program_from(Some(exe.clone()), None, &same_text, windows);
            assert_eq!(program.word, install::shown_word(text, windows));
            assert_eq!(program.path, exe);
        }
    }

    #[test]
    fn a_program_path_with_a_command_substitution_is_named_in_single_quotes() {
        let exe = PathBuf::from("/srv/$(example)/tokendealer");
        let program = program_from(Some(exe), None, &same_text, false);
        assert_eq!(program.word, "'/srv/$(example)/tokendealer'");
    }

    #[test]
    fn a_process_that_cannot_tell_where_it_was_started_from_goes_by_its_name() {
        let program = program_from(None, None, &same_text, false);
        let expected = Program {
            path: PathBuf::from("tokendealer"),
            word: "tokendealer".to_string(),
        };
        assert_eq!(program, expected);
    }

    #[test]
    fn a_path_that_does_not_exist_is_the_same_file_as_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        assert!(!same_file(&missing, &missing));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_and_the_file_it_leads_to_are_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let (real, link) = (dir.path().join("real"), dir.path().join("link"));
        fs::write(&real, "").unwrap();
        fs::write(dir.path().join("other"), "").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(same_file(&link, &real));
        assert!(!same_file(&link, &dir.path().join("other")));
    }

    #[test]
    fn an_error_is_printed_as_the_program_name_and_the_message_with_its_exit_code() {
        let output = Output::failure(&Error::Policy("no profile".to_string()));
        let expected = Output {
            stdout: String::new(),
            stderr: "tokendealer: refused: no profile\n".to_string(),
            code: 3,
        };
        assert_eq!(output, expected);
    }

    #[test]
    fn a_mistake_on_the_command_line_ends_with_exit_code_2_on_standard_error() {
        let output = command(&args(&["tokendealer", "example-command"]));
        assert_eq!((output.code, output.stdout.as_str()), (2, ""));
        assert!(
            output.stderr.starts_with("tokendealer: error: "),
            "{output:?}"
        );
    }

    #[test]
    fn help_goes_to_standard_output_and_is_a_success() {
        let output = command(&args(&["tokendealer", "--help"]));
        assert_eq!((output.code, output.stderr.as_str()), (0, ""));
        assert!(
            output.stdout.contains("Usage: tokendealer <COMMAND>"),
            "{output:?}"
        );
    }

    #[test]
    fn the_example_configuration_is_printed_as_it_is() {
        let output = command(&args(&["tokendealer", "config", "example"]));
        assert_eq!(output, Output::text(config::EXAMPLE.to_string()));
    }

    #[test]
    fn the_line_about_a_fault_is_one_line_whatever_the_message_holds() {
        let error = Error::Usage("first\nsecond\u{1b}[31m\ttab".to_string());
        assert_eq!(fault_line(&error), "tokendealer: first second [31m tab\n");
    }

    #[test]
    fn a_chained_command_can_get_all_of_the_time_it_is_said_to_have() {
        assert_eq!(
            chain_limit(Duration::ZERO, HOOK_DEADLINE_MS),
            Duration::from_millis(CHAIN_TIMEOUT_MS)
        );
    }

    #[test]
    fn a_longer_deadline_gives_a_chained_command_longer_and_keeps_the_reserve() {
        let limit = chain_limit(Duration::ZERO, 10_000);
        assert_eq!(limit, Duration::from_millis(10_000 - CHAIN_RESERVE_MS));
    }

    #[test]
    fn without_the_test_variable_the_deadline_is_the_promised_one() {
        assert_eq!(deadline_from(None), HOOK_DEADLINE_MS);
        for no_number in ["", "soon", "-1"] {
            assert_eq!(deadline_from(Some(no_number)), HOOK_DEADLINE_MS);
        }
    }

    #[test]
    fn the_test_variable_can_only_lengthen_the_deadline_and_only_in_a_debug_build() {
        assert_eq!(deadline_from(Some("10")), HOOK_DEADLINE_MS);
        let expected = if cfg!(debug_assertions) {
            30_000
        } else {
            HOOK_DEADLINE_MS
        };
        assert_eq!(deadline_from(Some("30000")), expected);
    }

    #[test]
    fn at_the_deadline_the_watchdog_waits_for_an_answer_that_is_being_written() {
        let emitted = Mutex::new(false);
        let writing = Duration::from_millis(300);
        let (taken, waited) = (mpsc::channel(), Instant::now());
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut guard = emitted.lock().unwrap();
                taken.0.send(()).unwrap();
                thread::sleep(writing);
                *guard = true;
            });
            taken.1.recv().unwrap();
            let found = at_deadline(&emitted, Duration::from_secs(30));
            assert!(matches!(found, AtDeadline::Written), "{found:?}");
        });
        assert!(waited.elapsed() >= writing);
    }

    #[test]
    fn at_the_deadline_the_watchdog_keeps_an_answer_from_being_started() {
        let emitted = Mutex::new(false);
        let found = at_deadline(&emitted, Duration::from_secs(30));
        assert!(matches!(found, AtDeadline::Unwritten(_)), "{found:?}");
        assert!(emitted.try_lock().is_err());
    }

    #[test]
    fn at_the_deadline_the_watchdog_waits_no_longer_than_its_patience() {
        let emitted = Mutex::new(false);
        let _writing = emitted.lock().unwrap();
        let found = at_deadline(&emitted, Duration::from_millis(50));
        assert!(matches!(found, AtDeadline::Stuck), "{found:?}");
    }

    #[test]
    fn the_time_of_a_chained_command_ends_a_reserve_before_the_deadline() {
        assert_eq!(CHAIN_TIMEOUT_MS + CHAIN_RESERVE_MS, HOOK_DEADLINE_MS);
    }

    #[test]
    fn a_chained_command_gets_what_the_deadline_leaves_after_the_reserve() {
        let usable = HOOK_DEADLINE_MS - CHAIN_RESERVE_MS;
        for elapsed in [0, 1, 250, usable - 1] {
            let expected = usable - elapsed;
            assert_eq!(
                chain_limit(Duration::from_millis(elapsed), HOOK_DEADLINE_MS),
                Duration::from_millis(expected),
                "{elapsed}"
            );
        }
    }

    #[test]
    fn a_chained_command_gets_no_time_once_the_reserve_is_reached() {
        let usable = HOOK_DEADLINE_MS - CHAIN_RESERVE_MS;
        for elapsed in [usable, usable + 1, HOOK_DEADLINE_MS * 10] {
            assert_eq!(
                chain_limit(Duration::from_millis(elapsed), HOOK_DEADLINE_MS),
                Duration::ZERO
            );
        }
    }

    #[test]
    fn our_segment_is_joined_onto_the_last_line_of_the_chained_output() {
        assert_eq!(
            joined(Some("first\nsecond\n"), Some("private")),
            "first\nsecond | private\n"
        );
    }

    #[test]
    fn a_status_line_of_one_part_is_that_part() {
        assert_eq!(joined(Some("chained\n\n"), None), "chained\n");
        assert_eq!(joined(None, Some("private")), "private\n");
        assert_eq!(joined(Some("  \n"), Some("private")), "private\n");
    }

    #[test]
    fn a_status_line_of_no_part_is_nothing_at_all() {
        assert_eq!(joined(None, None), "");
        assert_eq!(joined(Some("\n"), None), "");
    }

    /// An input that must not be asked: the task is in the arguments.
    fn unread() -> Result<String> {
        Err(Error::Client("standard input was read".to_string()))
    }

    #[test]
    fn the_task_is_the_arguments_joined_with_spaces() {
        let words = ["Summarise".to_string(), "the README.".to_string()];
        assert_eq!(task_text(&words, unread).unwrap(), "Summarise the README.");
    }

    #[test]
    fn without_arguments_the_task_is_read_from_the_input() {
        let input = || Ok("Summarise the README.\n".to_string());
        assert_eq!(task_text(&[], input).unwrap(), "Summarise the README.\n");
    }

    #[test]
    fn a_task_on_standard_input_is_read_up_to_its_bound() {
        let task = bounded_task("Summarise the README.".as_bytes(), 21).unwrap();
        assert_eq!(task, "Summarise the README.");
        let error = bounded_task("Summarise the README.".as_bytes(), 20).unwrap_err();
        assert!(matches!(error, Error::Usage(_)), "{error:?}");
        assert!(
            error.to_string().contains("longer than 20 bytes"),
            "{error}"
        );
        let big = vec![b'a'; 1024 * 1024 + 1];
        let error = bounded_task(&big[..], 1024 * 1024).unwrap_err();
        assert!(error.to_string().contains("longer than 1 MiB"), "{error}");
        assert!(bounded_task(&big[..1024 * 1024], 1024 * 1024).is_ok());
    }

    #[test]
    fn a_task_that_is_not_utf8_is_refused_as_unreadable() {
        let error = bounded_task(&b"\xff\xfe"[..], 20).unwrap_err();
        assert!(matches!(error, Error::Client(_)), "{error:?}");
    }

    #[test]
    fn a_task_of_white_space_is_a_usage_error() {
        let blank = [" ".to_string(), "\t".to_string()];
        for result in [
            task_text(&blank, unread),
            task_text(&[], || Ok("\n".to_string())),
        ] {
            assert_eq!(result.unwrap_err().exit_code(), 2);
        }
    }

    /// A plan for the file `hooks.json` that turns `before` into `content`.
    fn file_plan(before: Option<&str>, content: &str, backup: bool) -> FilePlan {
        FilePlan {
            path: PathBuf::from("/home/example-user/.example/hooks.json"),
            content: content.to_string(),
            what: "example hooks".to_string(),
            before: before.map(str::to_string),
            backup,
        }
    }

    #[test]
    fn a_plan_changes_something_unless_the_file_is_as_planned_or_absent_as_planned() {
        assert!(changes(&file_plan(None, "new\n", false)));
        assert!(changes(&file_plan(Some("old\n"), "new\n", true)));
        assert!(changes(&file_plan(Some("old\n"), "", false)));
        assert!(!changes(&file_plan(Some("same\n"), "same\n", true)));
        assert!(!changes(&file_plan(None, "", false)));
    }

    /// The line `install --apply` prints for a plan that ended in `changed`
    /// with this backup.
    fn outcome_of(plan: &FilePlan, changed: bool, backup: Option<&str>) -> String {
        let outcome = Outcome {
            path: plan.path.clone(),
            changed,
            backup: backup.map(PathBuf::from),
        };
        outcome_line(plan, &outcome)
    }

    #[test]
    fn the_line_about_an_applied_file_says_what_happened_and_where_the_backup_is() {
        let path = "/home/example-user/.example/hooks.json";
        let backup = "/home/example-user/.example/hooks.json.tokendealer-backup-1800000000";
        let written = file_plan(Some("old\n"), "new\n", true);
        let lines = [
            outcome_of(&written, true, Some(backup)),
            outcome_of(&file_plan(None, "new\n", false), true, None),
            outcome_of(&file_plan(Some("old\n"), "", false), true, None),
            outcome_of(&written, false, None),
        ];
        let expected = [
            format!("{path}: written, backup at {backup}\n"),
            format!("{path}: written\n"),
            format!("{path}: removed\n"),
            format!("{path}: unchanged\n"),
        ];
        assert_eq!(lines, expected);
    }

    #[test]
    fn a_configuration_at_its_defaults_lists_no_setting() {
        let config = Config::parse(CONFIG).unwrap();
        assert_eq!(changed_settings(&config.settings), Vec::<String>::new());
    }

    #[test]
    fn every_setting_that_differs_from_its_default_is_listed_with_its_value() {
        let text = "version = 1\n[settings]\nunknown_profile = \"block\"\n\
                    on_mismatch = \"ignore\"\nbrief = false\nwarn_at = [50]\n\
                    run_timeout_secs = 60\nmax_mode = \"full\"\nrun_metered = true\n\
                    env_clear = [\"EXAMPLE_*\"]\ndefault_profile = \"work\"\n\
                    [[profile]]\nname = \"work\"\n";
        let config = Config::parse(text).unwrap();
        let expected = [
            "unknown_profile = block",
            "default_profile = work",
            "on_mismatch = ignore",
            "brief = false",
            "warn_at = [50]",
            "run_timeout_secs = 60",
            "max_mode = full",
            "run_metered = true",
            "env_clear = EXAMPLE_*",
        ];
        assert_eq!(changed_settings(&config.settings), expected);
    }

    /// The home directory of the invented user, for rules read on text.
    const HOME: &str = "/home/example-user";

    /// The rules of `config` on a machine where `/home` is a link to
    /// `/var/home`.
    fn rules_behind_a_link(config: &Config) -> PathRules {
        // Worked out on the text, so that the answer is a Unix path on every
        // system the test runs on.
        let resolve = |path: &Path| {
            let text = path.to_string_lossy();
            match text.strip_prefix("/home/") {
                Some(below) => PathBuf::from(format!("/var/home/{below}")),
                None => path.to_path_buf(),
            }
        };
        PathRules::new(config, Path::new(HOME), false, &resolve, &|_| false)
    }

    /// What `config check` reports for `config` on a machine where every
    /// rule is spelled on disk as it is written.
    fn report_of(config: &Config) -> String {
        let as_written = &Path::to_path_buf;
        let rules = PathRules::new(config, Path::new(HOME), false, as_written, &|_| false);
        let file = Path::new("/home/example-user/config.toml");
        config_report(file, config, &rules)
    }

    #[test]
    fn a_paths_rule_that_is_spelled_otherwise_on_disk_says_what_it_is_matched_as() {
        let config = Config::parse(CONFIG).unwrap();
        let rules = rules_behind_a_link(&config);
        let rerouted = rules.rerouted(&config, false);
        let line = profile_line(&config.profiles[0], &rerouted);
        let expected = "work: paths ~/work/* (matched as /var/home/example-user/work/*)";
        assert_eq!(line, expected);
    }

    #[test]
    fn a_paths_rule_that_is_spelled_on_disk_as_written_is_shown_alone() {
        let config = Config::parse(CONFIG).unwrap();
        assert!(report_of(&config).contains("  work: paths ~/work/*\n"));
    }

    #[test]
    fn a_pot_with_a_label_is_listed_with_it() {
        let text = CONFIG.replace(
            "id = \"kiro-work\"",
            "id = \"kiro-work\"\nlabel = \"Kiro (Example team)\"",
        );
        let config = Config::parse(&text).unwrap();
        assert_eq!(
            pot_line(&config.pots[0]),
            "kiro-work (Kiro (Example team)): kiro, profiles work, flat"
        );
    }

    #[test]
    fn a_pot_without_a_label_is_listed_by_its_id_alone() {
        let config = Config::parse(CONFIG).unwrap();
        assert_eq!(
            pot_line(&config.pots[0]),
            "kiro-work: kiro, profiles work, flat"
        );
    }

    /// Where things are on a machine whose configuration file is expected
    /// below `root`, in a directory that is not there yet.
    fn dirs_below(root: &Path) -> Dirs {
        Dirs {
            home: root.join("home"),
            config_file: root.join("config").join("tokendealer").join("config.toml"),
            state_dir: root.join("state"),
        }
    }

    #[test]
    fn config_init_writes_the_example_and_creates_the_directory_for_it() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs_below(root.path());
        config_init(&dirs, NAME).unwrap();
        assert_eq!(
            fs::read_to_string(&dirs.config_file).unwrap(),
            config::EXAMPLE
        );
    }

    #[cfg(unix)]
    #[test]
    fn config_init_makes_the_file_and_its_new_directories_private() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs_below(root.path());
        config_init(&dirs, NAME).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dirs.config_file), 0o600);
        let dir = dirs.config_file.parent().unwrap();
        assert_eq!(mode(dir), 0o700);
        assert_eq!(mode(dir.parent().unwrap()), 0o700);
    }

    #[test]
    fn config_init_says_where_the_file_is_and_what_to_run_next() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs_below(root.path());
        let expected = format!(
            "{}: written; edit it, then run: tokendealer config check\n",
            dirs.config_file.display()
        );
        assert_eq!(config_init(&dirs, NAME).unwrap(), Output::text(expected));
    }

    #[test]
    fn config_init_refuses_to_write_over_a_file_that_is_there() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs_below(root.path());
        fs::create_dir_all(dirs.config_file.parent().unwrap()).unwrap();
        fs::write(&dirs.config_file, "version = 1\n").unwrap();
        let error = config_init(&dirs, NAME).unwrap_err();
        assert_eq!(error.exit_code(), 4);
        assert!(error.to_string().contains("is there already"), "{error}");
        assert_eq!(
            fs::read_to_string(&dirs.config_file).unwrap(),
            "version = 1\n"
        );
    }

    #[test]
    fn config_init_below_a_file_says_which_file_is_in_the_way() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs_below(root.path());
        // A file where the directory of the configuration should be made.
        let blocker = root.path().join("config");
        fs::write(&blocker, "").unwrap();
        let error = config_init(&dirs, NAME).unwrap_err();
        let expected = format!(
            "configuration: {} is a file, so no directory can be made there for {}; move the \
             file away, or name another place for the configuration in TOKENDEALER_CONFIG",
            blocker.display(),
            dirs.config_file.display()
        );
        assert_eq!(error.to_string(), expected);
    }

    #[test]
    fn config_init_below_a_file_writes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs_below(root.path());
        let blocker = root.path().join("config");
        fs::write(&blocker, "kept").unwrap();
        assert!(config_init(&dirs, NAME).is_err());
        assert_eq!(fs::read_to_string(&blocker).unwrap(), "kept");
    }

    #[test]
    fn a_path_without_a_file_on_its_way_has_nothing_in_the_way() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("config").join("tokendealer");
        assert_eq!(file_in_the_way(&dir), None);
    }

    #[test]
    fn what_config_init_writes_is_a_configuration_config_check_accepts() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs_below(root.path());
        config_init(&dirs, NAME).unwrap();
        assert_eq!(config_check(&dirs).unwrap().code, 0);
    }

    #[test]
    fn config_init_creates_no_state_directory() {
        let root = tempfile::tempdir().unwrap();
        let dirs = dirs_below(root.path());
        config_init(&dirs, NAME).unwrap();
        assert!(!dirs.state_dir.exists());
    }

    #[test]
    fn a_timeout_of_zero_seconds_is_a_usage_error() {
        let line = args(&["tokendealer", "run", "--timeout", "0", "--", "Example"]);
        let output = command(&line);
        assert_eq!((output.code, output.stdout.as_str()), (2, ""), "{output:?}");
        assert!(
            output.stderr.contains("give it at least 1 second"),
            "{output:?}"
        );
    }

    #[test]
    fn a_timeout_that_is_no_number_is_a_usage_error() {
        let line = args(&["tokendealer", "run", "--timeout", "soon", "--", "Example"]);
        assert_eq!(command(&line).code, 2);
    }

    #[test]
    fn a_model_without_a_pot_is_a_usage_error() {
        let line = args(&["tokendealer", "run", "--model", "auto", "--", "Example"]);
        let refused = command(&line);
        assert_eq!(refused.code, 2);
        assert!(refused.stderr.contains("--pot"), "{}", refused.stderr);
    }

    #[test]
    fn a_timeout_of_one_second_is_taken() {
        let line = args(&["tokendealer", "run", "--timeout", "1", "--", "Example"]);
        let parsed = Cli::try_parse_from(line).unwrap();
        let timeout = match parsed.command {
            Command::Run(run) => run.timeout,
            _ => None,
        };
        assert_eq!(timeout, Some(1));
    }

    #[test]
    fn the_help_of_next_says_which_pot_it_prints_and_that_run_asks_more() {
        let line = args(&["tokendealer", "next", "--help"]);
        let help = command(&line).stdout;
        assert!(help.contains("first usable pot of the profile"), "{help}");
        assert!(
            help.contains("not always where `run` sends a task"),
            "{help}"
        );
    }

    #[test]
    fn a_changed_text_is_named_and_never_repeated() {
        let text = "version = 1\n[settings]\ntemplate = \"Example wrapper: {task}\"\n\
                    [settings.texts]\nask = \"Example question: {profiles}\"\n";
        let config = Config::parse(text).unwrap();
        let report = report_of(&config);
        assert!(
            report.ends_with("  template: changed\n  texts.ask: changed\n"),
            "{report}"
        );
        assert!(!report.contains("Example wrapper") && !report.contains("Example question"));
    }

    #[test]
    fn a_configuration_without_profiles_and_pots_says_none() {
        let config = Config::parse("version = 1\n").unwrap();
        let report = report_of(&config);
        let expected = "/home/example-user/config.toml: ok\nprofiles: none\npots: none\n\
                        settings that differ from the defaults: none\n";
        assert_eq!(report, expected);
    }

    #[test]
    fn a_profile_without_rules_is_said_to_need_a_pin_or_the_default() {
        let config = Config::parse("version = 1\n[[profile]]\nname = \"work\"\n").unwrap();
        let line = profile_line(&config.profiles[0], &[]);
        assert_eq!(
            line,
            "work: no rules, so only a pin or the default selects it"
        );
    }

    #[test]
    fn a_missing_configuration_file_is_told_from_one_that_does_not_parse() {
        let missing = Rig::new(None);
        let broken = Rig::new(Some("version = "));
        let kind = |rig: &Rig| match configuration(&rig.dir.path().join("config.toml")) {
            Configuration::Loaded(_) => "loaded",
            Configuration::Missing => "missing",
            Configuration::Broken => "broken",
        };
        let kinds = [kind(&missing), kind(&broken), kind(&Rig::configured())];
        assert_eq!(kinds, ["missing", "broken", "loaded"]);
    }

    #[test]
    fn a_directory_in_place_of_the_configuration_file_counts_as_broken() {
        let rig = Rig::new(None);
        let file = rig.dir.path().join("config.toml");
        fs::create_dir(&file).unwrap();
        assert!(matches!(configuration(&file), Configuration::Broken));
    }

    /// What a Claude Code hook answers on `rig` for `event` in `cwd`.
    fn claude_hook(rig: &Rig, event: &str, cwd: &Path) -> Output {
        let payload = claude_payload(event, cwd);
        rig.scene(cwd, |scene| {
            hook(scene, ClientKind::ClaudeCode, None, &payload)
        })
        .unwrap()
    }

    #[test]
    fn a_hook_answers_nothing_while_there_is_no_configuration_file() {
        let rig = Rig::new(None);
        let cwd = rig.dir("elsewhere");
        assert_eq!(claude_hook(&rig, "SessionStart", &cwd), Output::default());
        // Not even the state directory is created for it.
        assert!(!rig.dir.path().join("state").exists());
    }

    #[test]
    fn a_session_start_is_told_once_that_the_configuration_cannot_be_read() {
        let rig = Rig::new(Some("version = "));
        let cwd = rig.dir("elsewhere");
        let answer: serde_json::Value =
            serde_json::from_str(&claude_hook(&rig, "SessionStart", &cwd).stdout).unwrap();
        let expected = "[tokendealer] The configuration cannot be read, so no profile rules are \
                        applied. Run: tokendealer config check";
        assert_eq!(
            answer["hookSpecificOutput"]["additionalContext"],
            json!(expected)
        );
        assert_eq!(
            claude_hook(&rig, "UserPromptSubmit", &cwd),
            Output::default()
        );
    }

    #[test]
    fn a_handed_over_task_hears_nothing_about_a_broken_configuration() {
        let mut rig = Rig::new(Some("version = "));
        rig.env
            .insert(dealer::DEPTH_ENV.to_string(), "1".to_string());
        let cwd = rig.dir("elsewhere");
        assert_eq!(claude_hook(&rig, "SessionStart", &cwd), Output::default());
    }

    #[test]
    fn a_hook_passes_the_exit_code_of_the_adapter_on() {
        let config = CONFIG.replace(
            "version = 1",
            "version = 1\nsettings.unknown_profile = \"block\"",
        );
        let rig = Rig::new(Some(&config));
        let cwd = rig.dir("elsewhere");
        let payload = json!({ "hook_event_name": "PreToolUse", "cwd": cwd.to_string_lossy() });
        let answer = rig
            .scene(&cwd, |scene| {
                hook(scene, ClientKind::Kiro, None, &payload.to_string())
            })
            .unwrap();
        assert_eq!((answer.code, answer.stdout.as_str()), (2, ""));
        assert!(
            answer.stderr.starts_with("tokendealer: no profile is set"),
            "{answer:?}"
        );
    }

    #[test]
    fn a_hook_payload_that_cannot_be_read_is_an_error_for_the_caller_to_swallow() {
        let rig = Rig::configured();
        let cwd = rig.dir("elsewhere");
        let answer = rig.scene(&cwd, |scene| {
            hook(scene, ClientKind::Copilot, None, "[1, 2]")
        });
        assert!(matches!(answer, Err(Error::Client(_))));
    }

    /// The JSON of a status line for a session in `cwd`, when it names one,
    /// whose five-hour window is `used_percent` used.
    fn status_payload(cwd: Option<&Path>, used_percent: u32) -> String {
        json!({
            "session_id": "example-session-1",
            "cwd": cwd.map(Path::to_string_lossy),
            "rate_limits": { "five_hour": { "used_percentage": used_percent } },
        })
        .to_string()
    }

    #[test]
    fn the_status_line_stores_the_reading_under_the_pot_of_the_session() {
        let rig = Rig::configured();
        let cwd = rig.dir("src/example");
        let payload = status_payload(Some(&cwd), 25);
        let stored = rig.world(&cwd, |world| {
            status_segment(world, &cwd, &payload);
            world.store.reading("claude-private").unwrap().unwrap()
        });
        assert_eq!((stored.observed_at, stored.windows[0].used), (NOW, 0.25));
        assert_eq!(stored.source, claude::SOURCE);
    }

    #[test]
    fn a_status_line_that_names_no_directory_is_judged_where_it_was_started() {
        let rig = Rig::configured();
        let cwd = rig.dir("src/example");
        let payload = status_payload(None, 25);
        let segment = rig.world(&cwd, |world| status_segment(world, &cwd, &payload));
        assert_eq!(segment, "private | claude-private 5h 75% left");
    }

    #[test]
    fn the_status_line_ranks_on_stored_readings_and_asks_no_client() {
        let rig = Rig::configured();
        let cwd = rig.dir("work/example");
        // A log the Kiro adapter would count if it were asked.
        let log = rig
            .dir(".kiro/sessions/workspace-a/sess_1")
            .join("messages.jsonl");
        fs::write(log, "").unwrap();
        let payload = status_payload(Some(&cwd), 25);
        let segment = rig.world(&cwd, |world| {
            world.store.put_reading(&reading("kiro-work", 0.5)).unwrap();
            status_segment(world, &cwd, &payload)
        });
        let expected =
            "!! work on claude-private | claude-private 5h 75% left | next kiro-work 50%";
        assert_eq!(segment, expected);
        assert!(!rig.dir.path().join("state/kiro").exists());
    }

    /// What the status line prints for a session in `below_home` on a
    /// machine whose state cannot be read: a file stands where the state
    /// directory should be, so nothing below it can be read or written.
    fn status_line_without_state(below_home: &str) -> Output {
        let rig = Rig::configured();
        fs::write(rig.dir.path().join("state"), "").unwrap();
        let cwd = rig.dir(below_home);
        rig.scene(&cwd, |scene| {
            statusline(scene, None, &status_payload(Some(&cwd), 25), Instant::now())
        })
    }

    #[test]
    fn a_state_directory_that_cannot_be_used_shows_as_no_profile_where_no_rule_answers() {
        let output = status_line_without_state("elsewhere");
        assert_eq!(output, Output::text("?\n".to_string()));
    }

    #[test]
    fn the_status_line_shows_the_profile_a_rule_gives_while_the_state_cannot_be_read() {
        let output = status_line_without_state("src/example");
        assert_eq!(output, Output::text("private\n".to_string()));
    }

    #[test]
    fn the_status_line_warns_of_a_mismatch_by_a_rule_while_the_state_cannot_be_read() {
        let output = status_line_without_state("work/example");
        let expected = "!! work on claude-private | next kiro-work\n";
        assert_eq!(output, Output::text(expected.to_string()));
    }

    #[test]
    fn a_command_that_no_session_started_marks_no_pot_and_no_mismatch() {
        let rig = Rig::configured();
        let cwd = rig.dir("work/example");
        let table = rig.world(&cwd, |world| status(world, &cwd, false, None, false));
        let expected = "profile: work (directory matches ~/work/*)\n\
                        #  pot        client  left  resets  note\n\
                        1  kiro-work  kiro    -     -       nothing known yet\n";
        assert_eq!(table.unwrap().stdout, expected);
    }

    #[test]
    fn status_marks_a_calling_session_on_a_pot_outside_its_profile() {
        let mut rig = Rig::configured();
        let session = "CLAUDE_CODE_SESSION_ID".to_string();
        rig.env.insert(session, "example-session-1".to_string());
        let cwd = rig.dir("work/example");
        let answer = rig.world(&cwd, |world| status(world, &cwd, true, None, true));
        let answer: serde_json::Value = serde_json::from_str(&answer.unwrap().stdout).unwrap();
        assert_eq!(
            (&answer["own_pot"], &answer["mismatch"]),
            (&json!("claude-private"), &json!(true))
        );
    }

    #[test]
    fn status_for_the_profile_that_applies_anyway_keeps_its_real_reason() {
        let rig = Rig::configured();
        let cwd = rig.dir("work/example");
        let table = rig.world(&cwd, |world| {
            status(world, &cwd, false, Some("work"), false)
        });
        let table = table.unwrap().stdout;
        assert!(
            table.starts_with("profile: work (directory matches ~/work/*)\n"),
            "{table}"
        );
    }

    #[test]
    fn status_as_json_names_another_profile_with_the_reason_that_it_was_named() {
        let rig = Rig::configured();
        let cwd = rig.dir("work/example");
        let answer = rig.world(&cwd, |world| {
            status(world, &cwd, true, Some("private"), false)
        });
        let answer: serde_json::Value = serde_json::from_str(&answer.unwrap().stdout).unwrap();
        let expected = json!({ "name": "private", "because": NAMED_BECAUSE });
        assert_eq!(answer["profile"], expected);
        assert_eq!(answer["pots"][0]["id"], json!("claude-private"));
    }

    #[test]
    fn next_for_a_profile_without_pots_says_that_it_has_none() {
        let config = format!("{CONFIG}\n[[profile]]\nname = \"example\"\n");
        let rig = Rig::new(Some(&config));
        let cwd = rig.dir("elsewhere");
        let refused = rig.world(&cwd, |world| next(world, &cwd, Some("example")));
        let expected = "refused: the profile example has no pots; give it one in the configuration";
        assert_eq!(refused.unwrap_err().to_string(), expected);
    }

    #[test]
    fn next_without_a_profile_names_the_command_that_pins_one() {
        let rig = Rig::configured();
        let cwd = rig.dir("elsewhere");
        let refused = rig
            .world(&cwd, |world| next(world, &cwd, None))
            .unwrap_err();
        assert_eq!(refused.exit_code(), 3);
        assert!(
            refused
                .to_string()
                .ends_with("tokendealer profile set <name>"),
            "{refused}"
        );
    }

    #[test]
    fn profile_show_for_a_named_directory_leaves_the_pin_of_the_session_out() {
        let mut rig = Rig::configured();
        let session = "CLAUDE_CODE_SESSION_ID".to_string();
        rig.env.insert(session, "example-session-1".to_string());
        let (cwd, other) = (rig.dir("elsewhere"), rig.dir("other"));
        let shown = rig.world(&cwd, |world| {
            pin_session(
                world,
                ClientKind::ClaudeCode,
                "example-session-1",
                "private",
            )
            .unwrap();
            let here = profile_show(world, &cwd, None).unwrap().stdout;
            let there = profile_show(world, &cwd, Some(&other)).unwrap().stdout;
            (here, there)
        });
        assert_eq!(shown.0, "private (pinned to this session)\n");
        assert!(shown.1.starts_with("none (no rule matches"), "{}", shown.1);
    }

    #[test]
    fn refresh_says_so_when_a_client_printed_no_usage() {
        let rig = Rig::configured();
        let cwd = rig.dir("elsewhere");
        let line = rig.world(&cwd, |world| refreshed_line(world, "kiro-work", None));
        assert_eq!(
            line,
            "kiro-work: the client kiro (kiro-cli) printed no usage"
        );
    }

    /// The [`CONFIG`] with its Kiro pot turned into a Copilot pot, whose
    /// client has no command that prints usage.
    fn copilot_config() -> String {
        let config = CONFIG.replace("client = \"kiro\"", "client = \"copilot\"");
        config.replace(
            "profiles = [\"work\"]",
            "profiles = [\"work\"]\nrequire = [{ file = \"~/.copilot/config.json\" }]",
        )
    }

    #[test]
    fn refresh_of_a_named_pot_whose_client_prints_no_usage_names_the_pot_and_the_client() {
        let rig = Rig::new(Some(&copilot_config()));
        let cwd = rig.dir("elsewhere");
        let named = ["kiro-work".to_string()];
        let output = rig.world(&cwd, |world| refresh(world, &named)).unwrap();
        let expected = "kiro-work: the client copilot has no command that prints its usage\n";
        assert_eq!(output, Output::text(expected.to_string()));
    }

    #[test]
    fn refresh_shows_a_pot_on_its_new_reading() {
        let rig = Rig::configured();
        let cwd = rig.dir("elsewhere");
        let new = Some(reading("kiro-work", 0.25));
        let line = rig.world(&cwd, |world| refreshed_line(world, "kiro-work", new));
        assert_eq!(line, "kiro-work (75% left, resets in 1d)");
    }

    #[test]
    fn refresh_without_a_client_that_prints_usage_says_so() {
        let rig = Rig::new(Some(&copilot_config()));
        let cwd = rig.dir("elsewhere");
        let output = rig.world(&cwd, |world| refresh(world, &[])).unwrap();
        assert_eq!(
            output,
            Output::text("no pot has a client that prints its usage\n".to_string())
        );
    }

    #[test]
    fn a_command_a_person_started_waits_seconds_for_the_lock_and_a_hook_does_not() {
        let rig = Rig::configured();
        let cwd = rig.dir("elsewhere");
        let waits = |caller: Caller| {
            rig.scene(&cwd, |scene| {
                let config = Config::load(&scene.dirs.config_file).unwrap();
                scene
                    .with_world(&config, None, caller, |world| Ok(world.store.lock_wait()))
                    .unwrap()
            })
        };
        assert_eq!(waits(Caller::Person), store::PATIENT_LOCK_WAIT);
        assert_eq!(waits(Caller::Client), Duration::from_millis(250));
        let in_world = rig.scene(&cwd, |scene| {
            let wait = std::cell::Cell::new(Duration::ZERO);
            scene
                .in_world(|world| {
                    wait.set(world.store.lock_wait());
                    Ok(Output::default())
                })
                .unwrap();
            wait.get()
        });
        assert_eq!(in_world, store::PATIENT_LOCK_WAIT);
    }

    #[test]
    fn a_dry_run_is_returned_as_text_and_not_printed_on_the_way() {
        let mut rig = Rig::configured();
        let bin = rig.dir("bin");
        installed(&bin, "kiro-cli");
        rig.env
            .insert("PATH".to_string(), bin.to_string_lossy().into_owned());
        let cwd = rig.dir("work/example");
        let request = RunRequest {
            profile: None,
            pot: Some("kiro-work".to_string()),
            mode: RunMode::Read,
            task: "Summarise the README.".to_string(),
            cwd: cwd.clone(),
            timeout_secs: None,
            model: None,
        };
        let output = rig
            .world(&cwd, |world| hand_over(world, &request, true))
            .unwrap();
        assert!(
            output.stdout.starts_with("pot: kiro-work (profile work)\n"),
            "{output:?}"
        );
        assert!(output.stdout.ends_with('\n') && !output.stdout.contains("README"));
    }
}
