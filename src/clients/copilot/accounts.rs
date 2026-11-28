//! The accounts a Copilot directory says it is signed in to.

use std::path::Path;

use serde_json::Value;

use crate::install;

/// The file of the client's directory that names the signed-in accounts; see
/// the module doc of [`super`].
pub(super) const CONFIG_FILE: &str = "config.json";

/// The most logins one directory reports.
const MAX_LOGINS: usize = 8;

/// The logins in `loggedInUsers` of `dir/config.json`, in file order and each
/// once. A file that is missing, is not JSON, or has no such list says none.
/// A login that holds anything but the characters a GitHub login has is left
/// out, because the text is shown to the user and written into a
/// configuration.
pub(super) fn logins(dir: &Path) -> Vec<String> {
    let text = install::read_text(&dir.join(CONFIG_FILE)).ok().flatten();
    let value = text.and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let users = value
        .as_ref()
        .and_then(|value| value.get("loggedInUsers"))
        .and_then(Value::as_array);
    let mut found: Vec<String> = Vec::new();
    for login in users
        .into_iter()
        .flatten()
        .filter_map(|user| user.get("login").and_then(Value::as_str))
        .filter(|login| is_login(login))
    {
        if !found.iter().any(|known| known == login) {
            found.push(login.to_string());
        }
    }
    found.truncate(MAX_LOGINS);
    found
}

/// Whether `text` can be a GitHub login: ASCII letters, digits, `-`, `_` and
/// `.` (enterprise logins carry the last two), at most 64 characters.
fn is_login(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}
