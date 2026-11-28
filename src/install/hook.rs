//! The command line of a hook, and the test for one of ours.

use std::path::Path;

use crate::clients::ClientKind;
use crate::error::{Error, Result};

use super::shell::{Shell, quote_program};

/// The command line a hook file should contain: the program, quoted for
/// `shell` by [`quote_program`], then `hook`, the client's name and, if given,
/// the event name. An event name is written without quotes, so it is taken
/// only if it is made of ASCII letters; anything else is
/// [`crate::Error::Usage`].
pub fn hook_command(
    exe: &Path,
    shell: Shell,
    client: ClientKind,
    event: Option<&str>,
) -> Result<String> {
    let program = quote_program(exe, shell)?;
    match event {
        None => Ok(format!("{program} hook {client}")),
        Some(event) if is_event_name(event) => Ok(format!("{program} hook {client} {event}")),
        Some(event) => Err(Error::Usage(format!(
            "{event:?} is not an event name: a hook command takes ASCII letters only"
        ))),
    }
}

/// Whether text can be an event name in a hook command: one ASCII letter or
/// more and nothing else, which no shell reads as anything but itself.
fn is_event_name(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphabetic())
}

/// Whether a hook command found in a file is one of ours, so that a second
/// `install` replaces it instead of adding another. True when the command's
/// program is named `tokendealer` (with or without a directory, `.exe`, the
/// quotes of any [`Shell`] or PowerShell's call operator `&`) and its first
/// argument is `hook` or `statusline`.
pub fn is_ours(command: &str) -> bool {
    first_argument_of_ours(command).is_some_and(|word| matches!(word, "hook" | "statusline"))
}

/// Whether a command found in a file is a hook of ours, which is
/// [`is_ours`] without the status line: a status line is not called by a
/// client's events, so it does not show that any hook is installed.
pub fn is_hook(command: &str) -> bool {
    first_argument_of_ours(command) == Some("hook")
}

/// The first argument of a command whose program is `tokendealer`, as
/// [`is_ours`] reads it; `None` for any other program or no argument.
fn first_argument_of_ours(command: &str) -> Option<&str> {
    let (program, arguments) = split_program(command)?;
    // Both separators count on every system: the file may come from another one.
    let name = program.rsplit(['/', '\\']).next().unwrap_or(&program);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    if name != "tokendealer" {
        return None;
    }
    arguments.split_whitespace().next()
}

/// Split a command line into its program, as the shell would read it, and the
/// text after it. Every form [`quote_program`] writes is understood. `None`
/// when a quote is never closed or when more text is glued to the closing
/// quote, because a shell would then run a program of another name.
fn split_program(command: &str) -> Option<(String, &str)> {
    let command = command.trim_start();
    // PowerShell's call operator stands in front of a quoted program. No
    // other shell can start a command with `&`, so nothing else is meant.
    let command = command.strip_prefix('&').map_or(command, str::trim_start);
    let (program, rest) = match command.chars().next() {
        Some('"') => double_quoted(command)?,
        Some('\'') => single_quoted(command)?,
        _ => {
            let bare = command.split_once(char::is_whitespace);
            let (program, rest) = bare.unwrap_or((command, ""));
            return Some((program.to_string(), rest));
        }
    };
    let separated = rest.is_empty() || rest.starts_with(char::is_whitespace);
    separated.then_some((program, rest))
}

/// Read a word in double quotes, the way `cmd.exe` gets one from us: all up
/// to the next double quote. Returns the word and the text after its closing
/// quote, or `None` when the quote never closes.
fn double_quoted(text: &str) -> Option<(String, &str)> {
    let (word, rest) = text.strip_prefix('"')?.split_once('"')?;
    Some((word.to_string(), rest))
}

/// Read a word in single quotes, the way a POSIX shell or PowerShell gets one
/// from us. A single quote inside the word is written `'\''` for the one and
/// `''` for the other; both are read as that quote. Returns the word and the
/// text after its closing quote, or `None` when the quote never closes.
fn single_quoted(text: &str) -> Option<(String, &str)> {
    let mut rest = text.strip_prefix('\'')?;
    let mut word = String::new();
    loop {
        let (part, after) = rest.split_once('\'')?;
        word.push_str(part);
        let inside = after
            .strip_prefix('\'')
            .or_else(|| after.strip_prefix(r"\''"));
        let Some(more) = inside else {
            return Some((word, after));
        };
        word.push('\'');
        rest = more;
    }
}
