//! The `tokendealer` binary: parse the command line, run it, exit with its code.

use std::process::ExitCode;

/// Hand the command line to [`tokendealer::cli::run`] and exit with the code
/// it returns. Everything else lives in the library, where it can be tested.
/// A code that does not fit a process exit code would be a fault of ours,
/// and ends as 1 so that it can never read as success.
fn main() -> ExitCode {
    let code = tokendealer::cli::run(std::env::args_os());
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
