//! Hiding the values of a settings file that may be secrets.

/// What a hidden value is printed as. It is valid JSON, so a masked line
/// still reads as a line of the file, and it has no length to guess from.
const HIDDEN: &str = "\"…\"";

/// The member of a settings file whose object holds variables for the
/// client, tokens among them.
const ENV_MEMBER: &str = "env";

/// The member of a settings file that holds a command line printing an API
/// key.
const API_KEY_HELPER_MEMBER: &str = "apiKeyHelper";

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
pub(super) fn masked(text: &str) -> String {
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

/// The member of a settings file whose object holds the status line, and the
/// member of that object with its command line. A command line can carry a
/// token, and tokendealer's own carries the one it replaced.
const STATUS_LINE_MEMBER: &str = "statusLine";
const STATUS_COMMAND_MEMBER: &str = "command";
