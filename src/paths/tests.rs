use super::*;

/// Text that is not Unicode, as each system can hold it in a variable.
#[cfg(unix)]
fn not_unicode() -> OsString {
    use std::os::unix::ffi::OsStringExt;
    // 0x80 is a continuation byte with nothing to continue.
    OsString::from_vec(vec![b'x', 0x80])
}

/// Text that is not Unicode, as each system can hold it in a variable.
#[cfg(windows)]
fn not_unicode() -> OsString {
    use std::os::windows::ffi::OsStringExt;
    // 0xD800 is half of a surrogate pair with the other half missing.
    OsString::from_wide(&[u16::from(b'x'), 0xD800])
}

/// The machines the tests describe: one with the XDG layout and one with
/// the Windows layout, each as its own system spells its paths.
const UNIX_HOME: &str = "/home/example-user";
const WINDOWS_HOME: &str = "C:\\Users\\example-user";
const APPDATA: &str = "C:\\Users\\example-user\\AppData\\Roaming";
const LOCALAPPDATA: &str = "C:\\Users\\example-user\\AppData\\Local";

mod dirs;
mod resolve;
mod spelling;
mod tilde;
