//! The words a decision is made of: filled-in texts, context and blocks.

use super::{BLOCK_PREFIX, CONTEXT_PREFIX, NONE};
use crate::clients::Decision;
use crate::config::{self, Config, Pot};
use crate::profile::Resolved;
use crate::render;

/// A configured text with its values filled in, as one line: a remote, a
/// directory or a window name is not our text, and it must not be able to
/// start a line of its own in what the assistant reads.
pub(super) fn said(text: &str, values: &[(&str, &str)]) -> String {
    render::printable(&config::fill(text, values))
}

/// Why a session has its profile, as a hook says it: the clause of
/// [`Resolved::because`], with a pinned directory or a project file written
/// as [`said_path`] writes a path into a sentence.
pub(super) fn because(profile: &Resolved) -> String {
    profile.because_with(&said_path)
}

/// The punctuation a path keeps when [`said_path`] says it between quotes:
/// what names of directories are commonly made of. No quote of any kind is
/// among it, and neither are the brackets a line could imitate a speaker or
/// a tag with.
const PROSE_MARKS: &str = "/\\._-:+=,@~()#%&!$";

/// The punctuation of a path that [`said_path`] says without quotes.
const PLAIN_MARKS: &str = "/\\._-:+=,@~";

/// A path as a hook says it in a sentence.
///
/// A directory in a cloned repository can be named with a sentence. Said as
/// it is, that sentence would stand behind the prefix that marks tokendealer
/// as the speaker, which is what a remote is cut down for and what a project
/// file may set no text for. So only a path of ASCII letters, digits and
/// [`PLAIN_MARKS`] is said as it is. Any other is said between double quotes,
/// and every character in it that is not an ASCII letter, a digit, a blank
/// or one of [`PROSE_MARKS`] is written as `_`: a quote, a line break, a
/// character nobody sees. The name can then not end the word it stands in,
/// whatever it is.
///
/// A letter of another script becomes `_` as well. What is a quote in one
/// script is a letter in another, U+02BC for one, and no list of those is
/// ever complete; the alphabet is the one a remote is held to, with a blank
/// and a few marks more.
///
/// This is not the spelling of a command line, which is
/// [`crate::install::shown_word`]. A shell reads `'\''` as an apostrophe
/// inside one word; whoever reads a sentence reads it as the end of the
/// word. Here the path is said so that a person recognises it, not so that
/// it can be pasted.
pub(super) fn said_path(path: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || PLAIN_MARKS.contains(c);
    if !path.is_empty() && path.chars().all(plain) {
        return path.to_string();
    }
    let kept = |c: char| c.is_ascii_alphanumeric() || c == ' ' || PROSE_MARKS.contains(c);
    let inside: String = path
        .chars()
        .map(|c| if kept(c) { c } else { '_' })
        .collect();
    format!("\"{inside}\"")
}

/// Lines as the context a hook answers with.
pub(super) fn context(lines: &[String]) -> Decision {
    let lines: Vec<String> = lines
        .iter()
        .map(|line| format!("{CONTEXT_PREFIX}{line}"))
        .collect();
    Decision {
        block: None,
        context: Some(lines.join("\n")),
        ask: false,
    }
}

/// A refusal with its reason.
pub(super) fn block(reason: &str) -> Decision {
    Decision {
        block: Some(format!("{BLOCK_PREFIX}{}", render::printable(reason))),
        context: None,
        ask: false,
    }
}

/// The names of the configured profiles, as a text lists them.
pub(super) fn profile_names(config: &Config) -> String {
    let names: Vec<&str> = config
        .profiles
        .iter()
        .map(|profile| profile.name.as_str())
        .collect();
    names.join(", ")
}

/// The ids of `pots`, as a text or a message lists them; `none` without
/// pots.
pub(crate) fn pot_ids(pots: &[&Pot]) -> String {
    if pots.is_empty() {
        return NONE.to_string();
    }
    let ids: Vec<&str> = pots.iter().map(|pot| pot.id.as_str()).collect();
    ids.join(", ")
}
