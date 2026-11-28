//! Reading hook payloads without ever keeping the prompt in them.
//!
//! Each adapter declares a struct with the few members it uses. Every other
//! member, the prompt first of all, is skipped by the parser unread.

use serde::Deserialize;
use std::fmt;

use serde::de::{DeserializeOwned, Deserializer, IgnoredAny, MapAccess, Visitor};

use crate::clients::Tool;
use crate::error::{Error, Result};

/// One member of a hook payload: text, or any other value, which is read
/// past and not kept.
#[derive(Deserialize)]
#[serde(untagged)]
enum Member {
    /// A JSON string.
    Text(String),
    /// Anything else.
    Other(IgnoredAny),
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
    Ok(match Member::deserialize(deserializer)? {
        Member::Text(text) if !text.is_empty() => Some(text),
        Member::Text(_) | Member::Other(_) => None,
    })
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

/// The `command` member of a tool input, which is all tokendealer asks of
/// it. It is read from an object only: a JSON array holding a text would
/// otherwise be read as the struct's members one by one, and a tool input
/// that is no object would then have a command.
struct ToolInput {
    /// The command line, when the tool takes one as text.
    command: Option<String>,
}

impl<'de> Deserialize<'de> for ToolInput {
    /// Ask for a map, which is also what refuses every other kind of value.
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_map(InputVisitor)
    }
}

/// Reads the members of a tool input and keeps `command`.
struct InputVisitor;

impl<'de> Visitor<'de> for InputVisitor {
    type Value = ToolInput;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a tool input object")
    }

    fn visit_map<A>(self, mut map: A) -> std::result::Result<ToolInput, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut command = None;
        while let Some(key) = map.next_key::<String>()? {
            if key == COMMAND {
                command = match map.next_value::<Member>()? {
                    Member::Text(text) if !text.is_empty() => Some(text),
                    Member::Text(_) | Member::Other(_) => None,
                };
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(ToolInput { command })
    }
}

/// The member of a tool input that holds a command line.
const COMMAND: &str = "command";

/// A tool input as a payload carries it: an object, or anything else.
#[derive(Deserialize)]
#[serde(untagged)]
enum Input {
    /// An object; its `command` is looked at, every other member is read
    /// past.
    Object(ToolInput),
    /// Anything else.
    Other(IgnoredAny),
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
    Ok(match Input::deserialize(deserializer)? {
        Input::Object(input) => input.command,
        Input::Other(_) => None,
    })
}

/// The tool of an event from what a payload says of it: `None` when it says
/// nothing.
pub(super) fn tool_of(name: Option<String>, command: Option<String>) -> Option<Tool> {
    (name.is_some() || command.is_some()).then(|| Tool {
        name: name.unwrap_or_default(),
        command,
    })
}
