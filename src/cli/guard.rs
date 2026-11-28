//! What `hook` and `statusline` have in common: a client starts them on every
//! prompt, so they run under a deadline, read a bounded input, and never fail
//! loudly. See [`run`](super::run) for the rules.

use std::ffi::OsString;
use std::io::{self, IsTerminal, Read};
use std::sync::{Mutex, MutexGuard, TryLockError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use clap::Parser;

use super::answer;
use super::args::Cli;
use super::output::{EMITTED, Output, fault_line};
use crate::error::{Error, Result};

/// How long `hook` and `statusline` wait for their input.
pub(super) const HOOK_STDIN_WAIT_MS: u64 = 1000;

/// How long `hook` and `statusline` may take in all before they give up.
pub const HOOK_DEADLINE_MS: u64 = 1500;

/// How much input `hook` and `statusline` read. A payload above the bound is
/// cut there, what is left is not JSON, and the hook answers with nothing:
/// exit code 0, no block and no context. A refusal that would have been due
/// is lost for that one event; a prompt or a tool input of this size is not
/// read in part to save it.
pub(super) const MAX_PAYLOAD_BYTES: u64 = 16 * 1024 * 1024;

/// The variable through which a test that is not about time gives `hook` and
/// `statusline` a longer deadline, in milliseconds, so that a busy machine
/// does not fail it. Only a debug build reads it, and only a value above
/// [`HOOK_DEADLINE_MS`] counts: a release build keeps the deadline it
/// promises whatever the environment holds.
pub const TEST_DEADLINE_ENV: &str = "TOKENDEALER_TEST_DEADLINE_MS";

/// How long the watchdog waits, after the deadline, for output that is
/// being written. A write of a few lines takes far less; a reader that
/// stopped reading must not hold the process up for good.
pub(super) const EMIT_PATIENCE: Duration = Duration::from_millis(500);

/// The deadline of `hook` and `statusline`: [`HOOK_DEADLINE_MS`], or in a
/// debug build what [`TEST_DEADLINE_ENV`] names where that is longer.
pub(super) fn deadline_ms() -> u64 {
    deadline_from(std::env::var(TEST_DEADLINE_ENV).ok().as_deref())
}

/// The rule behind [`deadline_ms`], with the value of [`TEST_DEADLINE_ENV`]
/// passed in: a number of milliseconds above [`HOOK_DEADLINE_MS`] counts in a
/// debug build, and nothing else does.
pub(super) fn deadline_from(test_value: Option<&str>) -> u64 {
    #[cfg(debug_assertions)]
    if let Some(longer) = test_value.and_then(|text| text.parse::<u64>().ok()) {
        return longer.max(HOOK_DEADLINE_MS);
    }
    #[cfg(not(debug_assertions))]
    let _ = test_value;
    HOOK_DEADLINE_MS
}

/// Whether the command line starts one of the two commands a client runs on
/// every prompt. Only the raw first argument is looked at: whatever follows
/// it, and however badly it parses, the rules of [`run`](super::run) for the
/// two apply.
pub(super) fn is_guarded(args: &[OsString]) -> bool {
    args.get(1)
        .is_some_and(|first| first == "hook" || first == "statusline")
}

/// Answer `hook` or `statusline` under the rules of [`run`](super::run): no
/// panic shows, the watchdog runs before anything else is done, and whatever
/// goes wrong ends in exit code 0.
pub(super) fn guarded(args: &[OsString]) -> Output {
    // The default hook prints a message and a backtrace hint; a client would
    // show that to the user in the middle of a prompt.
    std::panic::set_hook(Box::new(|_| {}));
    let started = Instant::now();
    start_watchdog();
    match std::panic::catch_unwind(|| parsed_answer(args, started)) {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => Output {
            stderr: fault_line(&error),
            ..Output::default()
        },
        Err(_) => Output::default(),
    }
}

/// Parse a command line that starts a guarded command and answer it. A
/// command line that does not parse is an error like any other here: clap's
/// own text is several lines long and would exit with 2.
fn parsed_answer(args: &[OsString], started: Instant) -> Result<Output> {
    let cli = Cli::try_parse_from(args)
        .map_err(|_| Error::Usage("the command line was not understood".to_string()))?;
    answer(cli.command, started)
}

/// Start the thread that ends this process with exit code 0 once
/// [`HOOK_DEADLINE_MS`] have passed, whatever the rest of it is doing by
/// then. A client waits for its hook; a hook that hangs on a lock, a pipe or
/// a slow disk would hold up the prompt, and letting the prompt through is
/// always the better answer.
///
/// An answer that is being written when the deadline comes is let finish:
/// the watchdog waits for [`EMITTED`] up to [`EMIT_PATIENCE`], and once the
/// answer is out it leaves the exit to the process, whose code may be a
/// decision. Only a write that hangs past that is cut off.
fn start_watchdog() {
    let watch = || {
        thread::sleep(Duration::from_millis(deadline_ms()));
        match at_deadline(&EMITTED, EMIT_PATIENCE) {
            // The guard is held to the end, so nothing is written after.
            AtDeadline::Unwritten(_guard) => std::process::exit(0),
            AtDeadline::Stuck => std::process::exit(0),
            AtDeadline::Written => {}
        }
    };
    // Without the thread there is no deadline, and still a hook that answers.
    let _ = thread::Builder::new().spawn(watch);
}

/// What the watchdog finds when the deadline has come.
#[derive(Debug)]
pub(super) enum AtDeadline<'a> {
    /// Nothing has been written, and the guard keeps it that way.
    Unwritten(MutexGuard<'a, bool>),
    /// The answer is out; the process ends by itself.
    Written,
    /// An answer has been written for longer than the watchdog waits.
    Stuck,
}

/// Take `emitted` for the watchdog, trying for at most `patience` while an
/// answer is being written under it.
pub(super) fn at_deadline(emitted: &Mutex<bool>, patience: Duration) -> AtDeadline<'_> {
    let waiting = Instant::now();
    loop {
        let guard = match emitted.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) if waiting.elapsed() < patience => {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(TryLockError::WouldBlock) => return AtDeadline::Stuck,
        };
        return if *guard {
            AtDeadline::Written
        } else {
            AtDeadline::Unwritten(guard)
        };
    }
}

/// Read what a client hands a hook or a status line on standard input, as
/// far as [`MAX_PAYLOAD_BYTES`]. `None` when standard input is a terminal,
/// where nobody will ever send a payload, or has not ended after
/// [`HOOK_STDIN_WAIT_MS`]; the thread that reads is then left behind and ends
/// with the process. Bytes that are not UTF-8 are replaced, not refused: they
/// can only stand in the text of a prompt, which nobody reads here.
pub(super) fn read_payload() -> Option<String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return None;
    }
    let (sender, receiver) = mpsc::channel();
    let read = move || {
        let mut bytes = Vec::new();
        let read = stdin.lock().take(MAX_PAYLOAD_BYTES).read_to_end(&mut bytes);
        // Nobody listens any more once the wait is over.
        let _ = sender.send(read.map(|_| bytes));
    };
    thread::Builder::new().spawn(read).ok()?;
    let wait = Duration::from_millis(HOOK_STDIN_WAIT_MS);
    let bytes = receiver.recv_timeout(wait).ok()?.ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}
