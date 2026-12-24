//! What a command leaves behind, and the one place that prints it.

use std::io::{self, Write};
use std::sync::{Mutex, PoisonError};

use super::NAME;
use crate::clients::HookOutput;
use crate::error::Error;
use crate::render;

/// What a command leaves behind. Every handler returns one and only [`run`]
/// prints it, so that a test can look at an answer without capturing a
/// stream. The one exception is the client a task is handed to: it writes to
/// the streams it inherits.
///
/// [`run`]: super::run
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Output {
    /// Written to standard output.
    pub(super) stdout: String,
    /// Written to standard error.
    pub(super) stderr: String,
    /// The exit code.
    pub(super) code: i32,
}

impl Output {
    /// Text for standard output, and success.
    pub(super) fn text(stdout: String) -> Self {
        Self {
            stdout,
            ..Self::default()
        }
    }

    /// An error as every command but the two guarded ones ends on it:
    /// `tokendealer: <message>` on standard error and the error's exit code.
    /// The message is made printable and stays one line, as [`fault_line`]
    /// has it: it may name a path or quote a client, and a directory of a
    /// cloned repository can be called anything, an escape sequence for the
    /// terminal included.
    pub(super) fn failure(error: &Error) -> Self {
        Self {
            stderr: fault_line(error),
            code: error.exit_code(),
            ..Self::default()
        }
    }

    /// A mistake on the command line in the words of the argument parser,
    /// which take several lines: `tokendealer: ` and `text` on standard
    /// error with the exit code of a usage error. The lines stay lines, and
    /// each is made printable, because the text repeats what was typed. A
    /// line break in what was typed therefore still starts a line: it comes
    /// from whoever wrote the command line, who is also the one to read the
    /// answer, and not from a file or a client.
    pub(super) fn usage(text: &str) -> Self {
        let message = format!("{NAME}: {text}");
        let printable = |line: &str| format!("{}\n", render::printable(line));
        Self {
            stderr: message.lines().map(printable).collect(),
            code: Error::Usage(String::new()).exit_code(),
            ..Self::default()
        }
    }

    /// Add one line to standard output.
    pub(super) fn push_line(&mut self, line: &str) {
        self.stdout.push_str(line);
        self.stdout.push('\n');
    }

    /// Say on standard error that the pot `id` failed with `error`. The first
    /// failure decides the exit code; later ones are shown and change nothing.
    /// The line is made printable, because a client's message is not our text.
    pub(super) fn push_pot_failure(&mut self, id: &str, error: &Error) {
        let line = render::printable(&format!("{NAME}: {id}: {error}"));
        self.stderr.push_str(&line);
        self.stderr.push('\n');
        if self.code == 0 {
            self.code = error.exit_code();
        }
    }
}

impl From<HookOutput> for Output {
    /// What an adapter wants a hook process to write is written as it is.
    fn from(answer: HookOutput) -> Self {
        Self {
            stdout: answer.stdout,
            stderr: answer.stderr,
            code: answer.exit,
        }
    }
}

/// Held while [`emit`] writes, and `true` once it has written. The watchdog
/// takes it before it ends the process, so that it never cuts an answer in
/// half and never ends with 0 a process that has written an answer whose
/// exit code is another.
pub(super) static EMITTED: Mutex<bool> = Mutex::new(false);

/// Print what a command left behind and return its exit code. A reader that
/// has gone away is no reason to fail, and `print!` would even panic on it,
/// so the write is allowed to fail in silence.
///
/// The write happens under [`EMITTED`], so that the watchdog of a guarded
/// command waits for it instead of ending the process in the middle of it.
pub(super) fn emit(output: &Output) -> i32 {
    let mut emitted = EMITTED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut stdout = io::stdout().lock();
    let _ = stdout.write_all(output.stdout.as_bytes());
    let _ = stdout.flush();
    let _ = io::stderr().lock().write_all(output.stderr.as_bytes());
    *emitted = true;
    output.code
}

/// The one line a command writes to standard error about what went wrong:
/// `tokendealer: <message>`, with its line end. A guarded command writes it
/// itself and every other one through [`Output::failure`]. It is one line
/// whatever the message holds, because a client may show it to the user.
pub(super) fn fault_line(error: &Error) -> String {
    format!("{}\n", render::printable(&format!("{NAME}: {error}")))
}
