//! One error type for the whole crate.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

/// Everything that can go wrong, grouped by what the caller does about it.
#[derive(Debug)]
pub enum Error {
    /// The configuration file is missing, unreadable or invalid.
    Config(String),
    /// A file or directory could not be read or written.
    Io {
        /// The path the operation was aimed at.
        path: PathBuf,
        /// What the operating system said.
        source: io::Error,
    },
    /// A rule refused the request: no profile, or a pot outside the profile.
    Policy(String),
    /// A client is missing, failed, or printed something unreadable.
    Client(String),
    /// The command line asked for something that does not exist.
    Usage(String),
}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// Wrap an I/O error together with the path it happened on.
    pub fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    /// The process exit code for this error, so a script can tell a refusal
    /// from a broken installation.
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Io { .. } => 1,
            Self::Usage(_) => 2,
            Self::Policy(_) => 3,
            Self::Config(_) => 4,
            Self::Client(_) => 5,
        }
    }
}

impl fmt::Display for Error {
    /// The message as it is printed behind `tokendealer: `. Each kind says
    /// what it is first, so that a refusal can be told from a broken setup
    /// by its words as well as by its exit code; a usage error is the
    /// sentence alone. An I/O error names the path it happened on.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(text) => write!(f, "configuration: {text}"),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Policy(text) => write!(f, "refused: {text}"),
            Self::Client(text) => write!(f, "client: {text}"),
            Self::Usage(text) => write!(f, "{text}"),
        }
    }
}

impl std::error::Error for Error {
    /// What the operating system said, for an I/O error; the other kinds
    /// are made here and have nothing behind them.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_tell_a_refusal_from_a_broken_setup() {
        let io = Error::io(Path::new("x"), io::Error::other("boom"));
        let codes = [
            io.exit_code(),
            Error::Usage(String::new()).exit_code(),
            Error::Policy(String::new()).exit_code(),
            Error::Config(String::new()).exit_code(),
            Error::Client(String::new()).exit_code(),
        ];
        assert_eq!(codes, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn an_io_error_names_its_path() {
        let error = Error::io(Path::new("some/file.json"), io::Error::other("boom"));
        assert_eq!(error.to_string(), "some/file.json: boom");
    }
}
