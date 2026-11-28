//! Reading a shell command line without ever running one.
//!
//! The one question asked here is security relevant: does this text do
//! nothing but start a single program with arguments? It is answered by a
//! small lexer. It does not execute, expand or interpret anything, and it
//! refuses whatever it does not understand. A refusal is always the safe
//! answer, because the callers use it to decide what to allow, never what to
//! block.
//!
//! # One rule for every shell
//!
//! The text is run by a shell this program does not choose. Claude Code uses
//! a POSIX shell, but Kiro and Copilot run PowerShell on Windows, and any
//! client may be PowerShell on macOS or Linux (`pwsh`). The two read the same
//! characters differently, and a lexer that follows only one of them can be
//! walked past by the other. So the rule is the intersection: a text passes
//! only where POSIX `sh` and PowerShell split it into the same single
//! program call.
//!
//! - **Single quotes** hide every character in both shells, except that
//!   PowerShell also closes them at the typographic single quotes U+2018 to
//!   U+201B. Those are refused there.
//! - **Double quotes** hide the separators in both, but both expand `$` and
//!   the backtick inside them (PowerShell for `$(...)`, `$name` and its
//!   escape character), so those are refused. PowerShell closes them at the
//!   typographic double quotes U+201C to U+201E, which are refused there. A
//!   doubled `""` inside is a quote in PowerShell and an empty string joined
//!   to the word in POSIX; the two agree on where the word ends, so it needs
//!   no rule of its own.
//! - **A backslash** is the one real conflict. POSIX lets it escape `"`
//!   inside double quotes, so `"task\"; whoami; #"` is one word to it. In
//!   PowerShell a backslash is an ordinary character, the `"` closes the
//!   string, and `whoami` runs. The same holds outside quotes, where POSIX
//!   escapes the next character and PowerShell does not. Each reads the
//!   other's escapes as something else, so no meaning of a backslash is safe
//!   in both: outside single quotes it is refused, inside or outside double
//!   quotes, on every platform. Inside single quotes it is an ordinary
//!   character in both and stays allowed.
//! - **Shell control** is everything that could start a second command or
//!   change what the first one reads or writes: the separators `;`, `&` and
//!   `|`, the redirections `<` and `>`, a newline, a `$` or a backtick
//!   (variable, command and arithmetic expansion; the backtick is the escape
//!   character of PowerShell), and a parenthesis, which would start a
//!   subshell or a process substitution. Outside quotes all of them are
//!   refused. Inside single quotes none has a meaning. Inside double quotes
//!   `$` and the backtick are refused, the others are plain text.
//! - **The program word** may not be a pattern. A shell can expand an
//!   unquoted `*`, `?`, `[`, `]`, `{`, `}` or `~` in it into the name of
//!   another program, so an unquoted first word that holds one is refused. A
//!   quoted literal path is kept as it is.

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
    /// A newline outside quotes.
    Newline,
    /// A backslash outside single quotes: POSIX and PowerShell read it
    /// differently, so it is refused in both.
    Backslash,
    /// A typographic quote that PowerShell reads as a quote where POSIX
    /// reads plain text.
    Quote,
    /// A character in the unquoted program word that a shell may expand into
    /// another program.
    Pattern,
    /// A quote that is not closed.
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
            Self::Backslash => "a backslash outside single quotes",
            Self::Quote => "a typographic quote",
            Self::Pattern => "a pattern character in the program name",
            Self::Unterminated => "an unclosed quote",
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

/// The characters a shell expands in a word that is not quoted, and that
/// therefore must not stand in the program word.
const PATTERN_CHARS: [char; 7] = ['*', '?', '[', ']', '{', '}', '~'];

/// The typographic single quotes, which PowerShell reads as `'`.
const CURLY_SINGLE: [char; 4] = ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'];

/// The typographic double quotes, which PowerShell reads as `"`.
const CURLY_DOUBLE: [char; 3] = ['\u{201c}', '\u{201d}', '\u{201e}'];

/// The words of `command` as a POSIX shell would split them, with quotes
/// taken out; or the first reason it is more than a program with arguments,
/// for either a POSIX shell or PowerShell. An empty or blank command has no
/// words.
///
/// The whole line is read before an answer is given, so that a refusal in
/// the last word is not missed because the first one looked right.
pub fn plain_words(command: &str) -> Result<Vec<String>, Control> {
    let mut words = Vec::new();
    // The word being read. `Some("")` is a word of quotes alone, as in `''`.
    let mut word: Option<String> = None;
    let mut quote = Quote::None;
    for c in command.chars() {
        match (quote, c) {
            (_, '\0') => return Err(Control::Nul),
            (Quote::Single, '\'') | (Quote::Double, '"') => quote = Quote::None,
            (Quote::Single, c) if CURLY_SINGLE.contains(&c) => return Err(Control::Quote),
            (Quote::Single, c) => word.get_or_insert_with(String::new).push(c),
            (Quote::Double, '$' | '`') => return Err(Control::Expansion),
            (Quote::Double, '\\') => return Err(Control::Backslash),
            (Quote::Double, c) if CURLY_DOUBLE.contains(&c) => return Err(Control::Quote),
            (Quote::Double, c) => word.get_or_insert_with(String::new).push(c),
            (Quote::None, '\'') => {
                quote = Quote::Single;
                word.get_or_insert_with(String::new);
            }
            (Quote::None, '"') => {
                quote = Quote::Double;
                word.get_or_insert_with(String::new);
            }
            (Quote::None, '\\') => return Err(Control::Backslash),
            (Quote::None, ';' | '&' | '|' | '<' | '>') => return Err(Control::Operator),
            (Quote::None, '$' | '`') => return Err(Control::Expansion),
            (Quote::None, '(' | ')') => return Err(Control::Grouping),
            (Quote::None, '\n') => return Err(Control::Newline),
            (Quote::None, c) if CURLY_SINGLE.contains(&c) || CURLY_DOUBLE.contains(&c) => {
                return Err(Control::Quote);
            }
            (Quote::None, ' ' | '\t') => words.extend(word.take()),
            // `words` is empty while the first word is read.
            (Quote::None, c) if words.is_empty() && PATTERN_CHARS.contains(&c) => {
                return Err(Control::Pattern);
            }
            (Quote::None, c) => word.get_or_insert_with(String::new).push(c),
        }
    }
    if quote != Quote::None {
        return Err(Control::Unterminated);
    }
    words.extend(word);
    Ok(words)
}

#[cfg(test)]
mod tests;
