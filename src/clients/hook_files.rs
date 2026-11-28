//! What the adapters that write hook files share.

use std::path::PathBuf;

use crate::clients::FilePlan;
use crate::error::Result;
use crate::install::{self, Shell};

/// The shell a client runs hook commands in: a POSIX shell, and `cmd.exe` on
/// Windows. The platform is passed in so that a test on any system can check
/// both.
pub(super) fn platform_shell(windows: bool) -> Shell {
    if windows { Shell::Cmd } else { Shell::Posix }
}

/// The plan for a hook file that is ours alone, or `None` when there is
/// nothing to do: a removal (empty `content`) of a file that is not there.
/// The file is written whole and gets no backup, since nothing in it is worth
/// keeping.
pub(super) fn own_file_plan(path: PathBuf, content: &str, what: &str) -> Result<Option<FilePlan>> {
    let before = install::read_text(&path)?;
    if content.is_empty() && before.is_none() {
        return Ok(None);
    }
    Ok(Some(FilePlan {
        path,
        content: content.to_string(),
        what: what.to_string(),
        before,
        backup: false,
    }))
}
