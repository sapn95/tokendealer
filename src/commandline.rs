//! Reading a shell command line without ever running one.
//!
//! The one question asked here is security relevant: does this text do
//! nothing but start a single program with arguments? It is answered by a
//! strict grammar, not by a lexer that imitates a shell. Nothing is executed,
//! expanded or interpreted, and whatever the grammar does not name is refused.
//! A refusal is always the safe answer, because the callers use it to decide
//! what to allow, never what to block.
//!
//! # The grammar
//!
//! The text is run by a shell this program does not choose. Claude Code uses
//! a POSIX shell, but Kiro and Copilot run PowerShell on Windows, and any
//! client may be PowerShell on macOS or Linux (`pwsh`). The two read the same
//! characters differently, and every lexer that followed one of them and
//! patched the differences was walked past by the other. So the grammar is the
//! intersection of the two: a text passes only if it is a form that POSIX
//! `sh` and PowerShell cut into the same words and read as one program call.
//!
//! A command is a list of words, separated by spaces or tabs. Spaces and
//! tabs may also stand before the first and after the last word. No other
//! control character stands anywhere outside a quoted word, a carriage return
//! and a line feed included. A word is one of two things.
//!
//! **An unquoted word** is made only of `A-Z a-z 0-9 _ . / : = + -`, and
//! never `--%`. Every other character is refused, each for a reason:
//!
//! - `;`, `&`, `|`, `<`, `>` and `(`, `)` start a second command, a
//!   redirection, a background job, a subshell or a process substitution in
//!   both shells.
//! - `$` and the backtick expand a variable or a command in both shells, and
//!   the backtick is also the escape character of PowerShell.
//! - `\` escapes the next character in POSIX and is an ordinary character in
//!   PowerShell, so the two cut `a\"b` in different places. No meaning is
//!   safe in both, so it has none. This also keeps a Windows path out.
//! - `#` starts a comment in both, and PowerShell reads `a#b` differently
//!   from POSIX. A comment can hide the end of a quote from one shell and not
//!   from the other.
//! - `*`, `?`, `[`, `]`, `{` and `}` are patterns that the shell expands, and
//!   in PowerShell `{` starts a script block. `~` expands to a home directory
//!   and `!` is history expansion in some shells.
//! - `%`, `@` and `,` mean variables, splatting, arrays and ranges in
//!   PowerShell, and `^` and `%` escape or expand in `cmd`.
//! - `"` is not accepted at all. Both shells expand inside it (`$`, the
//!   backtick), they disagree on what escapes inside it (`\"` against
//!   backtick-quote and `""`), and PowerShell also closes it at the
//!   typographic double quotes U+201C to U+201E.
//! - `'` inside an unquoted word is refused, so that a quote only ever
//!   begins a word. Any non-ASCII character is refused, which covers the
//!   typographic quotes and the lookalike spaces.
//! - `%` is refused, which also keeps out `--%`, the stop-parsing token of
//!   PowerShell. After it the rest of the line goes to the program raw, with
//!   `%variable%` expanded.
//!
//! **A single-quoted word** is a whole word of the form `'...'`. In both
//! shells nothing inside it has a meaning, with two exceptions that the
//! grammar removes. A `'` would end it (PowerShell reads `''` as a quote and
//! POSIX reads it as an end and a start, and the two then disagree on what
//! follows). PowerShell also ends it at the typographic single quotes U+2018 to
//! U+201B, so these are refused as well, as is every control character except
//! a line feed and a tab, so that a task of several lines still fits. The
//! closing quote must be followed by a space, a tab or the end. A quote
//! that touches another quote or a character, as in `'a''b'`, `'a'b` or
//! `a'b'`, joins words differently in the two shells and is refused.
//!
//! A quoted word whose whole content is `--%` is refused too: PowerShell acts
//! on that token even when it is quoted.
//!
//! **The first word** is the program, and it may not be quoted. In PowerShell
//! a quoted first word is a string, not a command. The callers compare it
//! with the names of this program, so a first word that holds a character
//! outside the unquoted set can never match.
//!
//! What a session has to write to pass, then, is the program name, plain
//! options and values, and the task in single quotes without an apostrophe.

use std::fmt;

/// Why a command line is not a plain program with arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A character outside a quoted word that the grammar does not name.
    Character,
    /// A double quote anywhere.
    DoubleQuote,
    /// A control character other than a space or a tab outside a quoted
    /// word, or other than a line feed or a tab inside one.
    Control,
    /// A typographic single quote inside a quoted word.
    Quote,
    /// A quoted word that touches another quote or a character.
    Glued,
    /// A quote that is not closed.
    Unterminated,
    /// A quoted first word.
    QuotedProgram,
    /// A quoted word that is `--%`, which PowerShell acts on even in quotes.
    StopParsing,
}

impl fmt::Display for Refusal {
    /// Say what was found, in words, never with the text that held it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Character => "a character that is not plain outside single quotes",
            Self::DoubleQuote => "a double quote",
            Self::Control => "a control character",
            Self::Quote => "a typographic quote inside single quotes",
            Self::Glued => "a quoted word that touches another quote or a character",
            Self::Unterminated => "an unclosed quote",
            Self::QuotedProgram => "a quoted program name",
            Self::StopParsing => "the stop-parsing token --% in quotes",
        })
    }
}

/// The characters of an unquoted word besides ASCII letters and digits.
const PLAIN_PUNCTUATION: [char; 7] = ['_', '.', '/', ':', '=', '+', '-'];

/// The typographic single quotes, which PowerShell reads as `'`.
const CURLY_SINGLE: [char; 4] = ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'];

/// The stop-parsing token of PowerShell. It is refused unquoted, where it
/// holds a `%`, and quoted, where PowerShell acts on it all the same.
const STOP_PARSING: &str = "--%";

/// A space or a tab, the only separators.
fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// The words of `command`, with the quotes of the quoted ones taken out; or
/// the first reason it is more than a program with arguments, for either a
/// POSIX shell or PowerShell. An empty or blank command has no words.
///
/// The whole line is read before an answer is given, so that a refusal in
/// the last word is not missed because the first one looked right.
pub fn plain_words(command: &str) -> Result<Vec<String>, Refusal> {
    let mut words = Vec::new();
    let mut chars = command.chars().peekable();
    while let Some(&first) = chars.peek() {
        if is_blank(first) {
            chars.next();
            continue;
        }
        if first == '\'' {
            if words.is_empty() {
                return Err(Refusal::QuotedProgram);
            }
            chars.next();
            let word = quoted_word(&mut chars)?;
            words.push(word);
        } else {
            let word = plain_word(&mut chars)?;
            words.push(word);
        }
    }
    Ok(words)
}

/// The rest of a single-quoted word, after its opening quote, and the check
/// that it ends in a separator or the end of the text.
fn quoted_word(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<String, Refusal> {
    let mut word = String::new();
    loop {
        match chars.next() {
            None => return Err(Refusal::Unterminated),
            Some('\'') => break,
            Some(c) if CURLY_SINGLE.contains(&c) => return Err(Refusal::Quote),
            Some(c) if c.is_control() && c != '\n' && c != '\t' => return Err(Refusal::Control),
            Some(c) => word.push(c),
        }
    }
    match chars.peek() {
        Some(&c) if !is_blank(c) => Err(Refusal::Glued),
        _ if word == STOP_PARSING => Err(Refusal::StopParsing),
        _ => Ok(word),
    }
}

/// An unquoted word, up to the next space or tab or the end.
fn plain_word(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<String, Refusal> {
    let mut word = String::new();
    while let Some(&c) = chars.peek() {
        if is_blank(c) {
            break;
        }
        chars.next();
        match c {
            '"' => return Err(Refusal::DoubleQuote),
            '\'' => return Err(Refusal::Glued),
            c if c.is_control() => return Err(Refusal::Control),
            c if c.is_ascii_alphanumeric() || PLAIN_PUNCTUATION.contains(&c) => word.push(c),
            _ => return Err(Refusal::Character),
        }
    }
    Ok(word)
}

#[cfg(test)]
mod tests;
