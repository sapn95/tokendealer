//! What each client's install writes: the hook files its adapter plans, and
//! the `/td` chat command in each of its directories.

use std::path::{Path, PathBuf};

use crate::clients::{ClientKind, FilePlan};
use crate::dealer::World;
use crate::error::{Error, Result};

use super::files::read_text;
use super::shell::{Shell, quote_program};

/// The files a client needs so that `exe hook …` is called, followed by its
/// `/td` command in each of its directories ([`command_plan`]), or with
/// `remove` the same files without our entries; see
/// [`crate::clients::Client::install_plan`]. The adapter is found through
/// `world.clients`, and the caller says which program the hooks call, so that
/// a test can plan for a path of its own.
pub fn plans(world: &World, client: ClientKind, exe: &Path, remove: bool) -> Result<Vec<FilePlan>> {
    let adapter = (world.clients)(client);
    let home = &world.dirs.home;
    let mut plans = adapter.install_plan(world.config, exe, home, remove)?;
    for dir in adapter.client_dirs(world.config, home) {
        plans.extend(command_plan(world.config, &dir, client, exe, remove)?);
    }
    Ok(plans)
}

/// The name of the chat command `install` writes for every client: `/td`.
pub const COMMAND_NAME: &str = "td";

/// The line that marks a command file as tokendealer's. A file at the same
/// place without it belongs to someone else and is neither written over nor
/// removed.
pub const COMMAND_MARKER: &str =
    "<!-- Written by `tokendealer install`; run it again rather than editing this file. -->";

/// What the command file is for, as the preview and `--apply` print it.
pub const COMMAND_PURPOSE: &str =
    "the /td chat command: show the pots or pin a profile to the chat";

/// The plan for the `/td` command of one client directory: the file
/// `skills/td/SKILL.md` below it, which Claude Code, Kiro and Copilot all
/// offer as a slash command. `/td` alone shows the pots, `/td <profile>` pins
/// a profile to the open chat and `/td unset` takes the pin back, through
/// `profile set --this-session`, so the chat needs no session id.
///
/// A file there that does not carry [`COMMAND_MARKER`] on a line of its own
/// is someone else's command of the same name. It is left alone, by an
/// install and by a removal alike, and [`foreign_command`] names it, so that
/// `install` and `doctor` can say so; the hook files are planned as ever.
/// `None` when there is nothing to do.
pub fn command_plan(
    config: &crate::config::Config,
    client_dir: &Path,
    client: ClientKind,
    exe: &Path,
    remove: bool,
) -> Result<Option<FilePlan>> {
    let path = command_path(client_dir);
    // A file that cannot be read as text, too large or not UTF-8, is not one
    // install wrote, so it counts as someone else's and stops nothing else.
    let Ok(before) = read_text(&path) else {
        return Ok(None);
    };
    let ours = before.as_deref().is_none_or(is_our_command);
    let plan = |content: String, before: Option<String>| FilePlan {
        path: path.clone(),
        content,
        what: COMMAND_PURPOSE.to_string(),
        before,
        // The file is ours alone, so nothing in it is worth keeping.
        backup: false,
    };
    if remove {
        return Ok(before
            .filter(|_| ours)
            .map(|before| plan(String::new(), Some(before))));
    }
    if !ours {
        return Ok(None);
    }
    let profiles: Vec<&str> = config
        .profiles
        .iter()
        .map(|profile| profile.name.as_str())
        .collect();
    Ok(Some(plan(
        command_file(client, exe, &profiles, cfg!(windows))?,
        before,
    )))
}

/// Whether a command file is tokendealer's: it carries [`COMMAND_MARKER`] as
/// a line of its own. A file that only quotes the marker inside a line is
/// someone else's.
fn is_our_command(text: &str) -> bool {
    text.lines().any(|line| line.trim_end() == COMMAND_MARKER)
}

/// Where the `/td` command file of a client directory lives.
fn command_path(client_dir: &Path) -> PathBuf {
    client_dir
        .join("skills")
        .join(COMMAND_NAME)
        .join("SKILL.md")
}

/// The `/td` command file in `client_dir` when it is there and belongs to
/// someone else, which [`command_plan`] leaves alone. A file that cannot be
/// read as text counts as someone else's.
pub(super) fn foreign_command(client_dir: &Path) -> Option<PathBuf> {
    let path = command_path(client_dir);
    let foreign = match read_text(&path) {
        Ok(text) => text.is_some_and(|text| !is_our_command(&text)),
        Err(_) => true,
    };
    foreign.then_some(path)
}

/// The `/td` command files of `client` that belong to someone else.
pub fn foreign_commands(world: &World, client: ClientKind) -> Result<Vec<PathBuf>> {
    let adapter = (world.clients)(client);
    let mut found = Vec::new();
    for dir in adapter.client_dirs(world.config, &world.dirs.home) {
        found.extend(foreign_command(&dir));
    }
    Ok(found)
}

/// The text of the `/td` command for `client`. The program is quoted for the
/// shell the chat runs commands in: a POSIX shell everywhere except for Kiro
/// and Copilot on Windows, which use PowerShell there. Claude Code gets
/// `allowed-tools` when the program path needs no quoting, so that it runs
/// the two commands without asking; otherwise, and in the other clients, the
/// client asks once, as for every command. A program path with a backtick or
/// a line break is [`crate::Error::Usage`]: it would break the Markdown the
/// command is written in.
pub(super) fn command_file(
    client: ClientKind,
    exe: &Path,
    profiles: &[&str],
    windows: bool,
) -> Result<String> {
    let shell = if windows && client != ClientKind::ClaudeCode {
        Shell::PowerShell
    } else {
        Shell::Posix
    };
    refuse_unwritable_program(exe)?;
    let program = quote_program(exe, shell)?;
    let names = if profiles.is_empty() {
        "none is configured yet".to_string()
    } else {
        profiles.join(", ")
    };
    let extra = allowed_tools(client, exe, &program);
    Ok(format!(
        "---\n\
         name: {COMMAND_NAME}\n\
         description: tokendealer for this chat. `/{COMMAND_NAME}` shows the pots, \
         `/{COMMAND_NAME} <profile>` pins that profile to the open chat, \
         `/{COMMAND_NAME} unset` takes the pin back.\n\
         user-invocable: true\n\
         disable-model-invocation: true\n\
         {extra}\
         ---\n\
         \n\
         {COMMAND_MARKER}\n\
         \n\
         Arguments: the words after `/{COMMAND_NAME}`.\n\
         \n\
         Run exactly one shell command, then answer in one short line with what it\n\
         printed. Do nothing else.\n\
         \n\
         - No argument: `{program} status`\n\
         - `unset`: `{program} profile unset --client {client} --this-session`\n\
         - A profile name ({names}): \
         `{program} profile set <name> --client {client} --this-session`\n\
         \n\
         If the command fails, show its error line as it is.\n"
    ))
}

/// Refuse a program path that cannot stand in the Markdown of the command
/// file. The program stands in inline code, which a backtick ends and a line
/// break cuts in two.
fn refuse_unwritable_program(exe: &Path) -> Result<()> {
    if exe.to_string_lossy().contains(['`', '\n', '\r']) {
        return Err(Error::Usage(format!(
            "the program path {} holds a backtick or a line break and cannot be written into \
             the /{COMMAND_NAME} command; install tokendealer in another directory",
            exe.display()
        )));
    }
    Ok(())
}

/// The front matter lines that let Claude Code run the two commands of `/td`
/// without asking; empty for every other client.
///
/// A program that had to be quoted would need quoting in YAML as well, and
/// whether Claude Code matches a rule on a quoted command is not known: such
/// a file goes without the rule, and the client asks once.
fn allowed_tools(client: ClientKind, exe: &Path, program: &str) -> String {
    let plain = exe.to_str() == Some(program);
    if client != ClientKind::ClaudeCode || !plain {
        return String::new();
    }
    format!(
        "argument-hint: \"[<profile> | unset]\"\nallowed-tools: Bash({program} status), \
         Bash({program} profile set:*), Bash({program} profile unset:*)\n"
    )
}
