//! Reading the file: bounded, as text, with a clear word for each way it can
//! fail.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use crate::error::{Error, Result};

/// The most text [`Config::load`](super::Config::load) reads. A real file is a few kilobytes; the
/// bound keeps a wrong path, such as a log or a device, from filling memory.
pub(super) const MAX_BYTES: u64 = 1024 * 1024;

/// The byte order mark as a character. Editors on Windows put it in front
/// of UTF-8 text, and so does `Out-File -Encoding utf8` in Windows PowerShell.
pub(super) const BYTE_ORDER_MARK: char = '\u{feff}';

/// The byte order mark at the start of UTF-16 text, low byte first.
pub(super) const UTF16_LE_MARK: [u8; 2] = [0xFF, 0xFE];

/// The byte order mark at the start of UTF-16 text, high byte first.
const UTF16_BE_MARK: [u8; 2] = [0xFE, 0xFF];

/// Read the file as text, but no more than [`MAX_BYTES`] of it.
pub(crate) fn read_bounded(file: &Path) -> Result<String> {
    let handle = File::open(file).map_err(|error| unreadable(file, &error))?;
    read_bounded_from(handle, file)
}

/// [`read_bounded`] of a file that is open already, so that what was checked
/// on the handle is what is read. `file` is the path to name in a message.
pub(crate) fn read_bounded_from(handle: File, file: &Path) -> Result<String> {
    let mut bytes = Vec::new();
    // One byte more than allowed is asked for, to tell "full" from "too long".
    handle
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| unreadable(file, &error))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::Config(format!(
            "{} is larger than {MAX_BYTES} bytes",
            file.display()
        )));
    }
    text_of(file, bytes)
}

/// The bytes of a file as text. UTF-16 is refused with what it is and where
/// it usually comes from, because "not UTF-8" leaves a Windows user who
/// followed the quick start with nothing to go on. A byte order mark in
/// front of UTF-8 text is skipped: it is no part of the configuration.
pub(super) fn text_of(file: &Path, bytes: Vec<u8>) -> Result<String> {
    let file = file.display();
    if is_utf16(&bytes) {
        return Err(Error::Config(format!(
            "{file} is UTF-16 text, and a configuration has to be UTF-8. This is what Windows \
             PowerShell writes when output is redirected with `>`; write the file with \
             `| Out-File -Encoding utf8` instead"
        )));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| Error::Config(format!("{file} is not UTF-8 text")))?;
    match text.strip_prefix(BYTE_ORDER_MARK) {
        Some(rest) => Ok(rest.to_string()),
        None => Ok(text),
    }
}

/// Whether a file starts with the byte order mark of UTF-16, in either byte
/// order. Every system writes the mark the same way, so the rule needs no
/// platform to be told.
pub(super) fn is_utf16(bytes: &[u8]) -> bool {
    bytes.starts_with(&UTF16_LE_MARK) || bytes.starts_with(&UTF16_BE_MARK)
}

/// Why the file could not be read. A missing file is the first thing a new
/// user meets, so it says how to get one: `config init` first, because that
/// writes the file where it is looked for, and `config example` for whoever
/// wants to read it before anything is written.
fn unreadable(file: &Path, error: &io::Error) -> Error {
    let file = file.display();
    if error.kind() == io::ErrorKind::NotFound {
        return Error::Config(format!(
            "no configuration file at {file}; write one with `tokendealer config init`, or \
             print the example with `tokendealer config example`"
        ));
    }
    Error::Config(format!("cannot read {file}: {error}"))
}

/// Put the file's path in front of a configuration error, so that a message
/// from a hook says which file to open.
pub(crate) fn in_file(file: &Path, error: Error) -> Error {
    match error {
        Error::Config(text) => Error::Config(format!("{}: {text}", file.display())),
        other => other,
    }
}
