//! The `require` entries of a pot: proof that its client is signed in to the
//! account the pot is meant for.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use crate::config::{Pot, Require};
use crate::dealer::World;
use crate::error::Result;
use crate::paths;

use super::refuse;

/// How much of a `require` file is searched for its text.
pub(super) const MAX_REQUIRE_BYTES: u64 = 1024 * 1024;

/// Step 5 of [`choose`](fn@super::choose): every `require` entry of the pot must hold. This is
/// how a pot proves it is signed in to the account it is meant for. `doctor`
/// asks the same question for every pot, without handing anything over.
pub(crate) fn check_require(world: &World, pot: &Pot) -> Result<()> {
    let fault = pot
        .require
        .iter()
        .find_map(|entry| Some((entry, require_fault(entry, &world.dirs.home)?)));
    match fault {
        // The file is named as the configuration names it; what it holds and
        // what it should hold stay out of the message.
        Some((entry, fault)) => refuse(format!(
            "the pot {} requires the file {}, {fault}; sign the client in to the account the \
             pot is meant for, or correct the require entry",
            pot.id, entry.file
        )),
        None => Ok(()),
    }
}

/// What is wrong with a `require` entry, or `None` when it holds.
pub(super) fn require_fault(entry: &Require, home: &Path) -> Option<&'static str> {
    let path = paths::expand_tilde(&entry.file, home);
    // A relative path would name another file in every directory a task is
    // started from, and one the assistant can write.
    if !path.is_absolute() {
        return Some("which is not an absolute path");
    }
    // A pipe or a device in place of the file could block for good.
    if !fs::metadata(&path).is_ok_and(|meta| meta.is_file()) {
        return Some("which is not there as a regular file");
    }
    let text = entry.contains.as_ref()?;
    (!file_contains(&path, text)).then_some("which does not hold the text the entry asks for")
}

/// Whether the first [`MAX_REQUIRE_BYTES`] of a file contain `text`. A file
/// that cannot be read contains nothing.
pub(super) fn file_contains(path: &Path, text: &str) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut bytes = Vec::new();
    let read = file.take(MAX_REQUIRE_BYTES).read_to_end(&mut bytes);
    // The search is on bytes, so that a file that is not UTF-8 all the way
    // through can still prove its account.
    let needle = text.as_bytes();
    read.is_ok() && (needle.is_empty() || bytes.windows(needle.len()).any(|part| part == needle))
}
