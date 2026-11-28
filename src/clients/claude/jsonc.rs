//! Reading a settings file, and telling JSON with comments from damaged
//! JSON.

use std::path::Path;

use serde_json::{Map, Value};

use crate::error::{Error, Result};

/// Read a settings file, which must hold a JSON object. Anything else is an
/// error and not an empty start: the file belongs to the user, and a plan
/// made from nothing would overwrite it.
///
/// A file that is an object only in the dialect with comments and trailing
/// commas is refused as well, and told apart in the message: it could be
/// read, but writing it again would lose every comment in it.
pub(super) fn parse_settings(path: &Path, text: &str) -> Result<Map<String, Value>> {
    // The parser's message can quote the file, so it is not passed on.
    if let Ok(Value::Object(settings)) = serde_json::from_str(text) {
        return Ok(settings);
    }
    let path = path.display();
    Err(Error::Config(if is_json_with_comments(text) {
        format!(
            "{path} is JSON with comments or a trailing comma, which tokendealer cannot write \
             again without losing them, so the file is left as it is"
        )
    } else {
        format!("{path} does not hold a JSON object and is left as it is")
    }))
}

/// Whether `text` holds a JSON object once its comments and trailing commas
/// are taken out, and only then: the dialect some editors keep settings
/// files in.
fn is_json_with_comments(text: &str) -> bool {
    let plain = without_trailing_commas(&without_comments(text));
    plain != text && matches!(serde_json::from_str(&plain), Ok(Value::Object(_)))
}

/// `text` without its `//` and `/* */` comments. What stands inside a JSON
/// text, between double quotes, is no comment and stays. A block comment
/// that never ends is left in, so that such a file stays unreadable.
pub(super) fn without_comments(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text.chars();
    let mut in_text = false;
    while let Some(c) = rest.next() {
        let ahead = rest.as_str();
        if in_text {
            in_text = copy_in_text(c, &mut rest, &mut plain);
        } else if c == '/' && ahead.starts_with('/') {
            // The line break stays: it still parts two lines.
            let comment = ahead.find('\n').unwrap_or(ahead.len());
            rest = ahead.get(comment..).unwrap_or_default().chars();
        } else if let Some(after) = block_comment_end(c, ahead) {
            rest = after.chars();
        } else {
            in_text = c == '"';
            plain.push(c);
        }
    }
    plain
}

/// What follows a block comment, when `c` and the text `ahead` of it open
/// one that is also closed. `None` for anything else.
fn block_comment_end(c: char, ahead: &str) -> Option<&str> {
    let inside = ahead.strip_prefix('*').filter(|_| c == '/')?;
    let (_, after) = inside.split_once("*/")?;
    Some(after)
}

/// `text` without the commas that stand in front of a closing brace or
/// bracket, with nothing but whitespace in between. A comma inside a JSON
/// text stays.
pub(super) fn without_trailing_commas(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text.chars();
    let mut in_text = false;
    while let Some(c) = rest.next() {
        if in_text {
            in_text = copy_in_text(c, &mut rest, &mut plain);
        } else if c != ',' || !rest.as_str().trim_start().starts_with(['}', ']']) {
            in_text = c == '"';
            plain.push(c);
        }
    }
    plain
}

/// Copy one character from inside a JSON text and say whether the text goes
/// on after it. A backslash is copied together with the character it
/// escapes, so that an escaped quote does not end the text.
fn copy_in_text(c: char, rest: &mut std::str::Chars, plain: &mut String) -> bool {
    plain.push(c);
    if c == '\\' {
        plain.extend(rest.next());
    }
    c != '"'
}
