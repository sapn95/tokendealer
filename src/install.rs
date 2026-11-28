//! Writing the hook files of a client, carefully.
//!
//! These files belong to the user and to other tools. So `install` shows what
//! it would change before it changes anything, writes only where the file is
//! still what it showed, keeps a backup of every file it shares with others,
//! and leaves every entry that is not its own exactly as it was.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::clients::{ClientKind, FilePlan};
use crate::dealer::World;
use crate::error::{Error, Result};
use crate::time::Unix;

/// The most a hook or settings file may hold to be read as text. These files
/// are a few kilobytes; the limit keeps a huge or endless file out of memory.
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;

/// The most line pairs [`diff`] compares one by one. Above it the comparison
/// table would take too much memory and time for a preview.
const MAX_DIFF_CELLS: usize = 4_000_000;

/// The unchanged lines a diff shows on each side of a change.
const CONTEXT: usize = 3;

/// The most symbolic links [`real_path`] follows from one path. A longer
/// chain is taken for a loop.
const MAX_LINK_HOPS: usize = 16;

/// The most backups of one file that one second may hold. Nobody changes a
/// settings file this often by hand; the bound keeps a loop gone wrong from
/// filling a directory.
const MAX_BACKUPS_PER_SECOND: u32 = 100;

/// What a hidden value is printed as. It is valid JSON, so a masked line
/// still reads as a line of the file, and it has no length to guess from.
const HIDDEN: &str = "\"…\"";

/// What is printed for a line whose masked form is missing; see
/// [`shown_edits`].
const HIDDEN_LINE: &str = "…\n";

/// The member of a settings file whose object holds variables for the
/// client, tokens among them.
const ENV_MEMBER: &str = "env";

/// The member of a settings file that holds a command line printing an API
/// key.
const API_KEY_HELPER_MEMBER: &str = "apiKeyHelper";

/// The member of a settings file whose object holds the status line, and the
/// member of that object with its command line. A command line can carry a
/// token, and tokendealer's own carries the one it replaced.
const STATUS_LINE_MEMBER: &str = "statusLine";
const STATUS_COMMAND_MEMBER: &str = "command";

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

/// What became of one planned file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The file, as the plan named it.
    pub path: PathBuf,
    /// Whether it was written or removed.
    pub changed: bool,
    /// Where the previous content was kept, if a backup was made.
    pub backup: Option<PathBuf>,
}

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
    let path = client_dir
        .join("skills")
        .join(COMMAND_NAME)
        .join("SKILL.md");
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

/// The `/td` command file in `client_dir` when it is there and belongs to
/// someone else, which [`command_plan`] leaves alone.
pub fn foreign_command(client_dir: &Path) -> Result<Option<PathBuf>> {
    let path = client_dir
        .join("skills")
        .join(COMMAND_NAME)
        .join("SKILL.md");
    let foreign = match read_text(&path) {
        Ok(text) => text.is_some_and(|text| !is_our_command(&text)),
        Err(_) => true,
    };
    Ok(foreign.then_some(path))
}

/// The `/td` command files of `client` that belong to someone else.
pub fn foreign_commands(world: &World, client: ClientKind) -> Result<Vec<PathBuf>> {
    let adapter = (world.clients)(client);
    let mut found = Vec::new();
    for dir in adapter.client_dirs(world.config, &world.dirs.home) {
        found.extend(foreign_command(&dir)?);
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
fn command_file(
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
    // The program stands in inline code of a Markdown file, which a backtick
    // ends and a line break cuts in two.
    if exe.to_string_lossy().contains(['`', '\n', '\r']) {
        return Err(Error::Usage(format!(
            "the program path {} holds a backtick or a line break and cannot be written into \
             the /{COMMAND_NAME} command; install tokendealer in another directory",
            exe.display()
        )));
    }
    let program = quote_program(exe, shell)?;
    let names = if profiles.is_empty() {
        "none is configured yet".to_string()
    } else {
        profiles.join(", ")
    };
    // A program that had to be quoted would need quoting in YAML as well, and
    // whether Claude Code matches a rule on a quoted command is not known:
    // such a file goes without the rule, and the client asks once.
    let plain = program == exe.display().to_string();
    let extra = if client == ClientKind::ClaudeCode && plain {
        format!(
            "argument-hint: \"[<profile> | unset]\"\nallowed-tools: Bash({program} status), \
             Bash({program} profile set:*), Bash({program} profile unset:*)\n"
        )
    } else {
        String::new()
    };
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
    let Some((program, arguments)) = split_program(command) else {
        return false;
    };
    // Both separators count on every system: the file may come from another one.
    let name = program.rsplit(['/', '\\']).next().unwrap_or(&program);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    let first_argument = arguments.split_whitespace().next();
    name == "tokendealer" && matches!(first_argument, Some("hook" | "statusline"))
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

/// Quote the path of a program for the start of a command line that `shell`
/// will read.
///
/// A path that is plain for the shell (see [`quote_arg`]) and holds neither
/// `=` nor `,` is returned as it is. Any other is quoted the way [`quote_arg`]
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
pub const PLACEHOLDER: &str = "<path>";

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
pub fn quote_arg(text: &str, shell: Shell) -> Result<String> {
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
/// [`quote_arg`] quotes, and also when it holds `=` or `,`, which are not
/// safe bare where the word is the program. So a directory named `$(…)` or
/// `it's` reaches the shell as that name and never as a command.
///
/// On Windows the line may be run by `cmd.exe`, by PowerShell, which Kiro
/// and Copilot use, or by Git Bash, which Claude Code may use. The last two
/// expand `$(…)`, `$name` and backticks inside double quotes, and `cmd.exe`
/// expands `%NAME%`. PowerShell also reads the typographic double quotes
/// U+201C to U+201E as quotes. No quoting is safe in all three, so a word
/// that holds `$`, a backtick, `%` or any character outside ASCII is shown
/// as [`PLACEHOLDER`], and the person fills in the path. `cmd.exe` cannot carry `"` or a line break inside quotes
/// either; such text is put in double quotes all the same, because no path
/// on Windows holds one.
pub fn shown_word(text: &str, windows: bool) -> String {
    if windows && (text.contains(['$', '`', '%']) || !text.is_ascii()) {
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

/// Text as base64url without padding (RFC 4648 section 5). The result is made
/// of `A-Z a-z 0-9 - _` only, which every [`Shell`] reads as it is: this is
/// how a status line command is carried through a command line without any
/// quoting.
pub fn b64_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len().div_ceil(3) * 4);
    for group in text.as_bytes().chunks(3) {
        let mut bits = 0u32;
        for &byte in group {
            bits = (bits << 8) | u32::from(byte);
        }
        // Three bytes side by side are 24 bits; a short last group is filled
        // up with zero bits.
        bits <<= 8 * (3 - group.len());
        // The 24 bits are four characters of six bits. A short group ends
        // after the last character that carries bits of the text.
        let sixes = [18, 12, 6, 0].map(|shift| ((bits >> shift) & 63) as u8);
        encoded.extend(sixes.iter().take(group.len() + 1).map(|&six| b64_char(six)));
    }
    encoded
}

/// The text that [`b64_encode`] wrote. `None` for anything it cannot have
/// written: a character outside the alphabet (padding included), a length
/// that no text encodes to, and bytes that are not UTF-8. The input comes
/// from a command line, so nothing about it is taken for granted.
pub fn b64_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for group in text.as_bytes().chunks(4) {
        // One character alone carries six bits, which is less than a byte.
        if group.len() == 1 {
            return None;
        }
        let mut bits = 0u32;
        for &character in group {
            bits = (bits << 6) | u32::from(b64_value(character)?);
        }
        // Filled up to 24 bits, the group reads as three bytes, of which a
        // short group carries one fewer than it has characters.
        bits <<= 6 * (4 - group.len());
        let three = bits.to_be_bytes();
        bytes.extend(three.iter().skip(1).take(group.len() - 1));
    }
    String::from_utf8(bytes).ok()
}

/// The base64url character for a value of six bits.
fn b64_char(six: u8) -> char {
    let byte = match six {
        0..=25 => b'A' + six,
        26..=51 => b'a' + (six - 26),
        52..=61 => b'0' + (six - 52),
        62 => b'-',
        _ => b'_',
    };
    char::from(byte)
}

/// The six bits a base64url character stands for; `None` for any other byte.
fn b64_value(character: u8) -> Option<u8> {
    match character {
        b'A'..=b'Z' => Some(character - b'A'),
        b'a'..=b'z' => Some(character - b'a' + 26),
        b'0'..=b'9' => Some(character - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

/// Read a text file. A missing file is `Ok(None)`.
pub fn read_text(path: &Path) -> Result<Option<String>> {
    // One byte more than allowed is enough to tell that the file is too long.
    let Some(bytes) = read_up_to(path, MAX_TEXT_BYTES.saturating_add(1))? else {
        return Ok(None);
    };
    if bytes.len() > MAX_TEXT_BYTES {
        return Err(invalid(path, format!("longer than {MAX_TEXT_BYTES} bytes")));
    }
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Some(text)),
        Err(_) => Err(invalid(path, "not UTF-8 text".to_string())),
    }
}

/// The first `limit` bytes of a file, or `None` when there is no such file.
/// Every read of a user's file goes through here, so none is unbounded.
fn read_up_to(path: &Path, limit: usize) -> Result<Option<Vec<u8>>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(Error::io(path, source)),
    };
    let limit = u64::try_from(limit).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|source| Error::io(path, source))?;
    Ok(Some(bytes))
}

/// An error for a file that can be read but not used, naming the file.
fn invalid(path: &Path, why: String) -> Error {
    Error::io(path, io::Error::new(io::ErrorKind::InvalidData, why))
}

/// What `apply` would do, for the user to read: the path, the purpose, and a
/// line diff between the content the plan was made from and the planned one.
/// The first line says `(new file)` when there was none, `(removed)` when the
/// file goes, and `(unchanged)`, with no diff after it, when nothing would
/// happen. The text always ends with a newline.
///
/// Nothing is read here: the plan carries what the file held, and `apply`
/// refuses when that is no longer true.
///
/// Of a file that stays, only the lines that change and three lines around
/// each change are shown; see [`diff`]. A settings file holds more than
/// hooks, and what stands at its head or its tail is nobody's business.
///
/// A value that may be a secret is not shown even where it stands next to a
/// change or on a changed line: every line is printed as [`masked`] has it.
/// A preview ends up in a terminal's scrollback and in the transcript of an
/// assistant that ran `install`. Only the printed text is changed; the plan,
/// and so the file, keep every value.
pub fn preview(plan: &FilePlan) -> String {
    let (path, what) = (plan.path.display(), &plan.what);
    let new = plan.content.as_str();
    match plan.before.as_deref() {
        Some(old) if is_removal(plan) => {
            format!("{path}: {what} (removed)\n{}", masked_diff(old, ""))
        }
        Some(old) if old != new => format!("{path}: {what}\n{}", masked_diff(old, new)),
        None if !is_removal(plan) => {
            format!("{path}: {what} (new file)\n{}", masked_diff("", new))
        }
        // The content is already in place, or there is nothing to remove.
        _ => format!("{path}: {what} (unchanged)\n"),
    }
}

/// Whether a plan asks for its file to be deleted. An adapter says so with
/// empty content and no backup: only a file that is ours alone goes without a
/// backup, and such a file is never meant to stay behind empty.
fn is_removal(plan: &FilePlan) -> bool {
    plan.content.is_empty() && !plan.backup
}

/// What a diff does with one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// The line is in both texts.
    Keep,
    /// The line is in the old text only.
    Remove,
    /// The line is in the new text only.
    Add,
}

impl Mark {
    /// The two characters a line of this kind starts with.
    fn prefix(self) -> &'static str {
        match self {
            Self::Keep => "  ",
            Self::Remove => "- ",
            Self::Add => "+ ",
        }
    }
}

/// One line of a diff: what happens to it, and the line with its line ending.
type Edit<'a> = (Mark, &'a str);

/// A line diff in the unified style without hunk headers: unchanged lines
/// start with two spaces, removed ones with `- `, added ones with `+ `.
///
/// Of the unchanged lines only the three before and the three after a change
/// are shown, and a `  ...` line stands wherever others were left out. The
/// head and the tail of a text are context of nothing, so they never show
/// unless a change is that near: these are settings files, and they hold
/// values that are nobody's business. Texts that do not differ show as the
/// one `  ...` line.
pub fn diff(old: &str, new: &str) -> String {
    render(&edits(&lines(old), &lines(new)))
}

/// The lines of a text, each with its line ending, so that a changed or
/// missing ending is a change.
fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// What turns the lines `old` into the lines `new`: compared line by line
/// while the comparison table stays within [`MAX_DIFF_CELLS`], and all of
/// the old for all of the new above that.
fn edits<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Edit<'a>> {
    if old.len().saturating_mul(new.len()) > MAX_DIFF_CELLS {
        replace_all(old, new)
    } else {
        edit_script(old, new)
    }
}

/// The [`diff`] of two texts with every line printed as [`masked`] has it.
/// The texts are compared as they are, so a line is kept, removed or added
/// by what it really holds, and only then is each line replaced by its
/// masked form. Compared the other way round, two lines that differ in a
/// hidden value alone would show as unchanged.
fn masked_diff(old: &str, new: &str) -> String {
    let (old_shown, new_shown) = (masked(old), masked(new));
    let edits = edits(&lines(old), &lines(new));
    render(&shown_edits(&edits, &lines(&old_shown), &lines(&new_shown)))
}

/// The edits of a diff with each line replaced by the line that stands at
/// its place in the masked texts: a removed line is the next one of `old`,
/// an added line the next one of `new`, and a kept line is the next one of
/// both. [`masked`] keeps every line break, so the masked texts have a line
/// for every edit; should one be missing all the same, [`HIDDEN_LINE`]
/// stands in for it and never the line as the file has it.
fn shown_edits<'a>(edits: &[Edit], old: &[&'a str], new: &[&'a str]) -> Vec<Edit<'a>> {
    let (mut old, mut new) = (old.iter().copied(), new.iter().copied());
    let shown = |(mark, line): &Edit| {
        let masked = match mark {
            Mark::Keep => kept_line(line, old.next(), new.next()),
            Mark::Remove => old.next(),
            Mark::Add => new.next(),
        };
        (*mark, masked.unwrap_or(HIDDEN_LINE))
    };
    edits.iter().map(shown).collect()
}

/// The masked form of a line both texts hold. The same line can stand inside
/// an `env` object in one text and outside it in the other; the form that
/// hides something is then the one to print. `None` when either is missing.
fn kept_line<'a>(line: &str, old: Option<&'a str>, new: Option<&'a str>) -> Option<&'a str> {
    let (old, new) = (old?, new?);
    Some(if old == line { new } else { old })
}

/// The text of a settings file with the values hidden that may be secrets:
/// every JSON text that is a value inside an object named `env`, however
/// deep inside it, the text that is the value of `apiKeyHelper`, and the
/// text that is the `command` of the `statusLine` object. Each is written as
/// [`HIDDEN`]. Claude Code keeps tokens for other services in `env`, and
/// `apiKeyHelper` and a status line command are command lines that may carry
/// one; tokendealer's own status line command carries the command it
/// replaced, encoded.
///
/// Keys, numbers and everything outside those two members stay as they are,
/// and so does every line break: the masked text has the lines of the
/// original, one for one, which is what lets a diff print the one for the
/// other. The text is read character by character and never parsed as a
/// whole, so a file in any layout, on one line or many, is masked the same
/// way, and a text that is not JSON at all is at worst hidden in places.
fn masked(text: &str) -> String {
    let mut scan = Scan::default();
    let mut shown = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '"' {
            let (literal, after) = split_literal(rest);
            shown.push_str(&scan.text(literal));
            rest = after;
        } else {
            scan.mark(c);
            shown.push(c);
            rest = rest.get(c.len_utf8()..).unwrap_or_default();
        }
    }
    shown
}

/// A JSON text at the start of `text`, quotes included, and what follows it.
/// `text` starts with the opening quote. A backslash takes the character
/// behind it along, so an escaped quote does not end the text. A text that
/// never ends reaches to the end.
fn split_literal(text: &str) -> (&str, &str) {
    let mut escaped = false;
    for (index, c) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            // The quote is one byte long, so the text ends right behind it.
            return text.split_at_checked(index + 1).unwrap_or((text, ""));
        }
    }
    (text, "")
}

/// Which member of an object [`masked`] stands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Member {
    /// None yet: the next text is a key.
    Awaited,
    /// `env`.
    Env,
    /// `apiKeyHelper`.
    ApiKeyHelper,
    /// `statusLine`.
    StatusLine,
    /// `command` in the object of `statusLine`.
    StatusCommand,
    /// Any other member, or an element of a list.
    Other,
}

/// What [`masked`] knows about one `{` or `[` that is still open.
#[derive(Debug, Clone, Copy)]
struct Open {
    /// Whether every text in here is a value to hide: this is an `env`
    /// object, or something inside one.
    hidden: bool,
    /// Whether this is an object, where a text can be a key.
    object: bool,
    /// Whether this is the object of a `statusLine` member.
    status_line: bool,
    /// The member the scan stands in.
    member: Member,
}

/// Where [`masked`] stands in a JSON document: everything that is open, the
/// innermost last.
#[derive(Debug, Default)]
struct Scan {
    /// The open objects and lists.
    open: Vec<Open>,
}

impl Scan {
    /// Take note of a character that stands outside a JSON text. Braces and
    /// brackets open and close; a comma in an object means that a key comes
    /// next. Nothing else matters for what is hidden.
    fn mark(&mut self, c: char) {
        match c {
            '{' => self.open(true),
            '[' => self.open(false),
            '}' | ']' => {
                self.open.pop();
            }
            ',' => {
                if let Some(open) = self.open.last_mut().filter(|open| open.object) {
                    open.member = Member::Awaited;
                }
            }
            _ => {}
        }
    }

    /// Take note of an opening brace (`object`) or bracket. What it opens is
    /// hidden when it stands inside something hidden, or is the object of an
    /// `env` member.
    fn open(&mut self, object: bool) {
        let outer = self.open.last();
        let hidden = outer.is_some_and(|outer| outer.hidden)
            || (object && outer.is_some_and(|outer| outer.member == Member::Env));
        let status_line = object && outer.is_some_and(|outer| outer.member == Member::StatusLine);
        let member = if object {
            Member::Awaited
        } else {
            Member::Other
        };
        self.open.push(Open {
            hidden,
            object,
            status_line,
            member,
        });
    }

    /// What is printed for the JSON text `literal`, quotes included: itself
    /// when it is a key or a value nobody needs to hide, and what
    /// [`hidden_text`] makes of it when it is a value inside `env` or the
    /// value of `apiKeyHelper` or of a status line's `command`. A key is
    /// remembered as the member the scan now stands in.
    fn text(&mut self, literal: &str) -> String {
        let Some(open) = self.open.last_mut() else {
            return literal.to_string();
        };
        if open.member == Member::Awaited {
            open.member = member_named(literal, open.status_line);
            return literal.to_string();
        }
        let secret = matches!(open.member, Member::ApiKeyHelper | Member::StatusCommand);
        if open.hidden || secret {
            hidden_text(literal)
        } else {
            literal.to_string()
        }
    }
}

/// The member a key names; `in_status_line` says whether the key stands in
/// the object of `statusLine`. The key is read as JSON reads it, so that an
/// escape in its spelling does not make `env` another word. A key that
/// cannot be read is some other member.
fn member_named(literal: &str, in_status_line: bool) -> Member {
    match serde_json::from_str::<String>(literal).as_deref() {
        Ok(STATUS_COMMAND_MEMBER) if in_status_line => Member::StatusCommand,
        Ok(ENV_MEMBER) => Member::Env,
        Ok(API_KEY_HELPER_MEMBER) => Member::ApiKeyHelper,
        Ok(STATUS_LINE_MEMBER) => Member::StatusLine,
        _ => Member::Other,
    }
}

/// [`HIDDEN`] in place of the JSON text `literal`, followed by as many line
/// breaks as the text held. Valid JSON has none inside a text; a broken
/// file may, and the lines must still be counted the same.
fn hidden_text(literal: &str) -> String {
    let breaks = literal.matches('\n').count();
    format!("{HIDDEN}{}", "\n".repeat(breaks))
}

/// The diff of last resort for texts too long to compare line by line: all of
/// the old text goes, all of the new text comes.
fn replace_all<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Edit<'a>> {
    let removed = old.iter().map(|&line| (Mark::Remove, line));
    let added = new.iter().map(|&line| (Mark::Add, line));
    removed.chain(added).collect()
}

/// The shortest way from `old` to `new` in whole lines: everything on a
/// longest common subsequence is kept, and where the texts differ the old
/// lines are removed before the new ones are added.
fn edit_script<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Edit<'a>> {
    let common = CommonLengths::of(old, new);
    let mut edits = Vec::with_capacity(old.len().max(new.len()));
    let (mut o, mut n) = (0, 0);
    loop {
        match (old.get(o), new.get(n)) {
            (Some(&line), Some(&other)) if line == other => {
                edits.push((Mark::Keep, line));
                o += 1;
                n += 1;
            }
            // Removing costs nothing here: what follows the old line has as
            // much in common with the new text as what follows the new line.
            (Some(&line), Some(_)) if common.at(o + 1, n) >= common.at(o, n + 1) => {
                edits.push((Mark::Remove, line));
                o += 1;
            }
            (Some(&line), None) => {
                edits.push((Mark::Remove, line));
                o += 1;
            }
            (_, Some(&line)) => {
                edits.push((Mark::Add, line));
                n += 1;
            }
            (None, None) => return edits,
        }
    }
}

/// For every position in two texts, how many lines the rest of the one has in
/// common with the rest of the other, in order: the table of the longest
/// common subsequence. Kept in one flat vector; a position past the end of
/// either text has nothing in common with anything.
struct CommonLengths {
    /// One row per old line and one more, each `width` cells long.
    cells: Vec<u32>,
    /// The number of new lines, plus one.
    width: usize,
}

impl CommonLengths {
    /// Fill the table from the last lines backwards, each cell from the three
    /// after it.
    fn of(old: &[&str], new: &[&str]) -> Self {
        let width = new.len() + 1;
        let mut table = Self {
            cells: vec![0; (old.len() + 1) * width],
            width,
        };
        for (o, line) in old.iter().enumerate().rev() {
            for (n, other) in new.iter().enumerate().rev() {
                let length = if line == other {
                    table.at(o + 1, n + 1) + 1
                } else {
                    table.at(o + 1, n).max(table.at(o, n + 1))
                };
                table.set(o, n, length);
            }
        }
        table
    }

    /// The common length from old line `o` and new line `n` onwards.
    fn at(&self, o: usize, n: usize) -> u32 {
        self.cells.get(o * self.width + n).copied().unwrap_or(0)
    }

    /// Record the common length from old line `o` and new line `n` onwards.
    fn set(&mut self, o: usize, n: usize, length: u32) {
        if let Some(cell) = self.cells.get_mut(o * self.width + n) {
            *cell = length;
        }
    }
}

/// Write a diff as text: every changed line, and of each run of unchanged
/// lines only what is context of a change; see [`push_context`].
fn render(edits: &[Edit]) -> String {
    let runs: Vec<&[Edit]> = edits
        .chunk_by(|(mark, _), (next, _)| mark == next)
        .collect();
    let last = runs.len().saturating_sub(1);
    let mut text = String::new();
    for (index, run) in runs.iter().enumerate() {
        let unchanged = run.first().is_some_and(|(mark, _)| *mark == Mark::Keep);
        if unchanged {
            // Runs alternate, so every run but the first follows a change
            // and every run but the last comes before one.
            push_context(&mut text, run, index > 0, index < last);
        } else {
            run.iter().for_each(|edit| push_line(&mut text, *edit));
        }
    }
    text
}

/// Write what a run of unchanged lines contributes to a diff: its first
/// [`CONTEXT`] lines when a change stands right before it, its last
/// [`CONTEXT`] lines when a change follows, and one `  ...` line in place of
/// the lines between or beside them. A run short enough to be context all
/// through is written whole.
fn push_context(text: &mut String, run: &[Edit], after_change: bool, before_change: bool) {
    let head = if after_change { CONTEXT } else { 0 };
    let tail = if before_change { CONTEXT } else { 0 };
    if run.len() <= head + tail {
        run.iter().for_each(|edit| push_line(text, *edit));
        return;
    }
    let (first, last) = (run.iter().take(head), run.iter().skip(run.len() - tail));
    first.for_each(|edit| push_line(text, *edit));
    text.push_str("  ...\n");
    last.for_each(|edit| push_line(text, *edit));
}

/// Write one line of a diff. Control characters are spelled out (`\r`,
/// `\u{1b}`): the file's content is not ours, so it must not steer the
/// terminal, and a line that differs only in its ending should show why. A
/// line without an ending is followed by the note other diff tools use.
fn push_line(text: &mut String, (mark, line): Edit) {
    let (content, ended) = match line.strip_suffix('\n') {
        Some(content) => (content, true),
        None => (line, false),
    };
    text.push_str(mark.prefix());
    for c in content.chars() {
        if c.is_control() && c != '\t' {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text.push('\n');
    if !ended {
        text.push_str("\\ No newline at end of file\n");
    }
}

/// Carry out one planned file.
///
/// - The file must still hold what the plan was made from, `plan.before`,
///   where `None` means that there is no file. Otherwise nothing is touched
///   and the answer is [`crate::Error::Io`]: a change made between preview and
///   apply is not ours to overwrite. The comparison comes right before the
///   write, which narrows the gap to an instant but cannot close it.
/// - A plan with empty content and without a backup means "delete this
///   file": it is removed if it is there, and `changed` says whether it was.
/// - A file that already has the planned content is left untouched.
/// - Otherwise the new content is written to a temporary file in the same
///   directory and renamed into place, with the permissions of the file it
///   replaces. Parent directories are created. With `plan.backup` the
///   previous content is first kept next to the file as
///   `<name>.tokendealer-backup-<unix time>`, or with `.1`, `.2` and so on
///   behind that while a backup of the same second has the name: no backup
///   is ever written over.
///
/// A symbolic link is followed: what is compared, backed up and replaced is
/// the file it leads to, and the link stays a link. Only a removal takes the
/// path as it is named and deletes the link, not what it points at.
pub fn apply(plan: &FilePlan, now: Unix) -> Result<Outcome> {
    let real = real_path(&plan.path)?;
    require_as_planned(plan, &real)?;
    let before = plan.before.as_deref();
    let outcome = |changed, backup| Outcome {
        path: plan.path.clone(),
        changed,
        backup,
    };
    if is_removal(plan) {
        if before.is_some() {
            fs::remove_file(&plan.path).map_err(|source| Error::io(&plan.path, source))?;
            remove_command_dir(&plan.path);
        }
        return Ok(outcome(before.is_some(), None));
    }
    if before == Some(plan.content.as_str()) {
        return Ok(outcome(false, None));
    }
    let backup = match before {
        Some(old) if plan.backup => Some(back_up(&real, old, now)?),
        _ => None,
    };
    replace(&real, &plan.content)?;
    Ok(outcome(true, backup))
}

/// After the command file is gone, its folder `skills/td` goes too, so that
/// no client lists an empty command. Only an empty folder is removed, and a
/// failure leaves it: the command is gone either way.
fn remove_command_dir(file: &Path) {
    let Some(dir) = file.parent() else {
        return;
    };
    let is_command = file.file_name().is_some_and(|name| name == "SKILL.md")
        && dir.file_name().is_some_and(|name| name == COMMAND_NAME);
    if is_command {
        let _ = fs::remove_dir(dir);
    }
}

/// The file a path leads to: the path itself, or what its symbolic link
/// points at, link after link. Users keep settings files in a repository of
/// their own and link them into place; a rename onto the link would cut that
/// tie, so every write goes to the real file. Only the last component is
/// looked at, the system follows links in the directories above it.
fn real_path(path: &Path) -> Result<PathBuf> {
    let mut real = path.to_path_buf();
    for _ in 0..MAX_LINK_HOPS {
        // Whatever cannot be read as a link is not one: a file, or nothing yet.
        let Ok(target) = fs::read_link(&real) else {
            return Ok(real);
        };
        // A relative target starts at the directory the link is in.
        real = match real.parent() {
            Some(dir) => dir.join(target),
            None => target,
        };
    }
    let source = io::Error::new(io::ErrorKind::InvalidInput, "too many symbolic links");
    Err(Error::io(path, source))
}

/// Refuse to go on when the file at `real` does not hold what the plan was
/// made from. The error names the path of the plan, the one the user knows.
fn require_as_planned(plan: &FilePlan, real: &Path) -> Result<()> {
    let planned_from = plan.before.as_deref().map(str::as_bytes);
    // One byte more than expected is enough to tell a longer file apart.
    let limit = planned_from.map_or(0, <[u8]>::len).saturating_add(1);
    if read_up_to(real, limit)?.as_deref() == planned_from {
        return Ok(());
    }
    let why = "changed since the plan was made; nothing was written, run the command again";
    Err(Error::io(&plan.path, io::Error::other(why)))
}

/// Keep `content`, which is what the file at `path` holds, next to it and
/// return where; [`new_backup`] names the file. The bytes are those `apply`
/// has just compared with the file, so they need no second read.
fn back_up(path: &Path, content: &str, now: Unix) -> Result<PathBuf> {
    let (backup, mut file) = new_backup(path, now)?;
    let failed = |source| Error::io(&backup, source);
    file.write_all(content.as_bytes()).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    Ok(backup)
}

/// Create the backup file for the file at `path` under the first name that
/// is free: `<name>.tokendealer-backup-<unix time>`, and when a backup of
/// the same second has that name, the same with `.1`, `.2` and so on behind
/// it. An install and its removal can follow each other within one second,
/// and neither may fail over the name of a backup or write over an older
/// one.
fn new_backup(path: &Path, now: Unix) -> Result<(PathBuf, fs::File)> {
    let numbered = (1..MAX_BACKUPS_PER_SECOND).map(|count| format!(".{count}"));
    for suffix in std::iter::once(String::new()).chain(numbered) {
        let backup = sibling(path, &format!(".tokendealer-backup-{now}{suffix}"))?;
        match create_private(&backup) {
            Ok(file) => return Ok((backup, file)),
            Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {}
            Err(source) => return Err(Error::io(&backup, source)),
        }
    }
    let why = "too many backups of this file from one second";
    let source = io::Error::new(io::ErrorKind::AlreadyExists, why);
    Err(Error::io(path, source))
}

/// Create a file for a backup. It must not exist yet: a backup made earlier
/// in the same second holds older content, and writing over it would lose
/// exactly that; [`new_backup`] then tries the next name. On Unix only its owner may read it, whatever the original
/// allowed, because a settings file can hold a token. Windows has no such
/// mode; there the file gets the access rules of its directory.
fn create_private(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Put `content` in place of the file at `path` in one step, so that a client
/// reading the file at that moment sees the old or the new content and never
/// half of one.
fn replace(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|source| Error::io(parent, source))?;
    }
    // In the same directory, because a rename across file systems is a copy.
    let temporary = sibling(path, &format!(".tokendealer-tmp-{}", std::process::id()))?;
    let done = write_new(&temporary, content, path)
        .and_then(|()| fs::rename(&temporary, path).map_err(|source| Error::io(path, source)));
    if done.is_err() {
        // Best effort: the error that is reported is the one that stopped us.
        let _ = fs::remove_file(&temporary);
    }
    done
}

/// Create the temporary file with `content`, flushed to disk. It takes the
/// permissions of the file it is about to replace before anything is written,
/// so a settings file that only its owner may read stays that way.
fn write_new(temporary: &Path, content: &str, replaces: &Path) -> Result<()> {
    let failed = |source| Error::io(temporary, source);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temporary)
        .map_err(failed)?;
    if let Ok(existing) = fs::metadata(replaces) {
        file.set_permissions(existing.permissions())
            .map_err(failed)?;
    }
    file.write_all(content.as_bytes()).map_err(failed)?;
    file.sync_all().map_err(failed)
}

/// The path of a file next to `path`: its name with `suffix` appended.
fn sibling(path: &Path, suffix: &str) -> Result<PathBuf> {
    let Some(name) = path.file_name() else {
        let source = io::Error::new(io::ErrorKind::InvalidInput, "not the path of a file");
        return Err(Error::io(path, source));
    };
    let mut name = name.to_os_string();
    name.push(suffix);
    Ok(path.with_file_name(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clients::{
        Client, Decision, Event, EventKind, ExecPlan, HookOutput, RunMode, SourceCtx,
    };
    use crate::config::{Config, Pot, Settings, VERSION};
    use crate::paths::{Dirs, Env};
    use crate::quota::Reading;
    use crate::store::Store;

    /// A time `apply` can be told it is.
    const NOW: Unix = 1_800_000_000;

    /// Every shell a command line can be written for.
    const SHELLS: [Shell; 3] = [Shell::Posix, Shell::Cmd, Shell::PowerShell];

    /// A plan to turn `before` into `content` at `path`, for a file that is
    /// shared with others and so gets a backup.
    fn plan(path: &Path, before: Option<&str>, content: &str) -> FilePlan {
        FilePlan {
            path: path.to_path_buf(),
            content: content.to_string(),
            what: "hooks for Example".to_string(),
            before: before.map(str::to_string),
            backup: true,
        }
    }

    /// A plan to delete the file at `path`, which is ours alone and held
    /// `before` when the plan was made.
    fn removal(path: &Path, before: Option<&str>) -> FilePlan {
        FilePlan {
            backup: false,
            ..plan(path, before, "")
        }
    }

    /// A plan to replace `old` with `new` in a file that is ours alone, so
    /// that no backup is asked for.
    fn own_file(path: &Path, old: &str, new: &str) -> FilePlan {
        FilePlan {
            backup: false,
            ..plan(path, Some(old), new)
        }
    }

    /// The names of the entries of a directory, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// `count` numbered lines, each with a line ending.
    fn numbered(count: usize) -> Vec<String> {
        (1..=count).map(|n| format!("line {n}\n")).collect()
    }

    /// Lines as a diff shows them when all carry the same mark.
    fn marked(prefix: &str, lines: &[String]) -> String {
        lines.iter().map(|line| format!("{prefix}{line}")).collect()
    }

    /// Whether a result is the error a refused command line gets.
    fn is_usage_error(result: &Result<String>) -> bool {
        matches!(result, Err(Error::Usage(_)))
    }

    /// Whether a result is an I/O error that names `path`.
    fn is_io_error_at<T>(result: &Result<T>, path: &Path) -> bool {
        matches!(result, Err(Error::Io { path: named, .. }) if named == path)
    }

    /// ASCII text of exactly `len` bytes, different for every length.
    fn text_of(len: usize) -> String {
        let text: String = (0..len)
            .map(|at| char::from(b'!' + ((at * 7 + len) % 94) as u8))
            .collect();
        assert_eq!(text.len(), len);
        text
    }

    /// An adapter that plans one file from exactly what it is handed, so that
    /// a test can see what `plans` passed on. Everything else about it is as
    /// plain as the trait allows.
    struct Echo;

    impl Client for Echo {
        fn client_dirs(&self, _config: &Config, _home: &Path) -> Vec<PathBuf> {
            Vec::new()
        }

        fn kind(&self) -> ClientKind {
            ClientKind::Kiro
        }

        fn program(&self) -> &'static str {
            "example-client"
        }

        fn account_env(&self) -> &'static [&'static str] {
            &[]
        }

        fn session_env(&self) -> Option<&'static str> {
            None
        }

        fn owns_session(&self, _: &Pot, _: Env, _: &Path) -> bool {
            true
        }

        fn parse_event(&self, _: Option<&str>, _: &str) -> Result<Event> {
            Err(Error::Client("the example client has no events".into()))
        }

        fn can_block(&self, _: EventKind) -> bool {
            false
        }

        fn render(&self, _: &Event, _: &Decision) -> HookOutput {
            HookOutput::default()
        }

        fn read_usage(&self, _: &Pot, _: &SourceCtx) -> Result<Option<Reading>> {
            Ok(None)
        }

        fn usage_command(&self, _: &Pot, _: &Path) -> Option<ExecPlan> {
            None
        }

        fn absorb_usage(&self, _: &Pot, _: &str, _: &SourceCtx) -> Result<Option<Reading>> {
            Ok(None)
        }

        fn exec_plan(&self, _: &Pot, _: RunMode, _: &str, _: &Path) -> ExecPlan {
            ExecPlan::default()
        }

        fn install_plan(
            &self,
            config: &Config,
            exe: &Path,
            home: &Path,
            remove: bool,
        ) -> Result<Vec<FilePlan>> {
            Ok(vec![FilePlan {
                path: home.join("example-hooks.json"),
                content: format!("{}\n", exe.display()),
                what: format!("{} pots, remove {remove}", config.pots.len()),
                before: None,
                backup: false,
            }])
        }
    }

    /// The adapter of every client in the worlds of these tests.
    fn echo(_: ClientKind) -> &'static dyn Client {
        &Echo
    }

    /// What `plans` returns in a world without pots whose home is `home` and
    /// whose only adapter is [`Echo`].
    fn echoed_plan(home: &Path, exe: &Path, remove: bool) -> FilePlan {
        let config = Config {
            version: VERSION,
            settings: Settings::default(),
            profiles: Vec::new(),
            pots: Vec::new(),
        };
        let dirs = Dirs {
            home: home.to_path_buf(),
            config_file: home.join("config.toml"),
            state_dir: home.join("state"),
        };
        let store = Store::open(&dirs.state_dir).unwrap();
        let world = World {
            config: &config,
            store: &store,
            dirs: &dirs,
            env: &|_| None,
            clients: echo,
            program: "tokendealer",
            max_bytes: None,
            now: NOW,
        };
        let mut planned = plans(&world, ClientKind::Kiro, exe, remove).unwrap();
        assert_eq!(planned.len(), 1);
        planned.remove(0)
    }

    // plans

    #[test]
    fn plans_are_asked_of_the_adapter_the_world_names() {
        let home = tempfile::tempdir().unwrap();
        let planned = echoed_plan(home.path(), Path::new("/opt/example/tokendealer"), false);
        assert_eq!(planned.path, home.path().join("example-hooks.json"));
    }

    #[test]
    fn plans_are_made_for_the_program_the_caller_names() {
        let home = tempfile::tempdir().unwrap();
        let planned = echoed_plan(home.path(), Path::new("/opt/example/tokendealer"), false);
        assert_eq!(planned.content, "/opt/example/tokendealer\n");
    }

    #[test]
    fn plans_pass_on_whether_our_entries_are_to_be_removed() {
        let home = tempfile::tempdir().unwrap();
        let exe = Path::new("/opt/example/tokendealer");
        let whats = [false, true].map(|remove| echoed_plan(home.path(), exe, remove).what);
        assert_eq!(whats, ["0 pots, remove false", "0 pots, remove true"]);
    }

    // hook_command

    #[test]
    fn a_hook_command_is_the_program_then_hook_and_the_client() {
        let exe = Path::new("/usr/local/bin/tokendealer");
        let command = hook_command(exe, Shell::Posix, ClientKind::ClaudeCode, None).unwrap();
        assert_eq!(command, "/usr/local/bin/tokendealer hook claude-code");
    }

    #[test]
    fn a_hook_command_ends_with_the_event_when_one_is_given() {
        let exe = Path::new("tokendealer");
        let event = Some("sessionStart");
        let command = hook_command(exe, Shell::Cmd, ClientKind::Copilot, event).unwrap();
        assert_eq!(command, "tokendealer hook copilot sessionStart");
    }

    #[test]
    fn a_hook_command_quotes_its_program_for_the_shell_that_reads_it() {
        let exe = Path::new(r"C:\Users\Example User\bin\tokendealer.exe");
        let event = Some("preToolUse");
        let command = hook_command(exe, Shell::PowerShell, ClientKind::Copilot, event).unwrap();
        assert_eq!(
            command,
            r"& 'C:\Users\Example User\bin\tokendealer.exe' hook copilot preToolUse"
        );
    }

    #[test]
    fn an_event_name_with_anything_but_ascii_letters_is_refused() {
        let exe = Path::new("/usr/local/bin/tokendealer");
        for event in [
            "pre-tool",
            "pre tool",
            "tool2",
            "stop;date",
            "$(date)",
            "arrêt",
        ] {
            let command = hook_command(exe, Shell::Posix, ClientKind::Kiro, Some(event));
            assert!(is_usage_error(&command), "{event}");
        }
    }

    #[test]
    fn an_empty_event_name_is_refused() {
        let exe = Path::new("/usr/local/bin/tokendealer");
        let command = hook_command(exe, Shell::Posix, ClientKind::Kiro, Some(""));
        assert!(is_usage_error(&command));
    }

    #[test]
    fn a_td_command_for_a_program_with_a_backtick_or_a_line_break_is_refused() {
        for path in [
            "/srv/a`b/tokendealer",
            "/srv/a\nb/tokendealer",
            "/srv/a\rb/tokendealer",
        ] {
            for client in ClientKind::ALL {
                let file = command_file(client, Path::new(path), &["work"], false);
                assert!(is_usage_error(&file), "{client} {path:?}");
            }
        }
        let fine = command_file(
            ClientKind::Kiro,
            Path::new("/srv/it's/tokendealer"),
            &[],
            false,
        );
        assert!(fine.is_ok());
    }

    #[test]
    fn a_hook_command_for_a_program_that_cannot_be_quoted_is_refused() {
        let exe = Path::new(r"C:\100%\tokendealer.exe");
        let command = hook_command(exe, Shell::Cmd, ClientKind::Copilot, None);
        assert!(is_usage_error(&command));
    }

    #[test]
    fn every_hook_command_we_write_is_recognised_as_ours() {
        let programs = [
            "/usr/local/bin/tokendealer",
            "/Users/example user/bin/tokendealer",
            "/home/o'brien/bin/tokendealer",
            r"C:\Tools\tokendealer.exe",
            r"C:\Users\Example User\bin\tokendealer.exe",
            r"C:\Users\O'Brien\bin\tokendealer.exe",
        ];
        for exe in programs.map(Path::new) {
            for shell in SHELLS {
                for client in ClientKind::ALL {
                    for event in [None, Some("preToolUse")] {
                        let command = hook_command(exe, shell, client, event).unwrap();
                        assert!(is_ours(&command), "{command}");
                    }
                }
            }
        }
    }

    // is_ours

    #[test]
    fn a_hook_command_with_a_directory_is_ours() {
        assert!(is_ours("/usr/local/bin/tokendealer hook claude-code"));
    }

    #[test]
    fn a_hook_command_without_a_directory_is_ours() {
        assert!(is_ours("tokendealer hook kiro"));
    }

    #[test]
    fn a_hook_command_with_a_quoted_program_is_ours() {
        assert!(is_ours(
            r#""/Users/example user/bin/tokendealer" hook copilot sessionStart"#
        ));
    }

    #[test]
    fn a_hook_command_with_a_windows_program_is_ours() {
        assert!(is_ours(
            r#""C:\Program Files\tokendealer\tokendealer.exe" hook copilot preToolUse"#
        ));
    }

    #[test]
    fn a_hook_command_in_the_powershell_form_is_ours() {
        assert!(is_ours(
            r"& 'C:\Users\Example User\bin\tokendealer.exe' hook copilot preToolUse"
        ));
    }

    #[test]
    fn a_doubled_quote_inside_a_powershell_path_does_not_hide_our_program() {
        assert!(is_ours(
            r"& 'C:\Users\O''Brien\bin\tokendealer.exe' hook copilot sessionStart"
        ));
    }

    #[test]
    fn another_program_behind_the_call_operator_is_not_ours() {
        assert!(!is_ours(
            r"& 'C:\Users\Example User\bin\othertool.exe' hook copilot preToolUse"
        ));
    }

    #[test]
    fn a_statusline_command_with_a_chain_is_ours() {
        let chain = b64_encode("/home/example-user/bin/other-status.sh --short");
        assert!(is_ours(&format!(
            "tokendealer statusline --chain-b64 {chain}"
        )));
    }

    #[test]
    fn a_posix_path_in_single_quotes_is_ours() {
        assert!(is_ours("'/opt/example tools/tokendealer' hook kiro"));
    }

    #[test]
    fn an_escaped_quote_inside_a_posix_path_does_not_hide_our_program() {
        assert!(is_ours(r"'/home/o'\''brien/bin/tokendealer' hook kiro"));
    }

    #[test]
    fn a_program_whose_name_only_contains_ours_is_not_ours() {
        assert!(!is_ours("python3 /opt/tokendealer_helper.py hook"));
        assert!(!is_ours("tokendealerx hook kiro"));
    }

    #[test]
    fn another_program_with_the_same_arguments_is_not_ours() {
        assert!(!is_ours("/opt/bin/othertool hook claude-code"));
    }

    #[test]
    fn our_name_as_an_argument_of_another_program_is_not_ours() {
        assert!(!is_ours("echo tokendealer hook"));
    }

    #[test]
    fn a_command_of_ours_that_is_not_a_hook_is_not_ours() {
        assert!(!is_ours("tokendealer status"));
        assert!(!is_ours("tokendealer"));
    }

    #[test]
    fn an_empty_command_is_not_ours() {
        assert!(!is_ours(""));
    }

    #[test]
    fn text_glued_to_the_closing_quote_makes_another_program() {
        // A shell would run `/opt/example/tokendealerhook` with the argument `kiro`.
        assert!(!is_ours(r#""/opt/example/tokendealer"hook kiro"#));
        assert!(!is_ours("'/opt/example/tokendealer'hook kiro"));
    }

    #[test]
    fn a_quote_that_never_closes_is_not_ours() {
        assert!(!is_ours(r#""/opt/example/tokendealer hook kiro"#));
        assert!(!is_ours("'/opt/example/tokendealer hook kiro"));
    }

    // quote_program

    #[test]
    fn a_plain_program_path_is_not_quoted_in_any_shell() {
        let path = "/usr/local/bin/tokendealer-0.1_x";
        for shell in SHELLS {
            assert_eq!(quote_program(Path::new(path), shell).unwrap(), path);
        }
    }

    #[test]
    fn a_plain_windows_path_is_not_quoted_in_the_windows_shells() {
        let path = r"C:\Tools\tokendealer-0.1_x\tokendealer.exe";
        for shell in [Shell::Cmd, Shell::PowerShell] {
            assert_eq!(quote_program(Path::new(path), shell).unwrap(), path);
        }
    }

    #[test]
    fn a_path_with_a_drive_letter_gets_forward_slashes_for_a_posix_shell() {
        let path = Path::new(r"C:\Tools\tokendealer.exe");
        let quoted = quote_program(path, Shell::Posix).unwrap();
        assert_eq!(quoted, "C:/Tools/tokendealer.exe");
    }

    #[test]
    fn a_path_with_a_drive_letter_and_a_space_gets_slashes_and_single_quotes_on_posix() {
        let path = Path::new(r"C:\Users\Example User\bin\tokendealer.exe");
        let quoted = quote_program(path, Shell::Posix).unwrap();
        assert_eq!(quoted, "'C:/Users/Example User/bin/tokendealer.exe'");
    }

    #[test]
    fn a_backslash_in_a_path_without_a_drive_letter_is_kept_and_quoted_on_posix() {
        let path = Path::new(r"/opt/odd\name/tokendealer");
        let quoted = quote_program(path, Shell::Posix).unwrap();
        assert_eq!(quoted, r"'/opt/odd\name/tokendealer'");
    }

    #[test]
    fn a_program_path_with_a_space_gets_single_quotes_on_posix() {
        let path = Path::new("/Users/example user/bin/tokendealer");
        let quoted = quote_program(path, Shell::Posix).unwrap();
        assert_eq!(quoted, "'/Users/example user/bin/tokendealer'");
    }

    #[test]
    fn a_single_quote_in_a_program_path_is_closed_escaped_and_reopened_on_posix() {
        let path = Path::new("/home/o'brien/bin/tokendealer");
        let quoted = quote_program(path, Shell::Posix).unwrap();
        assert_eq!(quoted, r"'/home/o'\''brien/bin/tokendealer'");
    }

    #[test]
    fn a_program_path_with_a_space_gets_double_quotes_in_cmd() {
        let path = Path::new(r"C:\Program Files\tokendealer\tokendealer.exe");
        let quoted = quote_program(path, Shell::Cmd).unwrap();
        assert_eq!(quoted, r#""C:\Program Files\tokendealer\tokendealer.exe""#);
    }

    #[test]
    fn a_program_path_with_a_space_gets_the_call_operator_and_single_quotes_in_powershell() {
        let path = Path::new(r"C:\Users\Example User\bin\tokendealer.exe");
        let quoted = quote_program(path, Shell::PowerShell).unwrap();
        assert_eq!(quoted, r"& 'C:\Users\Example User\bin\tokendealer.exe'");
    }

    #[test]
    fn a_single_quote_in_a_program_path_is_doubled_in_powershell() {
        let path = Path::new(r"C:\Users\O'Brien\bin\tokendealer.exe");
        let quoted = quote_program(path, Shell::PowerShell).unwrap();
        assert_eq!(quoted, r"& 'C:\Users\O''Brien\bin\tokendealer.exe'");
    }

    #[test]
    fn a_program_path_with_other_letters_is_quoted_in_every_shell() {
        let path = Path::new("/home/example-user/Büro/tokendealer");
        let quoted = SHELLS.map(|shell| quote_program(path, shell).unwrap());
        let expected = [
            "'/home/example-user/Büro/tokendealer'",
            "\"/home/example-user/Büro/tokendealer\"",
            "& '/home/example-user/Büro/tokendealer'",
        ];
        assert_eq!(quoted, expected);
    }

    #[test]
    fn a_program_path_with_a_comma_or_an_equals_sign_is_quoted_in_every_shell() {
        for path in ["/opt/a,b/tokendealer", "/opt/a=b/tokendealer"] {
            let quoted = SHELLS.map(|shell| quote_program(Path::new(path), shell).unwrap());
            let expected = [
                format!("'{path}'"),
                format!("\"{path}\""),
                format!("& '{path}'"),
            ];
            assert_eq!(quoted, expected);
        }
    }

    #[test]
    fn a_program_path_with_a_double_quote_is_refused_in_cmd() {
        let path = Path::new("C:\\Ex\"ample\\tokendealer.exe");
        assert!(is_usage_error(&quote_program(path, Shell::Cmd)));
    }

    #[test]
    fn a_program_path_with_a_percent_sign_is_refused_in_cmd() {
        let path = Path::new(r"C:\100%\tokendealer.exe");
        assert!(is_usage_error(&quote_program(path, Shell::Cmd)));
    }

    #[test]
    fn a_quoted_program_path_may_not_end_in_a_backslash_in_cmd() {
        let path = Path::new(r"C:\Example Tools\");
        assert!(is_usage_error(&quote_program(path, Shell::Cmd)));
    }

    #[test]
    fn an_empty_program_path_is_refused_in_every_shell() {
        for shell in SHELLS {
            assert!(is_usage_error(&quote_program(Path::new(""), shell)));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_path_that_is_not_unicode_is_refused_in_every_shell() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/opt/example\xff/tokendealer"));
        for shell in SHELLS {
            assert!(is_usage_error(&quote_program(path, shell)));
        }
    }

    // quote_arg

    #[test]
    fn text_of_the_plain_characters_of_posix_is_not_quoted_there() {
        let text = "AZaz09/._-:+=,@%";
        assert_eq!(quote_arg(text, Shell::Posix).unwrap(), text);
    }

    #[test]
    fn text_of_the_plain_characters_of_cmd_is_not_quoted_there() {
        let text = r"AZaz09/\._-:+=,@";
        assert_eq!(quote_arg(text, Shell::Cmd).unwrap(), text);
    }

    #[test]
    fn text_of_the_plain_characters_of_powershell_is_not_quoted_there() {
        let text = r"AZaz09/\._-:+=";
        assert_eq!(quote_arg(text, Shell::PowerShell).unwrap(), text);
    }

    #[test]
    fn a_backslash_is_not_plain_on_posix() {
        let quoted = quote_arg(r"C:\Tools", Shell::Posix).unwrap();
        assert_eq!(quoted, r"'C:\Tools'");
    }

    #[test]
    fn an_argument_with_a_space_gets_single_quotes_on_posix() {
        let quoted = quote_arg("/home/example user/status.sh", Shell::Posix).unwrap();
        assert_eq!(quoted, "'/home/example user/status.sh'");
    }

    #[test]
    fn a_single_quote_is_closed_escaped_and_reopened_on_posix() {
        let quoted = quote_arg("it's", Shell::Posix).unwrap();
        assert_eq!(quoted, r"'it'\''s'");
    }

    #[test]
    fn what_a_posix_shell_would_expand_is_kept_literal_by_single_quotes() {
        let quoted = quote_arg("echo \"$HOME\" `date` ~ *", Shell::Posix).unwrap();
        assert_eq!(quoted, "'echo \"$HOME\" `date` ~ *'");
    }

    #[cfg(unix)]
    #[test]
    fn a_posix_shell_reads_a_quoted_argument_back_as_the_text_it_was() {
        let texts = [
            "it's",
            "'",
            "/home/example user/status.sh",
            "echo \"$HOME\" `date` ~ * \\ 100%",
            "two\nlines",
            "a=b,c@d:e+f%",
            "Büro",
            "",
        ];
        for text in texts {
            let quoted = quote_arg(text, Shell::Posix).unwrap();
            let read_back = std::process::Command::new("/bin/sh")
                .args(["-c", &format!("printf %s {quoted}")])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8(read_back.stdout).unwrap(), text);
        }
    }

    #[test]
    fn an_argument_with_a_space_gets_double_quotes_in_cmd() {
        let quoted = quote_arg(r"C:\Example Tools\status.cmd", Shell::Cmd).unwrap();
        assert_eq!(quoted, r#""C:\Example Tools\status.cmd""#);
    }

    #[test]
    fn an_argument_with_a_double_quote_is_refused_in_cmd() {
        assert!(is_usage_error(&quote_arg("say \"hi\"", Shell::Cmd)));
    }

    #[test]
    fn an_argument_with_a_percent_sign_is_refused_in_cmd() {
        assert!(is_usage_error(&quote_arg("%EXAMPLE%", Shell::Cmd)));
    }

    #[test]
    fn an_argument_that_needs_quotes_and_ends_in_a_backslash_is_refused_in_cmd() {
        assert!(is_usage_error(&quote_arg(r"C:\Example Tools\", Shell::Cmd)));
    }

    #[test]
    fn a_plain_argument_may_end_in_a_backslash_in_cmd() {
        let text = r"C:\Tools\";
        assert_eq!(quote_arg(text, Shell::Cmd).unwrap(), text);
    }

    #[test]
    fn an_argument_with_a_line_break_is_refused_in_cmd() {
        assert!(is_usage_error(&quote_arg("two\nlines", Shell::Cmd)));
        assert!(is_usage_error(&quote_arg("two\r\nlines", Shell::Cmd)));
    }

    #[test]
    fn dollar_backtick_and_single_quote_are_kept_by_double_quotes_in_cmd() {
        let quoted = quote_arg("it's $HOME `date`", Shell::Cmd).unwrap();
        assert_eq!(quoted, "\"it's $HOME `date`\"");
    }

    #[test]
    fn an_argument_with_a_space_gets_single_quotes_in_powershell() {
        let quoted = quote_arg(r"C:\Example Tools\status.ps1", Shell::PowerShell).unwrap();
        assert_eq!(quoted, r"'C:\Example Tools\status.ps1'");
    }

    #[test]
    fn a_single_quote_is_doubled_in_powershell() {
        let quoted = quote_arg("it's", Shell::PowerShell).unwrap();
        assert_eq!(quoted, "'it''s'");
    }

    #[test]
    fn a_typographic_single_quote_is_doubled_in_powershell() {
        for quote in ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
            let quoted = quote_arg(&format!("O{quote}Brien"), Shell::PowerShell).unwrap();
            assert_eq!(quoted, format!("'O{quote}{quote}Brien'"));
        }
    }

    #[test]
    fn what_powershell_would_expand_is_kept_literal_by_single_quotes() {
        let quoted = quote_arg("say \"$env:HOME\" `n 100%", Shell::PowerShell).unwrap();
        assert_eq!(quoted, "'say \"$env:HOME\" `n 100%'");
    }

    #[test]
    fn a_comma_and_an_at_sign_are_quoted_in_powershell() {
        assert_eq!(quote_arg("a,b", Shell::PowerShell).unwrap(), "'a,b'");
        assert_eq!(quote_arg("@name", Shell::PowerShell).unwrap(), "'@name'");
    }

    #[test]
    fn an_argument_that_starts_with_a_dash_and_holds_a_dot_is_quoted_in_powershell() {
        let quoted = quote_arg("-config.file", Shell::PowerShell).unwrap();
        assert_eq!(quoted, "'-config.file'");
    }

    #[test]
    fn an_option_without_a_dot_is_plain_in_powershell() {
        let text = "--chain-b64";
        assert_eq!(quote_arg(text, Shell::PowerShell).unwrap(), text);
    }

    #[test]
    fn an_argument_with_other_letters_is_quoted_in_every_shell() {
        let quoted = SHELLS.map(|shell| quote_arg("Büro", shell).unwrap());
        assert_eq!(quoted, ["'Büro'", "\"Büro\"", "'Büro'"]);
    }

    #[test]
    fn an_empty_argument_is_quoted_so_that_it_does_not_vanish() {
        let quoted = SHELLS.map(|shell| quote_arg("", shell).unwrap());
        assert_eq!(quoted, ["''", "\"\"", "''"]);
    }

    // shown_word

    /// What `/bin/sh` takes the word `word` for: the one argument it hands
    /// a command that is given nothing else.
    #[cfg(unix)]
    fn read_by_sh(word: &str) -> String {
        let script = format!("printf '%s' {word}");
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    }

    #[test]
    fn a_plain_path_is_shown_as_it_is() {
        let path = "/home/example-user/.local/bin/tokendealer";
        assert_eq!(shown_word(path, false), path);
    }

    #[test]
    fn a_plain_windows_path_is_shown_as_it_is_for_cmd() {
        let path = r"C:\Users\example-user\bin\tokendealer.exe";
        assert_eq!(shown_word(path, true), path);
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_reads_every_shown_word_as_the_path_it_was_made_from() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("mark");
        let substitution = format!("/srv/$(touch {})/bin", mark.display());
        let paths = [
            "/srv/it's/tokendealer",
            "/srv/Example User/tokendealer",
            "/srv/a \"quoted\" `date` name",
            "/srv/a=b,c/tokendealer",
            "/srv/back\\slash",
            substitution.as_str(),
        ];
        for path in paths {
            assert_eq!(read_by_sh(&shown_word(path, false)), path);
        }
        // Nothing inside a word was run on the way.
        assert!(!mark.exists());
    }

    #[test]
    fn a_word_with_an_equals_sign_is_quoted_because_it_may_stand_first() {
        assert_eq!(shown_word("/srv/a=b/tool", false), "'/srv/a=b/tool'");
    }

    #[test]
    fn a_windows_path_with_a_space_is_shown_in_double_quotes() {
        let path = r"C:\Example Tools\tokendealer.exe";
        assert_eq!(shown_word(path, true), format!("\"{path}\""));
    }

    #[test]
    fn a_windows_path_that_a_shell_there_would_expand_is_shown_as_a_placeholder() {
        for path in [
            r"C:\Users\example-user\100% done",
            r"C:\Users\example-user\$(example)",
            r"C:\Users\example-user\$env:EXAMPLE",
            r"C:\Users\example-user\`example`",
            "C:\\Users\\example-user\\a\u{201c}; calc; \u{201d}b",
            "C:\\Users\\example-user\\a\u{201e}b",
            r"C:\Users\exämple-user\bin",
        ] {
            assert_eq!(shown_word(path, true), PLACEHOLDER, "{path}");
        }
        // A POSIX shell gets the path in single quotes, which expand nothing.
        assert_eq!(shown_word("/srv/100% $(x)", false), "'/srv/100% $(x)'");
    }

    // b64_encode and b64_decode

    /// The test vectors of RFC 4648 section 10, without their padding.
    const RFC_4648: [(&str, &str); 7] = [
        ("", ""),
        ("f", "Zg"),
        ("fo", "Zm8"),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg"),
        ("fooba", "Zm9vYmE"),
        ("foobar", "Zm9vYmFy"),
    ];

    #[test]
    fn base64_encodes_the_test_vectors_of_rfc_4648() {
        for (text, encoded) in RFC_4648 {
            assert_eq!(b64_encode(text), encoded);
        }
    }

    #[test]
    fn base64_decodes_the_test_vectors_of_rfc_4648() {
        for (text, encoded) in RFC_4648 {
            assert_eq!(b64_decode(encoded).as_deref(), Some(text));
        }
    }

    #[test]
    fn base64_writes_62_and_63_with_the_url_safe_characters() {
        // The standard alphabet would end these in `+` and `/`.
        assert_eq!(b64_encode("~~~"), "fn5-");
        assert_eq!(b64_encode("???"), "Pz8_");
    }

    #[test]
    fn base64_reads_the_url_safe_characters_as_62_and_63() {
        assert_eq!(b64_decode("fn5-").as_deref(), Some("~~~"));
        assert_eq!(b64_decode("Pz8_").as_deref(), Some("???"));
    }

    #[test]
    fn base64_brings_back_text_of_every_byte_length_from_0_to_64() {
        for len in 0..=64 {
            let text = text_of(len);
            assert_eq!(b64_decode(&b64_encode(&text)), Some(text));
        }
    }

    #[test]
    fn base64_without_padding_is_four_characters_for_every_three_bytes_rounded_up() {
        for len in 0..=64 {
            let encoded = b64_encode(&text_of(len));
            assert_eq!(encoded.len(), (len * 4).div_ceil(3), "{len} bytes");
        }
    }

    #[test]
    fn base64_brings_back_text_that_is_not_ascii() {
        let text = "'/home/example-user/Büro/status ✓.sh' --label \"🚂 100%\"";
        assert_eq!(b64_decode(&b64_encode(text)).as_deref(), Some(text));
    }

    #[test]
    fn base64_text_needs_no_quoting_in_any_shell() {
        for len in 1..=64 {
            let encoded = b64_encode(&text_of(len));
            for shell in SHELLS {
                assert_eq!(quote_arg(&encoded, shell).unwrap(), encoded);
            }
        }
    }

    #[test]
    fn base64_with_a_character_outside_the_alphabet_is_refused() {
        for encoded in ["Zm+v", "Zm/v", "Zg==", "Zm 9v", "Zm9v\n", "Zmé"] {
            assert_eq!(b64_decode(encoded), None, "{encoded:?}");
        }
    }

    #[test]
    fn base64_of_a_length_no_text_encodes_to_is_refused() {
        for encoded in ["Z", "Zm9vY", "Zm9vYmFyZ"] {
            assert_eq!(b64_decode(encoded), None, "{encoded}");
        }
    }

    #[test]
    fn base64_of_bytes_that_are_not_utf8_is_refused() {
        // 0xff, and 0x80 without a byte that leads it.
        for encoded in ["_w", "gA"] {
            assert_eq!(b64_decode(encoded), None, "{encoded}");
        }
    }

    // read_text

    #[test]
    fn a_missing_file_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_text(&dir.path().join("missing.json")).unwrap(), None);
    }

    #[test]
    fn a_text_file_reads_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{\r\n  \"example\": \"Büro\"\r\n}").unwrap();
        let text = read_text(&path).unwrap();
        assert_eq!(text.as_deref(), Some("{\r\n  \"example\": \"Büro\"\r\n}"));
    }

    #[test]
    fn a_file_at_the_size_limit_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.json");
        fs::write(&path, vec![b' '; MAX_TEXT_BYTES]).unwrap();
        let text = read_text(&path).unwrap().unwrap();
        assert_eq!(text.len(), MAX_TEXT_BYTES);
    }

    #[test]
    fn a_file_above_the_size_limit_is_refused_with_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.json");
        fs::write(&path, vec![b' '; MAX_TEXT_BYTES + 1]).unwrap();
        let error = read_text(&path).unwrap_err();
        assert!(matches!(error, Error::Io { path: named, .. } if named == path));
    }

    #[test]
    fn a_file_that_is_not_text_is_refused_with_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, [b'{', 0xff, b'}']).unwrap();
        let error = read_text(&path).unwrap_err();
        assert!(matches!(error, Error::Io { path: named, .. } if named == path));
    }

    // diff

    #[test]
    fn texts_that_do_not_differ_show_none_of_their_lines() {
        assert_eq!(diff("a\nb\n", "a\nb\n"), "  ...\n");
    }

    #[test]
    fn two_empty_texts_have_an_empty_diff() {
        assert_eq!(diff("", ""), "");
    }

    #[test]
    fn added_lines_start_with_a_plus() {
        assert_eq!(diff("a\n", "a\nb\nc\n"), "  a\n+ b\n+ c\n");
    }

    #[test]
    fn a_text_that_was_empty_is_all_additions() {
        assert_eq!(diff("", "a\nb\n"), "+ a\n+ b\n");
    }

    #[test]
    fn removed_lines_start_with_a_minus() {
        assert_eq!(diff("a\nb\nc\n", "c\n"), "- a\n- b\n  c\n");
    }

    #[test]
    fn a_changed_line_is_removed_and_then_added() {
        assert_eq!(diff("a\nb\nc\n", "a\nx\nc\n"), "  a\n- b\n+ x\n  c\n");
    }

    #[test]
    fn lines_that_only_moved_position_are_kept() {
        let shown = diff("x\na\nb\nc\n", "a\nb\nc\ny\n");
        assert_eq!(shown, "- x\n  a\n  b\n  c\n+ y\n");
    }

    #[test]
    fn the_longest_common_part_is_kept_not_the_first_match() {
        // Keeping the first `a` would leave one common line; the longest
        // common part is the two lines `b` and `a`.
        let shown = diff("a\nb\na\n", "b\na\nc\n");
        assert_eq!(shown, "- a\n  b\n  a\n+ c\n");
    }

    #[test]
    fn the_three_lines_before_a_change_are_shown_whole() {
        let lines = numbered(3);
        let old = lines.concat();
        let new = format!("{old}added\n");
        let expected = format!("{}+ added\n", marked("  ", &lines));
        assert_eq!(diff(&old, &new), expected);
    }

    #[test]
    fn of_the_lines_before_a_change_only_the_last_three_are_shown() {
        let old = numbered(4).concat();
        let new = format!("{old}added\n");
        let expected = ["  ...\n", "  line 2\n  line 3\n  line 4\n", "+ added\n"];
        assert_eq!(diff(&old, &new), expected.concat());
    }

    #[test]
    fn of_the_lines_after_a_change_only_the_first_three_are_shown() {
        let old = numbered(4).concat();
        let new = format!("added\n{old}");
        let expected = ["+ added\n", "  line 1\n  line 2\n  line 3\n", "  ...\n"];
        assert_eq!(diff(&old, &new), expected.concat());
    }

    /// Two texts that differ in one line, with `between` unchanged lines
    /// after it and one more change behind those.
    fn two_changes(between: usize) -> (String, String) {
        let lines = numbered(between).concat();
        (format!("old\n{lines}"), format!("new\n{lines}added\n"))
    }

    #[test]
    fn six_unchanged_lines_between_two_changes_are_shown_whole() {
        let (old, new) = two_changes(6);
        let lines = marked("  ", &numbered(6));
        let expected = format!("- old\n+ new\n{lines}+ added\n");
        assert_eq!(diff(&old, &new), expected);
    }

    #[test]
    fn seven_unchanged_lines_between_two_changes_are_shortened_to_three_and_three() {
        let (old, new) = two_changes(7);
        let expected = [
            "- old\n+ new\n",
            "  line 1\n  line 2\n  line 3\n",
            "  ...\n",
            "  line 5\n  line 6\n  line 7\n",
            "+ added\n",
        ];
        assert_eq!(diff(&old, &new), expected.concat());
    }

    #[test]
    fn the_head_and_the_tail_of_a_text_are_context_of_nothing() {
        let lines = numbered(20);
        let (first, second) = lines.split_at(10);
        let old = format!("{}old\n{}", first.concat(), second.concat());
        let new = format!("{}new\n{}", first.concat(), second.concat());
        let expected = [
            "  ...\n  line 8\n  line 9\n  line 10\n",
            "- old\n+ new\n",
            "  line 11\n  line 12\n  line 13\n  ...\n",
        ];
        assert_eq!(diff(&old, &new), expected.concat());
    }

    #[test]
    fn long_runs_of_changed_lines_are_never_shortened() {
        let lines = numbered(10);
        assert_eq!(diff(&lines.concat(), ""), marked("- ", &lines));
        assert_eq!(diff("", &lines.concat()), marked("+ ", &lines));
    }

    #[test]
    fn a_final_newline_that_goes_missing_is_a_change() {
        let shown = diff("a\nb\n", "a\nb");
        assert_eq!(shown, "  a\n- b\n+ b\n\\ No newline at end of file\n");
    }

    #[test]
    fn a_final_newline_that_is_added_is_a_change() {
        let shown = diff("a\nb", "a\nb\nc\n");
        assert_eq!(shown, "  a\n- b\n\\ No newline at end of file\n+ b\n+ c\n");
    }

    #[test]
    fn a_last_line_without_a_newline_in_both_texts_is_unchanged() {
        let shown = diff("a\nb", "x\nb");
        assert_eq!(shown, "- a\n+ x\n  b\n\\ No newline at end of file\n");
    }

    #[test]
    fn a_line_ending_that_changes_is_spelled_out() {
        assert_eq!(diff("a\r\nb\n", "a\nb\n"), "- a\\r\n+ a\n  b\n");
    }

    #[test]
    fn an_escape_sequence_in_a_file_is_shown_not_sent_to_the_terminal() {
        assert_eq!(diff("", "\u{1b}[2Jx\ty\n"), "+ \\u{1b}[2Jx\ty\n");
    }

    #[test]
    fn texts_at_the_size_limit_are_still_compared_line_by_line() {
        let lines = numbered(2000);
        assert_eq!(lines.len() * lines.len(), MAX_DIFF_CELLS);
        let text = lines.concat();
        // Compared line by line the texts are equal; above the limit every
        // line would show as removed and added.
        assert_eq!(diff(&text, &text), "  ...\n");
    }

    #[test]
    fn texts_above_the_size_limit_are_shown_as_removed_and_added_in_whole() {
        let old = numbered(2001);
        let new = numbered(2000);
        assert!(old.len() * new.len() > MAX_DIFF_CELLS);
        let expected = format!("{}{}", marked("- ", &old), marked("+ ", &new));
        assert_eq!(diff(&old.concat(), &new.concat()), expected);
    }

    // preview

    #[test]
    fn the_preview_of_an_unchanged_file_is_one_line() {
        let path = Path::new("/home/example-user/.example/hooks.json");
        let shown = preview(&plan(path, Some("{}\n"), "{}\n"));
        let expected = format!("{}: hooks for Example (unchanged)\n", path.display());
        assert_eq!(shown, expected);
    }

    #[test]
    fn the_preview_of_a_changed_file_is_path_purpose_and_diff() {
        let path = Path::new("/home/example-user/.example/hooks.json");
        let shown = preview(&plan(path, Some("a\nb\n"), "a\nc\n"));
        let expected = format!(
            "{}: hooks for Example\n{}",
            path.display(),
            diff("a\nb\n", "a\nc\n")
        );
        assert_eq!(shown, expected);
    }

    #[test]
    fn the_preview_of_a_missing_file_says_new_and_adds_every_line() {
        let path = Path::new("/home/example-user/.example/hooks.json");
        let shown = preview(&plan(path, None, "a\nb\n"));
        let expected = format!(
            "{}: hooks for Example (new file)\n+ a\n+ b\n",
            path.display()
        );
        assert_eq!(shown, expected);
    }

    #[test]
    fn the_preview_of_a_removal_says_removed_and_takes_every_line_away() {
        let path = Path::new("/home/example-user/.example/hooks.json");
        let shown = preview(&removal(path, Some("a\nb\n")));
        let expected = format!(
            "{}: hooks for Example (removed)\n- a\n- b\n",
            path.display()
        );
        assert_eq!(shown, expected);
    }

    #[test]
    fn the_preview_of_a_removal_without_a_file_says_unchanged() {
        let path = Path::new("/home/example-user/.example/hooks.json");
        let shown = preview(&removal(path, None));
        let expected = format!("{}: hooks for Example (unchanged)\n", path.display());
        assert_eq!(shown, expected);
    }

    #[test]
    fn a_preview_compares_with_what_the_plan_was_made_from_not_with_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "changed since\n").unwrap();
        let shown = preview(&plan(&path, Some("old\n"), "new\n"));
        let expected = format!("{}: hooks for Example\n- old\n+ new\n", path.display());
        assert_eq!(shown, expected);
    }

    #[test]
    fn every_preview_ends_with_a_newline() {
        let path = Path::new("/home/example-user/.example/hooks.json");
        let plans = [
            plan(path, Some("same"), "same"),
            plan(path, Some("old"), "new"),
            plan(path, None, "new"),
            plan(path, None, ""),
            plan(path, Some("old"), ""),
            removal(path, Some("old")),
            removal(path, Some("")),
            removal(path, None),
        ];
        for planned in plans {
            let shown = preview(&planned);
            assert!(shown.ends_with('\n'), "{shown:?}");
        }
    }

    /// A settings file as a client keeps it: a variable with its value at
    /// its head, another value at its tail, and `filler` lines of other
    /// settings between each of them and the one line a plan changes.
    fn settings_with_values(filler: usize, changed: &str) -> String {
        let other: String = (1..=filler)
            .map(|n| format!("  \"example{n}\": {n},\n"))
            .collect();
        let head = "{\n  \"env\": {\n    \"EXAMPLE_TOKEN\": \"Zebrafinch-head\"\n  },\n";
        let tail = "  \"helper\": \"Zebrafinch-tail\"\n}\n";
        format!("{head}{other}  \"statusLine\": \"{changed}\",\n{other}{tail}")
    }

    #[test]
    fn a_preview_shows_no_value_from_the_head_or_the_tail_of_the_file() {
        let path = Path::new("/home/example-user/.example/settings.json");
        let old = settings_with_values(8, "example-statusline");
        let new = settings_with_values(8, "tokendealer statusline");
        let shown = preview(&plan(path, Some(&old), &new));
        assert!(shown.contains("+   \"statusLine\": \"tokendealer statusline\","));
        assert!(!shown.contains("Zebrafinch"), "{shown}");
    }

    #[test]
    fn a_preview_shows_three_lines_around_a_change_and_nothing_else() {
        let path = Path::new("/home/example-user/.example/settings.json");
        let old = settings_with_values(8, "example-statusline");
        let new = settings_with_values(8, "tokendealer statusline");
        let shown = preview(&plan(path, Some(&old), &new));
        let expected = [
            "/home/example-user/.example/settings.json: hooks for Example\n",
            "  ...\n",
            "    \"example6\": 6,\n    \"example7\": 7,\n    \"example8\": 8,\n",
            "-   \"statusLine\": \"example-statusline\",\n",
            "+   \"statusLine\": \"tokendealer statusline\",\n",
            "    \"example1\": 1,\n    \"example2\": 2,\n    \"example3\": 3,\n",
            "  ...\n",
        ];
        assert_eq!(shown, expected.concat());
    }

    /// A settings file whose last member is an `env` object, right behind
    /// the one line a plan changes, so that its values are context of the
    /// change.
    fn settings_ending_in_env(changed: &str) -> String {
        [
            "{\n",
            &format!("  \"statusLine\": \"{changed}\",\n"),
            "  \"env\": {\n",
            "    \"EXAMPLE_TOKEN\": \"Zebrafinch-env\"\n",
            "  }\n",
            "}\n",
        ]
        .concat()
    }

    #[test]
    fn a_preview_hides_a_value_of_env_that_stands_next_to_a_change() {
        let path = Path::new("/home/example-user/.example/settings.json");
        let old = settings_ending_in_env("example-statusline");
        let new = settings_ending_in_env("tokendealer statusline");
        let shown = preview(&plan(path, Some(&old), &new));
        assert!(!shown.contains("Zebrafinch"), "{shown}");
    }

    #[test]
    fn a_line_with_a_hidden_value_stays_where_it_was_in_the_diff() {
        let path = Path::new("/home/example-user/.example/settings.json");
        let old = settings_ending_in_env("example-statusline");
        let new = settings_ending_in_env("tokendealer statusline");
        let shown = preview(&plan(path, Some(&old), &new));
        let expected = [
            "/home/example-user/.example/settings.json: hooks for Example\n",
            "  {\n",
            "-   \"statusLine\": \"example-statusline\",\n",
            "+   \"statusLine\": \"tokendealer statusline\",\n",
            "    \"env\": {\n",
            "      \"EXAMPLE_TOKEN\": \"…\"\n",
            "    }\n",
            "  ...\n",
        ];
        assert_eq!(shown, expected.concat());
    }

    #[test]
    fn a_preview_hides_the_value_of_api_key_helper_on_a_line_that_changes() {
        let path = Path::new("/home/example-user/.example/settings.json");
        // A file on one line is removed and added as that one line.
        let old = "{\"apiKeyHelper\":\"echo Zebrafinch-helper\",\"statusLine\":\"example\"}\n";
        let new =
            "{\n  \"apiKeyHelper\": \"echo Zebrafinch-helper\",\n  \"statusLine\": \"x\"\n}\n";
        let shown = preview(&plan(path, Some(old), new));
        let expected = [
            "/home/example-user/.example/settings.json: hooks for Example\n",
            "- {\"apiKeyHelper\":\"…\",\"statusLine\":\"example\"}\n",
            "+ {\n+   \"apiKeyHelper\": \"…\",\n+   \"statusLine\": \"x\"\n+ }\n",
        ];
        assert_eq!(shown, expected.concat());
    }

    #[test]
    fn a_preview_hides_a_value_of_env_in_a_file_that_is_removed() {
        let path = Path::new("/home/example-user/.example/settings.json");
        let old = settings_ending_in_env("example-statusline");
        let shown = preview(&removal(path, Some(&old)));
        assert!(!shown.contains("Zebrafinch"), "{shown}");
    }

    #[test]
    fn a_preview_hides_a_value_of_env_in_a_file_that_is_new() {
        let path = Path::new("/home/example-user/.example/settings.json");
        let new = settings_ending_in_env("tokendealer statusline");
        let shown = preview(&plan(path, None, &new));
        assert!(!shown.contains("Zebrafinch"), "{shown}");
    }

    // masked

    #[test]
    fn a_text_value_inside_an_env_object_is_hidden() {
        let shown = masked("{\"env\": {\"EXAMPLE_TOKEN\": \"Zebrafinch\"}}");
        assert_eq!(shown, "{\"env\": {\"EXAMPLE_TOKEN\": \"…\"}}");
    }

    #[test]
    fn an_empty_text_inside_an_env_object_is_hidden_like_any_other() {
        assert_eq!(
            masked("{\"env\": {\"A\": \"\"}}"),
            "{\"env\": {\"A\": \"…\"}}"
        );
    }

    #[test]
    fn a_value_inside_an_env_object_that_is_no_text_is_kept() {
        let text = "{\"env\": {\"A\": 1, \"B\": true, \"C\": null}}";
        assert_eq!(masked(text), text);
    }

    #[test]
    fn a_text_deeper_inside_an_env_object_is_hidden() {
        let shown = masked("{\"env\": {\"A\": [\"Zebrafinch\", {\"B\": \"Zebrafinch\"}]}}");
        assert_eq!(shown, "{\"env\": {\"A\": [\"…\", {\"B\": \"…\"}]}}");
    }

    #[test]
    fn an_env_object_inside_another_member_is_hidden_as_well() {
        let shown = masked("{\"outer\": {\"env\": {\"A\": \"Zebrafinch\"}}}");
        assert_eq!(shown, "{\"outer\": {\"env\": {\"A\": \"…\"}}}");
    }

    #[test]
    fn a_text_behind_an_env_object_is_kept() {
        let shown = masked("{\"env\": {\"A\": \"Zebrafinch\"}, \"model\": \"example-model\"}");
        assert_eq!(
            shown,
            "{\"env\": {\"A\": \"…\"}, \"model\": \"example-model\"}"
        );
    }

    #[test]
    fn a_value_that_is_the_word_env_hides_nothing() {
        let text = "{\"kind\": \"env\", \"model\": {\"name\": \"example-model\"}}";
        assert_eq!(masked(text), text);
    }

    #[test]
    fn a_list_named_env_is_no_env_object_and_is_kept() {
        let text = "{\"env\": [\"EXAMPLE=1\"]}";
        assert_eq!(masked(text), text);
    }

    #[test]
    fn a_key_spelled_with_an_escape_is_still_env() {
        let shown = masked("{\"\\u0065nv\": {\"A\": \"Zebrafinch\"}}");
        assert_eq!(shown, "{\"\\u0065nv\": {\"A\": \"…\"}}");
    }

    #[test]
    fn the_text_value_of_api_key_helper_is_hidden() {
        let shown = masked("{\"apiKeyHelper\": \"echo Zebrafinch\", \"model\": \"example\"}");
        assert_eq!(shown, "{\"apiKeyHelper\": \"…\", \"model\": \"example\"}");
    }

    #[test]
    fn the_command_of_a_status_line_is_hidden_and_nothing_else_of_it() {
        let text = "{\"statusLine\": {\"type\": \"command\", \"command\": \"example --token Zebrafinch\", \
                    \"padding\": 0}, \"command\": \"example\", \"hooks\": {\"command\": \"x\"}}";
        let shown = masked(text);
        assert_eq!(
            shown,
            "{\"statusLine\": {\"type\": \"command\", \"command\": \"…\", \"padding\": 0}, \
             \"command\": \"example\", \"hooks\": {\"command\": \"x\"}}"
        );
    }

    #[test]
    fn an_escaped_quote_does_not_end_a_hidden_value() {
        let shown = masked("{\"apiKeyHelper\": \"echo \\\"Zebrafinch\\\" x\"}");
        assert_eq!(shown, "{\"apiKeyHelper\": \"…\"}");
    }

    #[test]
    fn a_hidden_value_that_never_ends_is_hidden_to_the_end() {
        let shown = masked("{\"apiKeyHelper\": \"Zebrafinch");
        assert_eq!(shown, "{\"apiKeyHelper\": \"…\"");
    }

    #[test]
    fn hiding_keeps_every_line_of_a_text() {
        let text = settings_ending_in_env("example-statusline");
        assert_eq!(masked(&text).lines().count(), text.lines().count());
    }

    #[test]
    fn a_line_break_inside_a_hidden_value_is_kept() {
        let shown = masked("{\"apiKeyHelper\": \"Zebra\nfinch\"}\n");
        assert_eq!(shown, "{\"apiKeyHelper\": \"…\"\n}\n");
    }

    #[test]
    fn a_text_without_an_env_object_and_an_api_key_helper_is_kept_as_it_is() {
        let text = settings_with_values(2, "example-statusline").replace("\"env\"", "\"other\"");
        assert_eq!(masked(&text), text);
    }

    #[test]
    fn a_text_that_is_not_json_is_kept_as_it_is() {
        let text = "#!/bin/sh\nprintf '%s\\n' \"example\" }]\n";
        assert_eq!(masked(text), text);
    }

    // shown_edits

    #[test]
    fn a_kept_line_that_the_old_text_hides_is_shown_hidden() {
        let edits = [(Mark::Keep, "same\n")];
        let shown = shown_edits(&edits, &["masked\n"], &["same\n"]);
        assert_eq!(shown, [(Mark::Keep, "masked\n")]);
    }

    #[test]
    fn a_kept_line_that_the_new_text_hides_is_shown_hidden() {
        let edits = [(Mark::Keep, "same\n")];
        let shown = shown_edits(&edits, &["same\n"], &["masked\n"]);
        assert_eq!(shown, [(Mark::Keep, "masked\n")]);
    }

    #[test]
    fn a_line_without_a_masked_form_is_never_shown_as_the_file_has_it() {
        let edits = [(Mark::Remove, "Zebrafinch\n"), (Mark::Add, "Zebrafinch\n")];
        let shown = shown_edits(&edits, &[], &[]);
        let hidden = [(Mark::Remove, HIDDEN_LINE), (Mark::Add, HIDDEN_LINE)];
        assert_eq!(shown, hidden);
    }

    // apply

    #[test]
    fn unchanged_content_writes_nothing_and_makes_no_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "{}\n").unwrap();
        let outcome = apply(&plan(&path, Some("{}\n"), "{}\n"), NOW).unwrap();
        let expected = Outcome {
            path: path.clone(),
            changed: false,
            backup: None,
        };
        assert_eq!(outcome, expected);
        assert_eq!(names(dir.path()), ["hooks.json"]);
    }

    #[test]
    fn changed_content_is_put_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "old\n").unwrap();
        let outcome = apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
        assert!(outcome.changed);
        assert_eq!(fs::read(&path).unwrap(), b"new\n");
    }

    #[test]
    fn a_file_changed_since_the_plan_was_made_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "edited by the user\n").unwrap();
        let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
        assert!(is_io_error_at(&refused, &path));
        assert_eq!(fs::read(&path).unwrap(), b"edited by the user\n");
        assert_eq!(names(dir.path()), ["settings.json"]);
    }

    #[test]
    fn a_file_that_grew_since_the_plan_was_made_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "old\nand more\n").unwrap();
        let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
        assert!(is_io_error_at(&refused, &path));
        assert_eq!(fs::read(&path).unwrap(), b"old\nand more\n");
    }

    #[test]
    fn a_file_that_appeared_since_the_plan_was_made_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "").unwrap();
        let refused = apply(&plan(&path, None, "new\n"), NOW);
        assert!(is_io_error_at(&refused, &path));
        assert_eq!(fs::read(&path).unwrap(), b"");
    }

    #[test]
    fn a_file_that_vanished_since_the_plan_was_made_is_not_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
        assert!(is_io_error_at(&refused, &path));
        assert_eq!(names(dir.path()), [""; 0]);
    }

    #[test]
    fn a_file_that_already_holds_the_planned_content_by_another_hand_is_still_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "new\n").unwrap();
        let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
        assert!(is_io_error_at(&refused, &path));
    }

    #[test]
    fn the_backup_holds_the_old_bytes_exactly() {
        let old = "{\r\n  \"example\": \"Büro\"\r\n}";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, old).unwrap();
        let outcome = apply(&plan(&path, Some(old), "{}\n"), NOW).unwrap();
        assert_eq!(fs::read(outcome.backup.unwrap()).unwrap(), old.as_bytes());
    }

    #[test]
    fn the_backup_is_named_after_the_file_and_the_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "old\n").unwrap();
        let outcome = apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
        let expected = dir
            .path()
            .join(format!("hooks.json.tokendealer-backup-{NOW}"));
        assert_eq!(outcome.backup, Some(expected));
    }

    #[test]
    fn a_file_that_is_ours_alone_is_replaced_without_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokendealer.json");
        fs::write(&path, "old\n").unwrap();
        let outcome = apply(&own_file(&path, "old\n", "new\n"), NOW).unwrap();
        let expected = Outcome {
            path: path.clone(),
            changed: true,
            backup: None,
        };
        assert_eq!(outcome, expected);
        assert_eq!(names(dir.path()), ["tokendealer.json"]);
        assert_eq!(fs::read(&path).unwrap(), b"new\n");
    }

    #[test]
    fn a_new_file_in_a_missing_directory_is_created_without_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example").join("hooks").join("hooks.json");
        let outcome = apply(&plan(&path, None, "new\n"), NOW).unwrap();
        let expected = Outcome {
            path: path.clone(),
            changed: true,
            backup: None,
        };
        assert_eq!(outcome, expected);
        assert_eq!(fs::read(&path).unwrap(), b"new\n");
    }

    #[test]
    fn no_temporary_file_is_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "old\n").unwrap();
        apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
        let backup = format!("hooks.json.tokendealer-backup-{NOW}");
        assert_eq!(names(dir.path()), ["hooks.json".to_string(), backup]);
    }

    /// Change the file at `path` from `old` to `new` at [`NOW`] and return
    /// where its backup went.
    fn changed_with_backup(path: &Path, old: &str, new: &str) -> PathBuf {
        let outcome = apply(&plan(path, Some(old), new), NOW).unwrap();
        outcome.backup.unwrap()
    }

    #[test]
    fn a_backup_from_the_same_second_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "first\n").unwrap();
        let backup = changed_with_backup(&path, "first\n", "second\n");
        changed_with_backup(&path, "second\n", "third\n");
        assert_eq!(fs::read(&backup).unwrap(), b"first\n");
    }

    #[test]
    fn a_second_change_in_the_same_second_gets_a_numbered_backup_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "first\n").unwrap();
        changed_with_backup(&path, "first\n", "second\n");
        let second = changed_with_backup(&path, "second\n", "third\n");
        let third = changed_with_backup(&path, "third\n", "fourth\n");
        let numbered = |count: u32| {
            dir.path()
                .join(format!("hooks.json.tokendealer-backup-{NOW}.{count}"))
        };
        assert_eq!((second.clone(), third), (numbered(1), numbered(2)));
        assert_eq!(fs::read(second).unwrap(), b"second\n");
        assert_eq!(fs::read(&path).unwrap(), b"fourth\n");
    }

    #[test]
    fn a_change_is_refused_once_one_second_holds_too_many_backups() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "old\n").unwrap();
        let taken = |suffix: String| {
            let name = format!("hooks.json.tokendealer-backup-{NOW}{suffix}");
            fs::write(dir.path().join(name), "kept\n").unwrap();
        };
        taken(String::new());
        (1..MAX_BACKUPS_PER_SECOND).for_each(|count| taken(format!(".{count}")));
        let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
        assert!(is_io_error_at(&refused, &path));
        assert_eq!(fs::read(&path).unwrap(), b"old\n");
    }

    #[test]
    fn empty_content_with_a_backup_empties_the_file_and_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "old\n").unwrap();
        let outcome = apply(&plan(&path, Some("old\n"), ""), NOW).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"");
        assert_eq!(fs::read(outcome.backup.unwrap()).unwrap(), b"old\n");
    }

    #[test]
    fn a_removal_deletes_the_file_and_says_that_it_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokendealer.json");
        fs::write(&path, "ours\n").unwrap();
        let outcome = apply(&removal(&path, Some("ours\n")), NOW).unwrap();
        let expected = Outcome {
            path: path.clone(),
            changed: true,
            backup: None,
        };
        assert_eq!(outcome, expected);
        assert_eq!(names(dir.path()), [""; 0]);
    }

    #[test]
    fn a_removal_deletes_a_file_that_is_already_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokendealer.json");
        fs::write(&path, "").unwrap();
        let outcome = apply(&removal(&path, Some("")), NOW).unwrap();
        assert!(outcome.changed);
        assert_eq!(names(dir.path()), [""; 0]);
    }

    #[test]
    fn a_removal_of_a_file_that_is_not_there_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks").join("tokendealer.json");
        let outcome = apply(&removal(&path, None), NOW).unwrap();
        let expected = Outcome {
            path: path.clone(),
            changed: false,
            backup: None,
        };
        assert_eq!(outcome, expected);
        assert_eq!(names(dir.path()), [""; 0]);
    }

    #[test]
    fn a_removal_leaves_a_file_that_changed_since_the_plan_was_made() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokendealer.json");
        fs::write(&path, "edited by the user\n").unwrap();
        let refused = apply(&removal(&path, Some("ours\n")), NOW);
        assert!(is_io_error_at(&refused, &path));
        assert_eq!(fs::read(&path).unwrap(), b"edited by the user\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "old\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_can_be_read_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "old\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let outcome = apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
        let backup = fs::metadata(outcome.backup.unwrap()).unwrap();
        assert_eq!(backup.permissions().mode() & 0o777, 0o600);
    }

    /// A settings file that holds `old`, kept in a directory of the user's own
    /// and linked into the client's directory by a relative symbolic link, the
    /// way a dotfiles repository does it. Returns the link and the real file.
    #[cfg(unix)]
    fn linked_file(dir: &Path, old: &str) -> (PathBuf, PathBuf) {
        let real = dir.join("dotfiles").join("settings.json");
        let link = dir.join("client").join("settings.json");
        fs::create_dir(dir.join("dotfiles")).unwrap();
        fs::create_dir(dir.join("client")).unwrap();
        fs::write(&real, old).unwrap();
        std::os::unix::fs::symlink("../dotfiles/settings.json", &link).unwrap();
        (link, real)
    }

    /// Whether there is a symbolic link at `path`.
    #[cfg(unix)]
    fn is_link(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok_and(|entry| entry.file_type().is_symlink())
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_stays_a_link_when_its_file_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (link, _) = linked_file(dir.path(), "old\n");
        apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
        assert!(is_link(&link));
    }

    #[cfg(unix)]
    #[test]
    fn the_file_a_symbolic_link_leads_to_gets_the_new_content() {
        let dir = tempfile::tempdir().unwrap();
        let (link, real) = linked_file(dir.path(), "old\n");
        apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
        assert_eq!(fs::read(&real).unwrap(), b"new\n");
    }

    #[cfg(unix)]
    #[test]
    fn the_backup_of_a_linked_file_lies_next_to_the_real_file() {
        let dir = tempfile::tempdir().unwrap();
        let (link, _) = linked_file(dir.path(), "old\n");
        apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
        let backup = format!("settings.json.tokendealer-backup-{NOW}");
        assert_eq!(names(&dir.path().join("client")), ["settings.json"]);
        assert_eq!(
            names(&dir.path().join("dotfiles")),
            ["settings.json".to_string(), backup]
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_outcome_names_the_path_of_the_plan_not_the_real_file() {
        let dir = tempfile::tempdir().unwrap();
        let (link, _) = linked_file(dir.path(), "old\n");
        let outcome = apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
        assert_eq!(outcome.path, link);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_changed_since_the_plan_was_made_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let (link, real) = linked_file(dir.path(), "edited by the user\n");
        let refused = apply(&plan(&link, Some("old\n"), "new\n"), NOW);
        assert!(is_io_error_at(&refused, &link));
        assert_eq!(fs::read(&real).unwrap(), b"edited by the user\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_that_is_not_there_yet_stays_a_link_and_gets_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let (link, real) = linked_file(dir.path(), "old\n");
        fs::remove_file(&real).unwrap();
        apply(&plan(&link, None, "new\n"), NOW).unwrap();
        assert!(is_link(&link));
        assert_eq!(fs::read(&real).unwrap(), b"new\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_leads_to_a_link_is_followed_to_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let (link, real) = linked_file(dir.path(), "old\n");
        let outer = dir.path().join("settings.json");
        std::os::unix::fs::symlink(&link, &outer).unwrap();
        apply(&plan(&outer, Some("old\n"), "new\n"), NOW).unwrap();
        assert!(is_link(&outer) && is_link(&link));
        assert_eq!(fs::read(&real).unwrap(), b"new\n");
    }

    #[cfg(unix)]
    #[test]
    fn links_that_lead_in_a_circle_are_an_error_that_names_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let (one, other) = (dir.path().join("one.json"), dir.path().join("other.json"));
        std::os::unix::fs::symlink("other.json", &one).unwrap();
        std::os::unix::fs::symlink("one.json", &other).unwrap();
        let refused = apply(&plan(&one, None, "new\n"), NOW);
        assert!(is_io_error_at(&refused, &one));
    }

    #[cfg(unix)]
    #[test]
    fn a_removal_deletes_the_link_and_not_the_file_it_leads_to() {
        let dir = tempfile::tempdir().unwrap();
        let (link, real) = linked_file(dir.path(), "ours\n");
        let outcome = apply(&removal(&link, Some("ours\n")), NOW).unwrap();
        assert!(outcome.changed);
        assert_eq!(names(&dir.path().join("client")), [""; 0]);
        assert_eq!(fs::read(&real).unwrap(), b"ours\n");
    }

    #[test]
    fn a_path_without_a_file_name_is_an_error_that_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").join("..");
        let refused = apply(&plan(&path, None, "new\n"), NOW);
        assert!(is_io_error_at(&refused, &path));
    }
}
