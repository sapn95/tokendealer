//! What the usage scans of Kiro and Copilot have in common: a byte budget and
//! the checks that tell a log still being appended to from one written anew.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::time::Unix;

/// How many more bytes of logs a scan may read; `None` is no limit.
pub(super) struct Budget(Option<u64>);

impl Budget {
    /// A budget of `limit` bytes, or no limit at all.
    pub(super) fn new(limit: Option<u64>) -> Self {
        Self(limit)
    }

    /// Whether nothing more may be read.
    pub(super) fn is_spent(&self) -> bool {
        self.0 == Some(0)
    }

    /// Take `bytes` that were read off what is left.
    pub(super) fn spend(&mut self, bytes: u64) {
        self.0 = self.0.map(|left| left.saturating_sub(bytes));
    }
}

/// A file's modification time in whole seconds, or 0 where the system does
/// not say or says a time before 1970. It is only ever compared with an
/// earlier answer for the same file.
pub(super) fn modified_secs(meta: &fs::Metadata) -> Unix {
    let since_epoch = |modified: SystemTime| modified.duration_since(UNIX_EPOCH).ok();
    let seconds = meta.modified().ok().and_then(since_epoch);
    seconds.map_or(0, |span| i64::try_from(span.as_secs()).unwrap_or(i64::MAX))
}

/// Whether the byte of `file` right before `offset` is a newline: the offset
/// of a scan always follows a line, except inside one too long to keep. A log
/// that was written anew has other bytes there more often than not. An offset
/// of zero has no byte before it and counts as the start of a line.
pub(super) fn follows_a_newline(file: &mut File, offset: u64) -> io::Result<bool> {
    let Some(before) = offset.checked_sub(1) else {
        return Ok(true);
    };
    file.seek(SeekFrom::Start(before))?;
    let mut byte = [0_u8; 1];
    file.read_exact(&mut byte)?;
    Ok(byte == *b"\n")
}
