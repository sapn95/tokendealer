//! `on_mismatch = "handover"`: a session on the wrong pot is told on every
//! prompt, and may do nothing but hand its work over.

use std::path::Path;

use super::World;
use super::hook::{Notes, Scene};
use super::outside::{allowed_pots, is_outside, outside_text};
use super::session::SessionPot;
use super::text::{because, block, said};
use crate::cli;
use crate::clients::{Client, Decision, EventKind, Tool};
use crate::commandline;
use crate::paths;
use crate::process;
use crate::profile::Resolved;

/// The name this program is called by when `PATH` finds it.
pub(super) const PROGRAM: &str = "tokendealer";

/// What a text adds when this process is not the program `PATH` finds as
/// `tokendealer`, and no other plain word names it: the command the text
/// shows would not start, or would start another build.
pub const NOT_ON_PATH: &str = " Note: tokendealer is not on PATH as a plain word here, so this command \
    cannot start yet; put tokendealer on PATH, or link it there, first.";

/// Step 5 of [`handle`](super::handle) for `on_mismatch = "handover"`.
///
/// - A prompt of a session outside its profile gets the mismatch text as
///   context, every time and without being remembered: a session that was
///   told once forgets it by the next turn, and then does the work itself on
///   the wrong subscription.
/// - A tool call of such a session is refused with `texts.handover_block`,
///   unless it is [allowed](allows). A client that cannot refuse a tool call
///   is left with the context alone.
/// - Anything else, and every session that is not outside its profile, is
///   left alone.
pub(super) fn handover_answer(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    pot: SessionPot,
    notes: &mut Notes,
) -> Option<Decision> {
    match scene.kind {
        EventKind::PromptSubmit => {
            notes.always(&outside_text(world, scene.client, profile, pot)?);
            None
        }
        EventKind::PreToolUse => {
            let adapter = (world.clients)(scene.client);
            let refusable = adapter.can_block(EventKind::PreToolUse);
            let outside = is_outside(profile, pot);
            if !(refusable && outside) || allows(world, adapter, scene.tool) {
                return None;
            }
            Some(block(&block_text(world, profile)))
        }
        _ => None,
    }
}

/// What a refused tool call says: `texts.handover_block`, with the pots the
/// work may go to, best first.
fn block_text(world: &World, profile: &Resolved) -> String {
    let because = because(profile);
    let allowed = allowed_pots(world, profile);
    let values = [
        ("profile", profile.profile.as_str()),
        ("because", because.as_str()),
        ("allowed", allowed.as_str()),
        ("program", command_word(world).unwrap_or(PROGRAM)),
    ];
    let text = said(&world.config.settings.texts.handover_block, &values);
    with_path_note(world, text)
}

/// `text`, with [`NOT_ON_PATH`] added when [`command_word`] has no word to
/// name this program by.
pub(super) fn with_path_note(world: &World, text: String) -> String {
    if command_word(world).is_some() {
        text
    } else {
        text + NOT_ON_PATH
    }
}

/// Whether a session outside its profile may make this tool call: the tool
/// is one of `settings.handover_tools`, or it is a shell tool of the client
/// ([`Client::shell_tools`]) and its command does nothing but run one of the
/// commands of this program that [`cli::HANDOVER_COMMANDS`] lists. A
/// `command` in the input of any other tool does not count: a file tool with
/// an extra `command` member is still a file tool. A call that names no tool
/// is not allowed.
fn allows(world: &World, client: &dyn Client, tool: Option<&Tool>) -> bool {
    let Some(tool) = tool else {
        return false;
    };
    let listed = &world.config.settings.handover_tools;
    listed.contains(&tool.name)
        || (client.shell_tools().contains(&tool.name.as_str())
            && tool
                .command
                .as_deref()
                .is_some_and(|command| runs_allowed_command(world, command)))
}

/// Whether `command` is one program call, with nothing of the shell in it,
/// that program is this one, and the words after it are a command a session
/// outside its profile may run ([`cli::handover_may_run`]): `tokendealer`
/// when the `PATH` of the session leads to this very file, the word the hooks
/// name this program by, or the path this process runs from. The
/// words are read by [`commandline::plain_words`], a grammar that both POSIX
/// shells and PowerShell read the same way. It refuses whatever could start a
/// second command, and a program word that is quoted or holds a character
/// outside its small set, so only a path of plain characters can match.
pub(super) fn runs_allowed_command(world: &World, command: &str) -> bool {
    let Ok(words) = commandline::plain_words(command) else {
        return false;
    };
    let Some(first) = words.first() else {
        return false;
    };
    program_names(world).iter().any(|name| name == first) && cli::handover_may_run(&words)
}

/// How a text names this program in a command the assistant is to run: the
/// word the hooks use when that is one plain word that the grammar of
/// [`commandline`] lets stand first. A quoted path, or a Windows path with
/// backslashes, would be refused when the assistant copies it, so a text
/// never shows one. `None` when there is no such word: then `tokendealer`
/// is not this program as `PATH` finds it, and a text says so
/// ([`with_path_note`]) instead of showing a command that cannot start.
pub(super) fn command_word<'a>(world: &World<'a>) -> Option<&'a str> {
    match commandline::plain_words(world.program).as_deref() {
        Ok([_]) => Some(world.program),
        _ => None,
    }
}

/// Whether the bare word `tokendealer`, looked up on the `PATH` of this
/// session, leads to the file this process runs from, compared by canonical
/// path. Another file of that name on `PATH` is another build, and a word
/// that finds nothing starts nothing.
fn bare_word_is_this_program(world: &World) -> bool {
    let (Some(found), Ok(exe)) = (
        process::find_program(PROGRAM, world.env),
        std::env::current_exe(),
    ) else {
        return false;
    };
    paths::same_file(&found, &exe)
}

/// The words a command may start with to run this program. The bare word
/// counts only when `PATH` leads to this very file
/// ([`bare_word_is_this_program`]); otherwise only the spelled-out forms do,
/// the word the hooks use when it is a plain path and the path this process
/// runs from.
fn program_names(world: &World) -> Vec<String> {
    let mut names = Vec::new();
    if bare_word_is_this_program(world) {
        names.push(PROGRAM.to_string());
        if cfg!(windows) {
            names.push(format!("{PROGRAM}.exe"));
        }
    }
    // The word the hooks use counts when it is one plain word.
    let exe = std::env::current_exe().ok();
    if let Some(word) = command_word(world).filter(|word| *word != PROGRAM) {
        // A path counts only when it leads to this very file.
        if exe
            .as_deref()
            .is_some_and(|exe| paths::same_file(Path::new(word), exe))
        {
            names.push(word.to_string());
        }
    }
    if let Some(exe) = exe {
        names.push(exe.to_string_lossy().into_owned());
    }
    names
}
