//! Reading hook payloads without ever keeping the prompt in them.
//!
//! Each adapter declares a struct with the few members it uses. Every other
//! member, the prompt first of all, is skipped by the parser unread.

use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer, IgnoredAny};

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
