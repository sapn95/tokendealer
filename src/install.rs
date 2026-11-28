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
mod tests;
