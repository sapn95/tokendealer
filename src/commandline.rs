//! Reading a shell command line without ever running one.
//!
//! The one question asked here is security relevant: does this text do
//! nothing but start a single program with arguments? It is answered by a
//! small lexer for POSIX quoting. It does not execute, expand or interpret
//! anything, and it refuses whatever it does not understand. A refusal is
//! always the safe answer, because the callers use it to decide what to
//! allow, never what to block.
//!
//! What counts as shell control is everything that could start a second
//! command or change what the first one reads or writes: the separators
//! `;`, `&` and `|`, the redirections `<` and `>`, a newline, a `$` or a
//! backtick (variable, command and arithmetic expansion), and a parenthesis,
//! which would start a subshell or a process substitution. Outside quotes
//! all of them are refused. Inside single quotes none of them has a meaning,
//! so none is refused. Inside double quotes the shell still expands `$` and
//! the backtick, so those are refused there; the others are plain text.
//! A backslash outside quotes makes the next character plain text, and
//! inside double quotes it does so for `$`, a backtick, `"` and `\`.

use std::fmt;

/// Why a command line is not a plain program with arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// `;`, `&`, `|`, `<` or `>` outside quotes.
    Operator,
    /// `$` or a backtick outside single quotes.
    Expansion,
    /// A parenthesis outside quotes.
    Grouping,
    /// A newline outside quotes, or one that a backslash would swallow.
    Newline,
    /// A quote that is not closed, or a backslash at the end.
    Unterminated,
    /// A NUL character, which no shell takes.
    Nul,
}

impl fmt::Display for Control {
    /// Say what was found, in words, never with the text that held it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Operator => "a shell operator outside quotes",
            Self::Expansion => "a variable or command expansion",
            Self::Grouping => "a parenthesis outside quotes",
            Self::Newline => "a line break outside quotes",
            Self::Unterminated => "an unclosed quote or backslash",
            Self::Nul => "a NUL character",
        })
    }
}

/// Where the lexer is inside a command line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    /// Outside any quote.
    None,
    /// Inside `'...'`.
    Single,
    /// Inside `"..."`.
    Double,
}

/// The words of `command` as a POSIX shell would split them, with quotes and
/// backslashes taken out; or the first reason it is more than a program with
/// arguments. An empty or blank command has no words.
///
/// The whole line is read before an answer is given, so that a refusal in
/// the last word is not missed because the first one looked right.
pub fn plain_words(command: &str) -> Result<Vec<String>, Control> {
    let mut words = Vec::new();
    // The word being read. `Some("")` is a word of quotes alone, as in `''`.
    let mut word: Option<String> = None;
    let mut quote = Quote::None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (_, '\0') => return Err(Control::Nul),
            (Quote::Single, '\'') | (Quote::Double, '"') => quote = Quote::None,
            (Quote::Single, c) => word.get_or_insert_with(String::new).push(c),
            (Quote::Double, '$' | '`') => return Err(Control::Expansion),
            (Quote::Double, '\\') => double_escape(chars.next(), &mut word)?,
            (Quote::Double, c) => word.get_or_insert_with(String::new).push(c),
            (Quote::None, '\'') => {
                quote = Quote::Single;
                word.get_or_insert_with(String::new);
            }
            (Quote::None, '"') => {
                quote = Quote::Double;
                word.get_or_insert_with(String::new);
            }
            (Quote::None, '\\') => match chars.next() {
                None => return Err(Control::Unterminated),
                Some('\n') => return Err(Control::Newline),
                Some('\0') => return Err(Control::Nul),
                Some(next) => word.get_or_insert_with(String::new).push(next),
            },
            (Quote::None, ';' | '&' | '|' | '<' | '>') => return Err(Control::Operator),
            (Quote::None, '$' | '`') => return Err(Control::Expansion),
            (Quote::None, '(' | ')') => return Err(Control::Grouping),
            (Quote::None, '\n') => return Err(Control::Newline),
            (Quote::None, ' ' | '\t') => words.extend(word.take()),
            (Quote::None, c) => word.get_or_insert_with(String::new).push(c),
        }
    }
    if quote != Quote::None {
        return Err(Control::Unterminated);
    }
    words.extend(word);
    Ok(words)
}

/// What follows a backslash inside double quotes. `$`, a backtick, `"` and
/// `\` lose their meaning and are kept; a line break is swallowed together
/// with the backslash; any other character keeps the backslash.
fn double_escape(next: Option<char>, word: &mut Option<String>) -> Result<(), Control> {
    let word = word.get_or_insert_with(String::new);
    match next {
        None => return Err(Control::Unterminated),
        Some('\0') => return Err(Control::Nul),
        Some('\n') => {}
        Some(c @ ('$' | '`' | '"' | '\\')) => word.push(c),
        Some(other) => word.extend(['\\', other]),
    }
    Ok(())
}

#[cfg(test)]
mod tests;
