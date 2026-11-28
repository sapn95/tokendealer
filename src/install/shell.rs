//! Quoting for the shell a command line is written for.

use std::path::Path;

use crate::error::{Error, Result};

/// The shell a hook command line is written for. Which one applies is decided
/// by the client that will run the line, not by the operating system alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    /// `sh` and its relatives, Git Bash on Windows included.
    Posix,
    /// `cmd.exe`.
    Cmd,
    /// PowerShell, where a quoted program needs the call operator `&`.
    PowerShell,
}

/// Quote the path of a program for the start of a command line that `shell`
/// will read.
///
/// A path that is plain for the shell (see `quote_arg`) and holds neither
/// `=` nor `,` is returned as it is. Any other is quoted the way `quote_arg`
/// quotes for that shell, and for PowerShell the call operator is put in
/// front, because a quoted string alone is a value there and not a command:
/// `& 'C:\Users\Example User\bin\tokendealer.exe'`.
///
/// For a POSIX shell a path that starts with a drive letter is first written
/// with forward slashes: it is a Windows path that Git Bash will read, and
/// Git Bash takes a backslash for an escape.
///
/// An empty path and a path that is not Unicode are [`crate::Error::Usage`],
/// and so is a path that `cmd.exe` cannot be given at all.
pub fn quote_program(exe: &Path, shell: Shell) -> Result<String> {
    let text = program_text(exe, shell)?;
    // In the place of the program two more characters are not safe bare:
    // cmd.exe ends the program's name at either, PowerShell cannot read a
    // comma there, and a POSIX shell takes `name=...` for an assignment.
    if is_plain(&text, shell) && !text.contains(['=', ',']) {
        return Ok(text);
    }
    let quoted = wrap(&text, shell)?;
    Ok(match shell {
        Shell::PowerShell => format!("& {quoted}"),
        Shell::Posix | Shell::Cmd => quoted,
    })
}

/// The path of a program as text for `shell`, before any quoting: checked to
/// be something a hook file can hold, and with forward slashes where
/// [`quote_program`] says so.
fn program_text(exe: &Path, shell: Shell) -> Result<String> {
    let Some(text) = exe.to_str() else {
        return Err(Error::Usage(format!(
            "the program path {} is not valid Unicode and cannot be written into a hook file",
            exe.display()
        )));
    };
    if text.is_empty() {
        let why = "the program path is empty and cannot be written into a hook file";
        return Err(Error::Usage(why.to_string()));
    }
    if shell == Shell::Posix && has_drive_letter(text) {
        Ok(text.replace('\\', "/"))
    } else {
        Ok(text.to_string())
    }
}

/// Whether a path starts with a drive letter and a separator, like `C:\` or
/// `C:/`: the mark of an absolute Windows path.
fn has_drive_letter(path: &str) -> bool {
    let mut chars = path.chars();
    let letter = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    letter && chars.next() == Some(':') && matches!(chars.next(), Some('/' | '\\'))
}

/// What [`shown_word`] shows on Windows in place of a path that no quoting
/// keeps safe in every shell there.
pub(super) const PLACEHOLDER: &str = "<path>";

/// Quote one argument for a command line that `shell` will read.
///
/// Plain text is returned as it is. What is plain depends on the shell:
///
/// - POSIX: `A-Z a-z 0-9 / . _ - : + = , @ %`.
/// - `cmd.exe`: `A-Z a-z 0-9 / \ . _ - : + = , @`.
/// - PowerShell: `A-Z a-z 0-9 / \ . _ - : + =`, unless the text starts with
///   `-` and holds a `.`.
///
/// Any other text is quoted. POSIX: single quotes, with each single quote
/// inside written as `'\''`. `cmd.exe`: double quotes; it has no way to carry
/// `"`, `%` or a line break inside them, and a backslash before the closing
/// quote would escape it, so such text is [`crate::Error::Usage`] rather than
/// passed on changed. PowerShell: single quotes, with each single quote inside
/// doubled, the typographic ones included, which PowerShell reads as quotes
/// too.
///
/// Empty text is never plain: left as it is, the argument would vanish from
/// the command line.
pub(super) fn quote_arg(text: &str, shell: Shell) -> Result<String> {
    if is_plain(text, shell) {
        Ok(text.to_string())
    } else {
        wrap(text, shell)
    }
}

/// A path, a program's or a directory's, as one word of a command line that
/// is shown to an assistant or a user to run: in the brief, an ask, a refusal
/// or a hint of `doctor`. This is the one place such a word is made, so that
/// a line cannot be quoted in two ways.
///
/// The word is written for the shell a person on this platform pastes into:
/// a POSIX shell, and `cmd.exe` when `windows` is set. It is quoted the way
/// `quote_arg` quotes, and also when it holds `=` or `,`, which are not
/// safe bare where the word is the program. So a directory named `$(…)` or
/// `it's` reaches the shell as that name and never as a command.
///
/// On Windows the line may be run by `cmd.exe`, by PowerShell, which Kiro
/// and Copilot use, or by Git Bash, which Claude Code may use. The last two
/// expand `$(…)`, `$name` and backticks inside double quotes, and `cmd.exe`
/// expands `%NAME%`. PowerShell also reads the typographic double quotes
/// U+201C to U+201E as quotes. No quoting is safe in all three, so a word
/// that holds `$`, a backtick, `%` or any character outside ASCII is shown
/// as `PLACEHOLDER`, and the person fills in the path. So is a word that ends
/// in a backslash, which a program reads as an escape of the closing quote.
/// `cmd.exe` cannot carry `"` or a line break inside quotes
/// either; such text is put in double quotes all the same, because no path
/// on Windows holds one.
pub fn shown_word(text: &str, windows: bool) -> String {
    if windows && (text.contains(['$', '`', '%']) || !text.is_ascii()) {
        return PLACEHOLDER.to_string();
    }
    // A program reads a backslash before the closing quote as an escaped
    // quote, so no quoting keeps such a path whole.
    if windows && text.ends_with('\\') {
        return PLACEHOLDER.to_string();
    }
    let shell = if windows { Shell::Cmd } else { Shell::Posix };
    let quoted = if text.contains(['=', ',']) {
        wrap(text, shell)
    } else {
        quote_arg(text, shell)
    };
    quoted.unwrap_or_else(|_| format!("\"{text}\""))
}

/// Whether text can stand in a command line of `shell` as it is and still be
/// read as one argument of exactly these characters.
fn is_plain(text: &str, shell: Shell) -> bool {
    if text.is_empty() || !text.chars().all(|c| is_plain_char(c, shell)) {
        return false;
    }
    // PowerShell takes `-name.rest` for a parameter and hands it on in two
    // pieces, `-name` and `.rest`.
    !(shell == Shell::PowerShell && text.starts_with('-') && text.contains('.'))
}

/// Whether a character means only itself to a shell, wherever it stands in an
/// argument.
fn is_plain_char(c: char, shell: Shell) -> bool {
    if c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ':' | '+' | '=') {
        return true;
    }
    match shell {
        // A backslash is not among them: it escapes the character after it.
        Shell::Posix => matches!(c, ',' | '@' | '%'),
        // A percent sign is not among them: it starts a variable.
        Shell::Cmd => matches!(c, '\\' | ',' | '@'),
        // Neither `,` nor `@`: at the start of an argument the one is an
        // error and the other reads a variable.
        Shell::PowerShell => c == '\\',
    }
}

/// Put text in the quotes of `shell`, so that the shell reads every character
/// of it as itself.
fn wrap(text: &str, shell: Shell) -> Result<String> {
    match shell {
        // Nothing is special inside single quotes, not even a backslash, so a
        // single quote is written by closing, escaping one and reopening.
        Shell::Posix => Ok(format!("'{}'", text.replace('\'', r"'\''"))),
        Shell::Cmd => wrap_for_cmd(text),
        Shell::PowerShell => Ok(wrap_for_powershell(text)),
    }
}

/// Wrap text in double quotes for `cmd.exe`. It has no way to write a double
/// quote inside them, expands `%NAME%` even there and ends the command at a
/// line break; and the program that gets the argument reads a backslash
/// before the closing quote as an escaped quote. All four are refused.
fn wrap_for_cmd(text: &str) -> Result<String> {
    if text.contains(['"', '%', '\r', '\n']) || text.ends_with('\\') {
        return Err(Error::Usage(format!(
            "`{text}` contains `\"`, `%` or a line break, or ends in a backslash, \
             and cannot be quoted for cmd.exe"
        )));
    }
    Ok(format!("\"{text}\""))
}

/// Wrap text in single quotes for PowerShell, where nothing inside them is
/// special but a quote, and a doubled quote stands for one.
fn wrap_for_powershell(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for c in text.chars() {
        if is_powershell_quote(c) {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

/// Whether PowerShell reads a character as a single quote: the ASCII one and
/// the four typographic ones, U+2018 to U+201B. Any of them would end a
/// quoted text early.
fn is_powershell_quote(c: char) -> bool {
    matches!(c, '\'' | '\u{2018}'..='\u{201b}')
}
