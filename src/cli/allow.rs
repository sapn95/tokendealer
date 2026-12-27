//! Which commands of this program a session on the wrong pot may run.
//!
//! A session under `on_mismatch = "handover"` may call this program, so that
//! it can hand its work over. Calling the program is not enough of a limit:
//! `statusline --chain-b64` runs a shell command, `install --apply` and
//! `profile set` write files, and a pin would let the session move itself out
//! of the refusal. So after the grammar of [`crate::commandline`] has said the
//! text is one plain program call, the words are read here with the real clap
//! definition and the parsed subcommand is held against a list.

use clap::Parser;
use clap::error::ErrorKind;

use super::args::{Cli, Command};

/// The subcommands a session outside its profile may run, and why each is on
/// the list.
///
/// - `run` is the hand-over itself. Its options are the ones clap defines for
///   it, and `settings.max_mode` still limits the task.
/// - `status`, `next` and `models` only show where a task can go.
/// - `doctor` shows what is wrong with the setup.
///
/// `--version`, `--help`, `-h` and `help` are always allowed and print text.
/// Everything else is refused: `statusline` and `hook` run what a client
/// gives them, `install`, `setup` and `config` write files, `refresh` writes
/// readings, and `profile` in every form would let a session pin itself out of
/// the refusal. The program has no global option; one that redirected the
/// configuration or the state would have to be refused here as well.
pub const HANDOVER_COMMANDS: [&str; 5] = ["run", "status", "next", "models", "doctor"];

/// The name of a parsed subcommand, as it is typed.
fn name(command: &Command) -> &'static str {
    match command {
        Command::Status { .. } => "status",
        Command::Next { .. } => "next",
        Command::Profile { .. } => "profile",
        Command::Run(_) => "run",
        Command::Models { .. } => "models",
        Command::Refresh { .. } => "refresh",
        Command::Install { .. } => "install",
        Command::Doctor => "doctor",
        Command::Config { .. } => "config",
        Command::Setup(_) => "setup",
        Command::Hook { .. } => "hook",
        Command::Statusline { .. } => "statusline",
        Command::Offload { .. } => "offload",
    }
}

/// Whether `words`, the first being the program, are a command that
/// [`HANDOVER_COMMANDS`] allows, or ask for help or the version. A command
/// line that clap does not accept is not allowed: an unknown option is no
/// option of the program.
///
/// Help and version are only taken for what they print when the line does
/// not start `hook` or `statusline`, which [`super::run`] answers before clap
/// sees them.
pub(crate) fn handover_may_run(words: &[String]) -> bool {
    match Cli::try_parse_from(words) {
        Ok(cli) => HANDOVER_COMMANDS.contains(&name(&cli.command)),
        Err(error) => {
            let prints = matches!(
                error.kind(),
                ErrorKind::DisplayHelp
                    | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
                    | ErrorKind::DisplayVersion
            );
            let guarded = words
                .get(1)
                .is_some_and(|first| first == "hook" || first == "statusline");
            prints && !guarded
        }
    }
}
