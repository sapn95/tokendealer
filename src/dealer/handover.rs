//! `on_mismatch = "handover"`: a session on the wrong pot is told on every
//! prompt, and may do nothing but hand its work over.

use super::World;
use super::hook::{Notes, Scene};
use super::outside::{allowed_pots, is_outside, outside_text};
use super::session::SessionPot;
use super::text::{block, said};
use crate::clients::{Decision, EventKind, Tool};
use crate::commandline;
use crate::profile::Resolved;

/// The name this program is called by when `PATH` finds it.
const PROGRAM: &str = "tokendealer";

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
            if !(refusable && outside) || allows(world, scene.tool) {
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
    let because = profile.because();
    let allowed = allowed_pots(world, profile);
    let values = [
        ("profile", profile.profile.as_str()),
        ("because", because.as_str()),
        ("allowed", allowed.as_str()),
        ("program", command_word(world)),
    ];
    said(&world.config.settings.texts.handover_block, &values)
}

/// Whether a session outside its profile may make this tool call: the tool
/// is one of `settings.handover_tools`, or the call is a shell command that
/// does nothing but run this program. A call that names no tool and carries
/// no command is not allowed.
fn allows(world: &World, tool: Option<&Tool>) -> bool {
    let Some(tool) = tool else {
        return false;
    };
    let listed = &world.config.settings.handover_tools;
    listed.contains(&tool.name)
        || tool
            .command
            .as_deref()
            .is_some_and(|command| runs_this_program(world, command))
}

/// Whether `command` is one program call, with nothing of the shell in it,
/// and that program is this one: `tokendealer` as `PATH` finds it, the word
/// the hooks name this program by, or the path this process runs from. The
/// words are read by [`commandline::plain_words`], a grammar that both POSIX
/// shells and PowerShell read the same way. It refuses whatever could start a
/// second command, and a program word that is quoted or holds a character
/// outside its small set, so only a path of plain characters can match.
pub(super) fn runs_this_program(world: &World, command: &str) -> bool {
    let Ok(words) = commandline::plain_words(command) else {
        return false;
    };
    let Some(first) = words.first() else {
        return false;
    };
    program_names(world).iter().any(|name| name == first)
}

/// How a text names this program in a command the assistant is to run: the
/// word the hooks use when that is one plain word that the grammar of
/// [`commandline`] lets stand first, else the bare name that `PATH` finds. A
/// quoted path, or a Windows path with backslashes, would be refused when the
/// assistant copies it, so a text never shows one.
pub(super) fn command_word<'a>(world: &World<'a>) -> &'a str {
    match commandline::plain_words(world.program).as_deref() {
        Ok([_]) => world.program,
        _ => PROGRAM,
    }
}

/// The words a command may start with to run this program.
fn program_names(world: &World) -> Vec<String> {
    let mut names = vec![PROGRAM.to_string()];
    if cfg!(windows) {
        names.push(format!("{PROGRAM}.exe"));
    }
    // The word the hooks use counts when it is one plain word.
    if command_word(world) != PROGRAM {
        names.push(world.program.to_string());
    }
    if let Ok(exe) = std::env::current_exe() {
        names.push(exe.to_string_lossy().into_owned());
    }
    names
}
