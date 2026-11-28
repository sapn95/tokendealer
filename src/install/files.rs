//! Reading the files `install` is about to change.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// The most a hook or settings file may hold to be read as text. These files
/// are a few kilobytes; the limit keeps a huge or endless file out of memory.
pub(super) const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;

/// Read a text file. A missing file is `Ok(None)`.
pub fn read_text(path: &Path) -> Result<Option<String>> {
    // One byte more than allowed is enough to tell that the file is too long.
    let Some(bytes) = read_up_to(path, MAX_TEXT_BYTES.saturating_add(1))? else {
        return Ok(None);
    };
    if bytes.len() > MAX_TEXT_BYTES {
        return Err(invalid(path, format!("longer than {MAX_TEXT_BYTES} bytes")));
    }
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Some(text)),
        Err(_) => Err(invalid(path, "not UTF-8 text".to_string())),
    }
}

/// The first `limit` bytes of a file, or `None` when there is no such file.
/// Every read of a user's file goes through here, so none is unbounded.
pub(super) fn read_up_to(path: &Path, limit: usize) -> Result<Option<Vec<u8>>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(Error::io(path, source)),
    };
    let limit = u64::try_from(limit).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|source| Error::io(path, source))?;
    Ok(Some(bytes))
}

/// An error for a file that can be read but not used, naming the file.
fn invalid(path: &Path, why: String) -> Error {
    Error::io(path, io::Error::new(io::ErrorKind::InvalidData, why))
}

/// The path of a file next to `path`: its name with `suffix` appended.
pub(super) fn sibling(path: &Path, suffix: &str) -> Result<PathBuf> {
    let Some(name) = path.file_name() else {
        let source = io::Error::new(io::ErrorKind::InvalidInput, "not the path of a file");
        return Err(Error::io(path, source));
    };
    let mut name = name.to_os_string();
    name.push(suffix);
    Ok(path.with_file_name(name))
}

/// Create `dir` and the directories above it that are missing. On Unix the
/// new ones are for their owner only, as the state directory is; directories
/// that exist are left alone.
pub fn create_private_dirs(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Create the file `path` with `text` in it, on Unix readable and writable
/// by its owner only: a configuration may name accounts and directories that
/// are nobody else's business. A file, a link or anything else of that name
/// makes this fail with `AlreadyExists`, and nothing is written.
///
/// A write that fails part way removes the file this call created, so that no
/// incomplete file is left to be taken for somebody's work.
pub fn write_new_private(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    create_filled(path, |file| file.write_all(text.as_bytes()))
}

/// Create `path` for its owner alone, let `fill` write it, and remove it
/// again when `fill` fails. The file that made `create_new` fail is not ours
/// and is never removed.
pub(super) fn create_filled(
    path: &Path,
    fill: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    let filled = fill(&mut file);
    if filled.is_err() {
        // Best effort: the error that is reported is the one that stopped us.
        let _ = fs::remove_file(path);
    }
    filled
}
