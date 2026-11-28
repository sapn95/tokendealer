//! The names and keys of state files: what text from outside may become, and
//! where each kind of record lives.

use crate::clients::ClientKind;

use super::lock::LOCK_FILE;

/// The longest name [`safe_name`] returns.
pub(super) const MAX_NAME_CHARS: usize = 80;

/// The Windows device names that have no number: a file of such a name,
/// whatever its extension, opens the device instead.
const DEVICE_NAMES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

/// The Windows device names that end in one digit from 1 to 9.
const NUMBERED_DEVICES: [&str; 2] = ["COM", "LPT"];

/// Turn text from outside into one safe file-name component: every character
/// other than `A-Z a-z 0-9 . _ -` becomes `_`, the result is cut to 80
/// characters, and an empty result or one made only of dots becomes `_`.
///
/// A result whose part before the first dot is a Windows device name (`CON`,
/// `PRN`, `AUX`, `NUL`, `COM1` to `COM9`, `LPT1` to `LPT9`, in any case) gets
/// `_` in front and is cut to 80 characters again. That holds on every
/// system, so that a state directory can be moved from one to another.
///
/// Two different inputs may map to the same name; that is accepted for ids
/// that are random to begin with.
pub fn safe_name(text: &str) -> String {
    let name: String = text
        .chars()
        .take(MAX_NAME_CHARS)
        .map(|c| if is_name_char(c) { c } else { '_' })
        .collect();
    // `.` and `..` mean a directory, and a name of dots alone is trimmed to
    // nothing on Windows.
    if name.chars().all(|c| c == '.') {
        return "_".to_string();
    }
    if is_device_name(&name) {
        return format!("_{name}").chars().take(MAX_NAME_CHARS).collect();
    }
    name
}

/// Whether [`safe_name`] keeps a character as it is.
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// Whether Windows would open a device for a file of this name. Windows looks
/// at the part before the first dot only and does not tell upper case from
/// lower case, so `nul.json` is the device `NUL`.
fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    DEVICE_NAMES.contains(&stem.as_str())
        || NUMBERED_DEVICES
            .iter()
            .any(|device| stem.strip_prefix(device).is_some_and(is_device_number))
}

/// Whether `text` is the number of a `COM` or `LPT` device: one digit from 1
/// to 9.
fn is_device_number(text: &str) -> bool {
    matches!(text.as_bytes(), [b'1'..=b'9'])
}

/// The key of a pot's reading.
pub fn reading_key(pot_id: &str) -> String {
    format!("pots/{}.json", safe_name(pot_id))
}

/// The key of the directory that holds a client's session records.
pub fn sessions_dir(client: ClientKind) -> String {
    format!("sessions/{}", client.as_str())
}

/// The key of one session's record.
pub fn session_key(client: ClientKind, session_id: &str) -> String {
    format!("{}/{}.json", sessions_dir(client), safe_name(session_id))
}

/// What is wrong with a key, or `None` for a key that may become a path. The
/// rules are the same on every system, so that a key which works on one
/// machine works on all of them.
pub(super) fn key_fault(key: &str) -> Option<&'static str> {
    if key.is_empty() {
        return Some("is empty");
    }
    if key.starts_with('/') {
        return Some("is absolute");
    }
    if key.contains('\\') {
        return Some("contains a backslash");
    }
    // On Windows a colon starts a drive (`C:x` leaves the root) or names a
    // stream inside a file.
    if key.contains(':') {
        return Some("contains a colon");
    }
    if key.contains('\0') {
        return Some("contains a NUL");
    }
    if key.split('/').any(str::is_empty) {
        return Some("has an empty component");
    }
    // `.` and `..` walk the tree, and Windows trims longer runs of dots away.
    if key.split('/').any(|part| part.chars().all(|c| c == '.')) {
        return Some("has a component made only of dots");
    }
    // A write to this key would rename a new file over the lock while another
    // process holds it. A volume that folds case, and Windows, which also
    // trims dots and blanks off the end of a name, reach the same file by
    // `.LOCK` or `.lock.`.
    if names_the_lock(key) {
        return Some("names the lock file");
    }
    None
}

/// Whether `key` leads to the lock file on some system: it is `.lock` in any
/// letter case, with any dots and blanks behind it.
fn names_the_lock(key: &str) -> bool {
    key.trim_end_matches(['.', ' '])
        .eq_ignore_ascii_case(LOCK_FILE)
}
