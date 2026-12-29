//! The command line as clap reads it: the subcommands and their options.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::clients::{ClientKind, RunMode};
use crate::store;

/// The parsed command line.
#[derive(Debug, Parser)]
#[command(
    name = "tokendealer",
    version,
    about = "Knows what each coding-assistant subscription has left, keeps work and private apart, and hands tasks to the official CLIs"
)]
pub(super) struct Cli {
    /// What to do.
    #[command(subcommand)]
    pub(super) command: Command,
}

/// The subcommands.
#[derive(Debug, Subcommand)]
pub(super) enum Command {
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
    /// Find the clients on this machine, ask a few questions and write the configuration
    ///
    /// Looks for each client's program on PATH, its version, its directories,
    /// whether our hooks are in them and which accounts they are signed in
    /// to, and offers profile rules from the remotes of the repositories in a
    /// directory you name. Then it asks about the profiles, one pot for each
    /// client directory and the settings that matter, shows the file, and
    /// writes it after you say so. A configuration that is there is never
    /// written over silently: you see the change, and the old file is kept
    /// as a backup. Afterwards it offers to install the hooks of each client,
    /// as `install <client> --apply` does, and ends with the summary of
    /// `doctor`.
    ///
    /// Nothing is sent anywhere. Questions need a terminal; with --yes every
    /// question takes its default and none is asked.
    Setup(SetupArgs),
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
    /// Work with offloaded tasks: their directories and the words their
    /// tasks are checked for
    Offload {
        /// What to do
        #[command(subcommand)]
        action: OffloadAction,
    },
    /// Print the status line for Claude Code; reads its JSON on standard input
    Statusline {
        /// A status line command to run first, as `install` encodes it
        /// (base64url, so that it needs no quoting in any shell)
        #[arg(long = "chain-b64")]
        chain_b64: Option<String>,
    },
}

/// What `tokendealer setup` is given on the command line.
#[derive(Debug, clap::Args)]
pub(super) struct SetupArgs {
    /// Take the default of every question and ask none, so that no terminal
    /// is needed; refuses to replace a configuration unless --force is given
    #[arg(long)]
    pub(super) yes: bool,
    /// Show the configuration that would be written and write nothing
    #[arg(long)]
    pub(super) dry_run: bool,
    /// Replace a configuration that is there without asking; the old file is
    /// kept as a backup
    #[arg(long)]
    pub(super) force: bool,
    /// The directory to read repository remotes from, for profile rules;
    /// only repositories below it are looked at. The parent of the current
    /// directory when left out
    #[arg(long, value_name = "DIR")]
    pub(super) scan: Option<PathBuf>,
}

/// What `tokendealer run` is given on the command line.
#[derive(Debug, clap::Args)]
pub(super) struct RunArgs {
    /// The profile to run under, where the directory has none
    #[arg(long)]
    pub(super) profile: Option<String>,
    /// Use this pot instead of the best one
    #[arg(long)]
    pub(super) pot: Option<String>,
    /// How much the task may do; read by default, and write with --offload
    #[arg(long, value_enum)]
    pub(super) mode: Option<RunMode>,
    /// Seconds the task may run, at least 1
    #[arg(long, value_parser = timeout_secs)]
    pub(super) timeout: Option<u64>,
    /// Show what would be started and start nothing
    #[arg(long)]
    pub(super) dry_run: bool,
    /// The model the client uses; needs --pot, and `tokendealer models`
    /// lists what each pot offers
    #[arg(long, requires = "pot")]
    pub(super) model: Option<String>,
    /// Let the task use a model the pot's budget counts as expensive
    #[arg(long, conflicts_with = "offload")]
    pub(super) allow_expensive: bool,
    /// Offload a task that holds no work data to the pot of the `[offload]`
    /// table, in an empty directory with no shell and no network tool; the
    /// answer comes back framed as untrusted
    #[arg(long, conflicts_with = "dry_run")]
    pub(super) offload: bool,
    /// State that the task holds no work data; --offload needs it
    #[arg(long, requires = "offload")]
    pub(super) data_free: bool,
    /// Keep the offload's directory for a week instead of offload.keep_hours
    #[arg(long, requires = "offload")]
    pub(super) keep: bool,
    /// The task; read from standard input when left out
    #[arg(last = true)]
    pub(super) task: Vec<String>,
}

/// Read the value of `--timeout`: whole seconds, and at least one. Zero is
/// refused here as the configuration refuses `run_timeout_secs = 0`: a task
/// needs time to run, and a client that is started only to be ended at once
/// has still drawn on its pot. The error is clap's to print, as a usage
/// error.
pub(super) fn timeout_secs(text: &str) -> Result<u64, String> {
    match text.parse::<u64>() {
        Ok(0) => Err("a task needs time to run; give it at least 1 second".to_string()),
        Ok(seconds) => Ok(seconds),
        Err(_) => Err("this is not a whole number of seconds".to_string()),
    }
}

/// What `tokendealer profile` can do.
#[derive(Debug, Subcommand)]
pub(super) enum ProfileAction {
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

/// What `tokendealer offload` can do.
#[derive(Debug, Subcommand)]
pub(super) enum OffloadAction {
    /// Remove the directories of finished offloads that are past their time
    Clean {
        /// Remove every one that is not in use, whatever its age
        #[arg(long)]
        all: bool,
    },
    /// Collect the names an offloaded task must not hold from the remotes
    /// and branches of a profile's repositories, and with --apply write them
    /// into the `[offload]` table; only counts are printed, never a name
    Markers {
        /// The directory whose repositories are read; ~/git when left out
        #[arg(long, value_name = "DIR")]
        scan: Option<PathBuf>,
        /// The profile whose remote rules select the repositories; the first
        /// of offload.from when left out
        #[arg(long)]
        profile: Option<String>,
        /// Write what was found into the configuration file; the old file is
        /// kept as a backup
        #[arg(long)]
        apply: bool,
    },
}

/// What `tokendealer config` can do.
#[derive(Debug, Subcommand)]
pub(super) enum ConfigAction {
    /// Print where the configuration file is expected
    Path,
    /// Print a commented example configuration
    Example,
    /// Write the example configuration where `config path` says, unless a file is there
    Init {
        /// Write a commented project file, `.tokendealer.toml`, into the current directory instead
        #[arg(long)]
        project: bool,
    },
    /// Read the file at `config path` and say what it holds, and which project file applies here; standard input is not read
    Check,
}

/// A session id given with `--session`. One the store would keep under the
/// name `_` is refused: an empty one, which is what
/// `--session "$CLAUDE_CODE_SESSION_ID"` gives where the variable is not set,
/// one of blanks or of dots alone, and `_` itself. No client reports such a
/// session, so a pin on it would never be looked at.
pub(super) fn session_id(text: &str) -> Result<String, String> {
    if store::safe_name(text.trim()) == "_" {
        return Err("not a usable session id; an empty one usually means \
                    the variable that should hold it is not set"
            .into());
    }
    Ok(text.to_string())
}
