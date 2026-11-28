//! Turning a parser error into a message that repeats nothing from the file.

use crate::error::Error;

/// What is said of text that the parser refuses for a reason this module
/// does not put in words of its own.
pub(super) const UNREADABLE: &str =
    "this cannot be read; check the TOML syntax and the kind of value the key takes";

/// How the parser names the kind of a value it found, and how a message
/// names it. The parser's word is followed by the value itself, so it is
/// looked for at the start of what the parser says.
const KINDS_FOUND: [(&str, &str); 6] = [
    ("string", "a string"),
    ("integer", "an integer"),
    ("floating point", "a float"),
    ("boolean", "a boolean"),
    ("sequence", "an array"),
    ("map", "a table"),
];

/// How the parser names the kind of value a key takes, and how a message
/// names it. A `struct` of whatever name is a table as well.
const KINDS_EXPECTED: [(&str, &str); 9] = [
    ("a string", "a string"),
    ("a boolean", "a boolean"),
    ("a sequence", "an array"),
    ("a map", "a table"),
    ("u8", "an integer"),
    ("u32", "an integer"),
    ("u64", "an integer"),
    ("i32", "an integer"),
    ("f64", "a number"),
];

/// What may stand between the names of a list as serde writes one:
/// `` one of `a`, `b` ``, `` `a` or `b` `` and `` `a` ``.
const LIST_GLUE: [&str; 4] = ["", "one of ", ", ", " or "];

/// Turn a parser error into one line with the line number. Nothing the
/// parser says is passed on. Its rendering repeats the offending line and its
/// message quotes the offending value, and either may be a token that was
/// written in the wrong place; standard error is read by the assistant that
/// started the command. [`shape_problem`] says the same in fixed words.
pub(super) fn shape_error(text: &str, error: &toml::de::Error) -> Error {
    let problem = shape_problem(error.message());
    match error.span() {
        Some(span) => Error::Config(format!("line {}: {problem}", line_of(text, span.start))),
        None => Error::Config(problem),
    }
}

/// What a parser message says, rebuilt from the kind of thing that was found
/// and the kind that was expected. The parser's sentence is only used to
/// tell the cases apart; a message of no known kind becomes [`UNREADABLE`].
pub(super) fn shape_problem(message: &str) -> String {
    if let Some(found) = message.strip_prefix("invalid type: ") {
        let (found, expected) = (kind_found(found), kind_expected(message));
        format!("wrong kind of value: found {found}, expected {expected}")
    } else if message.starts_with("unknown variant ") {
        let choices = names_in(expectation(message));
        choices.map_or_else(
            || "this is none of the choices of this key".to_string(),
            |choices| format!("this is none of the choices {choices}"),
        )
    } else if message.starts_with("unknown field ") {
        let keys = names_in(expectation(message));
        keys.map_or_else(
            || "unknown key".to_string(),
            |keys| format!("unknown key; the keys here are {keys}"),
        )
    } else if let Some(key) = message.strip_prefix("missing field ") {
        names_in(key).map_or_else(
            || "a key is missing".to_string(),
            |key| format!("the key {key} is missing"),
        )
    } else {
        fixed_problem(message).to_string()
    }
}

/// The problem behind a parser message that names nothing: a key set twice,
/// a number the key has no room for, a choice that is not a string. Anything
/// else is [`UNREADABLE`].
fn fixed_problem(message: &str) -> &'static str {
    if message.starts_with("duplicate key") {
        "this key is set twice"
    } else if message.starts_with("invalid value: ") {
        "a number that is out of range for this key"
    } else if message == "wanted string or table" {
        "wrong kind of value: expected a string"
    } else {
        UNREADABLE
    }
}

/// The kind of value the parser found, from the text after `invalid type: `.
fn kind_found(found: &str) -> &'static str {
    let kind = KINDS_FOUND
        .iter()
        .find(|(theirs, _)| found.starts_with(theirs));
    kind.map_or("something else", |(_, ours)| ours)
}

/// The kind of value the parser expected, from its whole message.
fn kind_expected(message: &str) -> &'static str {
    let expected = expectation(message);
    if expected.starts_with("struct ") {
        return "a table";
    }
    let kind = KINDS_EXPECTED
        .iter()
        .find(|(theirs, _)| *theirs == expected);
    kind.map_or("something else", |(_, ours)| ours)
}

/// What the parser expected: the text after the last `, expected ` of its
/// message. The last one, because a value quoted earlier in the message may
/// hold those words itself. The parser takes this text from the code, never
/// from the file, and its callers still pass it on only through a table or
/// through [`names_in`].
fn expectation(message: &str) -> &str {
    let split = message.rsplit_once(", expected ");
    split.map_or("", |(_, expected)| expected)
}

/// The names of a list as serde writes one, each in backticks and joined by
/// commas, or `None` when `list` is anything else. A name is a key or a
/// choice of this file: lower-case letters, digits, `_` and `-`. The check is
/// strict so that a value from the file, were it ever to reach this place,
/// would not get through it.
pub(super) fn names_in(list: &str) -> Option<String> {
    // Split at the backticks, a list has a name at every second place and
    // what joins the names at the places between. It ends outside a name,
    // so there is one place more than twice the names.
    let pieces: Vec<&str> = list.split('`').collect();
    let names: Vec<&str> = pieces.iter().skip(1).step_by(2).copied().collect();
    let mut glue = pieces.iter().step_by(2);
    let is_list = !names.is_empty()
        && pieces.len() == 2 * names.len() + 1
        && glue.all(|piece| LIST_GLUE.contains(piece))
        && names.iter().all(|name| is_listed_name(name));
    let quoted = names.iter().map(|name| format!("`{name}`"));
    is_list.then(|| quoted.collect::<Vec<String>>().join(", "))
}

/// Whether `name` may be shown as a key or a choice: not empty, and made of
/// lower-case ASCII letters, digits, `_` and `-`.
pub(super) fn is_listed_name(name: &str) -> bool {
    let is_listed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
    !name.is_empty() && name.chars().all(is_listed)
}

/// The one-based line that holds the byte at `offset`.
pub(super) fn line_of(text: &str, offset: usize) -> usize {
    let newlines = text.bytes().take(offset).filter(|byte| *byte == b'\n');
    newlines.count() + 1
}
