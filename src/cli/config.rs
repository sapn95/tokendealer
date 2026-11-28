//! `tokendealer config`: the example, the place of the file, what the file
//! holds, or a first file.

use std::io::{self, Write};
use std::path::Path;

use super::args::ConfigAction;
use super::config_report::config_report;
use super::output::Output;
use super::scene::this_program;
use crate::config::{self, Config};
use crate::dealer;
use crate::error::{Error, Result};
use crate::paths::{self, Dirs};
use crate::render;

/// `tokendealer config`: the example, the place of the file, what the file
/// holds, or a first file. None of them opens the state directory: looking
/// at the configuration must not create anything there. The example is
/// answered without a look at this machine; the others only need to know
/// where things are.
pub(super) fn run(action: &ConfigAction) -> Result<Output> {
    let dirs = || paths::dirs(&paths::process_env);
    match action {
        ConfigAction::Example => Ok(Output::text(config::EXAMPLE.to_string())),
        ConfigAction::Path => Ok(show_path(&dirs()?)),
        ConfigAction::Check => check(&dirs()?),
        ConfigAction::Init => init(&dirs()?, &this_program(&paths::process_env).word),
    }
}

/// `config path`: where the configuration file is expected.
fn show_path(dirs: &Dirs) -> Output {
    Output::text(format!("{}\n", dirs.config_file.display()))
}

/// `config check`: read the file and say what it holds; see
/// [`config_report`].
pub(super) fn check(dirs: &Dirs) -> Result<Output> {
    let config = Config::load(&dirs.config_file)?;
    let rules = dealer::path_rules(&config, &dirs.home);
    Ok(Output::text(config_report(
        &dirs.config_file,
        &config,
        &rules,
    )))
}

/// `config init`: write the example configuration where `config path` says,
/// creating the directory above it, and say what to do next. `program` is
/// how this program is named in a command.
///
/// A file that is there is never written over: it may be a configuration
/// somebody wrote, and the refusal names it. The file is written by this
/// program and not through a redirection of `config example`, because a
/// shell decides the encoding of what it redirects, and Windows PowerShell
/// writes UTF-16, which is then refused as a configuration.
///
/// Where the directory cannot be made because a file stands in its place or
/// above it, the answer names that file; see [`file_in_the_way`].
pub(super) fn init(dirs: &Dirs, program: &str) -> Result<Output> {
    let file = &dirs.config_file;
    if let Some(dir) = file.parent() {
        create_private_dirs(dir).map_err(|source| no_directory(dir, file, source))?;
    }
    match write_new_file(file, config::EXAMPLE) {
        Ok(()) => {
            let path = file.display();
            let line = format!("{path}: written; edit it, then run: {program} config check");
            let mut output = Output::default();
            output.push_line(&render::printable(&line));
            Ok(output)
        }
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => Err(already_there(file)),
        Err(source) => Err(Error::io(file, source)),
    }
}

/// Why the directory `dir` for the configuration `file` could not be made.
/// With a file in the way the system only says `File exists` or `Not a
/// directory`, and which of the two depends on the system; so the file is
/// looked for and named, with what to do about it. Anything else, such as a
/// directory that takes no write, is the system's own error with the path.
fn no_directory(dir: &Path, file: &Path, source: io::Error) -> Error {
    match file_in_the_way(dir) {
        Some(blocker) => Error::Config(format!(
            "{} is a file, so no directory can be made there for {}; move the file away, or \
             name another place for the configuration in TOKENDEALER_CONFIG",
            blocker.display(),
            file.display()
        )),
        None => Error::io(dir, source),
    }
}

/// The file that keeps the directory `dir` from being made: the nearest
/// path at or above it that exists, when that is no directory. `None` when
/// the nearest thing that exists is a directory, which leaves other reasons.
pub(super) fn file_in_the_way(dir: &Path) -> Option<&Path> {
    let nearest = dir.ancestors().find(|path| path.exists())?;
    (!nearest.is_dir()).then_some(nearest)
}

/// The refusal of `config init` for a place that is taken.
fn already_there(file: &Path) -> Error {
    Error::Config(format!(
        "{} is there already and is not written over; move it away first, or print the example \
         with `tokendealer config example`",
        file.display()
    ))
}

/// Create `dir` and the directories above it that are missing. On Unix the
/// new ones are for their owner only, as the state directory is; directories
/// that exist are left alone.
fn create_private_dirs(dir: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Create the file `path` with `text` in it, on Unix readable and writable
/// by its owner only: a configuration may name accounts and directories that
/// are nobody else's business. A file, a link or anything else of that name
/// makes this fail with `AlreadyExists`, and nothing is written.
fn write_new_file(path: &Path, text: &str) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())
}
