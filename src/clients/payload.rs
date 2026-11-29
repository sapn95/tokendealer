//! Reading hook payloads without ever keeping the prompt in them.
//!
//! Each adapter declares a struct with the few members it uses. Every other
//! member, the prompt first of all, is skipped by the parser unread.

use std::fmt;

use serde::Deserialize;
use serde::de::{
    DeserializeOwned, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor,
};

use crate::clients::Tool;
use crate::error::{Error, Result};

/// The `visit_*` methods of a visitor that reads every kind of value but text
/// and an object past, keeping none of it. JSON has no others.
macro_rules! read_past {
    () => {
        fn visit_bool<E>(self, _: bool) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_i64<E>(self, _: i64) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_u64<E>(self, _: u64) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_f64<E>(self, _: f64) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_seq<A>(self, seq: A) -> std::result::Result<Self::Value, A::Error>
        where
            A: SeqAccess<'de>,
        {
            IgnoredAny.visit_seq(seq).map(|_| None)
        }
    };
}

/// A visitor that keeps text and reads every other kind of value past, with
/// nothing buffered. A derived `untagged` enum cannot do this: it reads the
/// whole value into memory to pick a variant, which for an object means
/// unrelated members, such as the contents of a file, become values first.
struct TextOrIgnored;

impl<'de> Visitor<'de> for TextOrIgnored {
    type Value = Option<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any value")
    }

    /// Text is kept, unless it is empty: that names neither a session nor a
    /// directory nor a command.
    fn visit_str<E>(self, text: &str) -> std::result::Result<Self::Value, E> {
        Ok((!text.is_empty()).then(|| text.to_string()))
    }

    read_past!();

    fn visit_map<A>(self, map: A) -> std::result::Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        IgnoredAny.visit_map(map).map(|_| None)
    }
}

/// One member of a hook payload that may be text: text, or any other value,
/// which is read past and not kept.
struct Text(Option<String>);

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(TextOrIgnored).map(Self)
    }
}

/// Read a payload member that should be text, for `deserialize_with`. A
/// member of another type, `null` included, counts as absent instead of
/// failing the whole payload, and so does empty text: it names neither a
/// session nor a directory.
pub(super) fn text_or_absent<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    deserializer.deserialize_any(TextOrIgnored)
}

/// Read a hook payload, which must be a JSON object, into `T`. `unreadable`
/// is the message of the error for anything else. It says nothing about the
/// payload itself, and the parser's own message is not passed on: either
/// could quote the text of a prompt.
pub(super) fn read_object<T: DeserializeOwned>(
    payload: &str,
    unreadable: &'static str,
) -> Result<T> {
    let error = || Error::Client(unreadable.to_string());
    // A derived reader would take a JSON array for the struct as well, member
    // by member, so the object is asked for by its opening brace.
    if !payload.trim_start().starts_with('{') {
        return Err(error());
    }
    serde_json::from_str(payload).map_err(|_| error())
}

/// The member of a tool input that holds a command line.
const COMMAND: &str = "command";

/// Reads a tool input and keeps its `command` when that is text. Only an
/// object is looked into, and only for `command`: every other member is read
/// past with [`IgnoredAny`] and never becomes a value. Any other kind of
/// value, an array holding a text included, has no command.
///
/// With `json_text` a string is read as the JSON text of an object, which is
/// how Copilot documents its tool arguments; text that goes on after the
/// object is not what the client would run, and has no command.
struct InputVisitor {
    /// Whether a string holds the JSON of the tool input.
    json_text: bool,
}

impl<'de> Visitor<'de> for InputVisitor {
    type Value = Option<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a tool input")
    }

    fn visit_str<E>(self, text: &str) -> std::result::Result<Self::Value, E> {
        if !self.json_text {
            return Ok(None);
        }
        let mut inner = serde_json::Deserializer::from_str(text);
        let command = command_or_absent(&mut inner).ok().flatten();
        Ok(command.filter(|_| inner.end().is_ok()))
    }

    read_past!();

    fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut command = None;
        while let Some(key) = map.next_key::<String>()? {
            if key == COMMAND {
                command = map.next_value::<Text>()?.0;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(command)
    }
}

/// Read the tool input of a payload for `deserialize_with`, and keep only
/// its `command` when that is text. An input of another type, and an object
/// without a command, give none.
pub(super) fn command_or_absent<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    deserializer.deserialize_any(InputVisitor { json_text: false })
}

/// [`command_or_absent`] for a tool input that may also be given as text: a
/// string that holds the JSON of the input, as Copilot documents its
/// `toolArgs`. An object is read the same way, in case a version sends one.
/// Anything else, and text that is no JSON object or goes on after it, gives
/// none.
pub(super) fn command_in_json_or_object<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    deserializer.deserialize_any(InputVisitor { json_text: true })
}

/// The tool of an event from what a payload says of it: `None` when it says
/// nothing.
pub(super) fn tool_of(name: Option<String>, command: Option<String>) -> Option<Tool> {
    (name.is_some() || command.is_some()).then(|| Tool {
        name: name.unwrap_or_default(),
        command,
    })
}

/// The member of a prompt payload that holds the prompt. Claude Code, Kiro
/// and Copilot all call it so.
const PROMPT: &str = "prompt";

/// Whether the prompt of `payload` holds one of `words` as a word of its own,
/// without regard to case. The prompt is looked at inside the parser, as the
/// text the parser hands over, and never becomes a value of its own: the
/// answer is all that is kept of it (ADR 0006). A payload that is no JSON
/// object, or has no prompt that is text, holds none.
pub(crate) fn prompt_names_any(payload: &str, words: &[String]) -> bool {
    if words.is_empty() || !payload.trim_start().starts_with('{') {
        return false;
    }
    let mut parser = serde_json::Deserializer::from_str(payload);
    parser
        .deserialize_map(PromptVisitor { words })
        .unwrap_or(false)
}

/// Goes through the members of a payload and looks into `prompt` only.
struct PromptVisitor<'w> {
    /// The words looked for.
    words: &'w [String],
}

impl<'de> Visitor<'de> for PromptVisitor<'_> {
    type Value = bool;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a hook payload")
    }

    fn visit_map<A>(self, mut map: A) -> std::result::Result<bool, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut found = false;
        while let Some(key) = map.next_key::<String>()? {
            if key == PROMPT {
                found |= map.next_value_seed(WordSeed { words: self.words })?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(found)
    }
}

/// Reads one member and answers whether it is text that holds one of the
/// words. Any other kind of value is read past.
struct WordSeed<'w> {
    /// The words looked for.
    words: &'w [String],
}

impl<'de> DeserializeSeed<'de> for WordSeed<'_> {
    type Value = bool;

    fn deserialize<D>(self, deserializer: D) -> std::result::Result<bool, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for WordSeed<'_> {
    type Value = bool;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any value")
    }

    fn visit_str<E>(self, text: &str) -> std::result::Result<bool, E> {
        Ok(names_any(text, self.words))
    }

    fn visit_bool<E>(self, _: bool) -> std::result::Result<bool, E> {
        Ok(false)
    }

    fn visit_i64<E>(self, _: i64) -> std::result::Result<bool, E> {
        Ok(false)
    }

    fn visit_u64<E>(self, _: u64) -> std::result::Result<bool, E> {
        Ok(false)
    }

    fn visit_f64<E>(self, _: f64) -> std::result::Result<bool, E> {
        Ok(false)
    }

    fn visit_unit<E>(self) -> std::result::Result<bool, E> {
        Ok(false)
    }

    fn visit_seq<A>(self, seq: A) -> std::result::Result<bool, A::Error>
    where
        A: SeqAccess<'de>,
    {
        IgnoredAny.visit_seq(seq).map(|_| false)
    }

    fn visit_map<A>(self, map: A) -> std::result::Result<bool, A::Error>
    where
        A: MapAccess<'de>,
    {
        IgnoredAny.visit_map(map).map(|_| false)
    }
}

/// Whether `text` holds one of `words` as a word of its own. A word is a run
/// of letters, digits and combining marks; case does not count, and a vowel
/// written with a combining diaeresis counts as the same vowel written as one
/// character, as some keyboards and systems send it. So `überstüre` is found
/// in `Hook überstüre!`, and not in `überstürt`.
pub(crate) fn names_any(text: &str, words: &[String]) -> bool {
    let wanted: Vec<String> = words.iter().map(|word| folded(word)).collect();
    text.split(|c: char| !(c.is_alphanumeric() || is_combining(c)))
        .filter(|word| !word.is_empty())
        .any(|word| wanted.contains(&folded(word)))
}

/// `word` in lower case, with `a`, `o` and `u` followed by a combining
/// diaeresis written as `ä`, `ö` and `ü`, and `ß` written as `ss`, which is
/// what an upper-case `SS` turns back into.
fn folded(word: &str) -> String {
    word.to_lowercase()
        .replace("a\u{308}", "ä")
        .replace("o\u{308}", "ö")
        .replace("u\u{308}", "ü")
        .replace('ß', "ss")
}

/// Whether `c` is a combining mark of one of the blocks Unicode keeps for
/// them: the diacritical marks with their extended and supplementary blocks,
/// those for symbols, and the half marks. A mark belongs to the word it
/// stands in, so it never ends one.
fn is_combining(c: char) -> bool {
    matches!(
        c,
        '\u{300}'..='\u{36f}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe20}'..='\u{fe2f}'
    )
}

#[cfg(test)]
mod tests;
