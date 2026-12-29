//! Starting other programs: finding them, giving them a clean environment,
//! and making sure they end.
//!
//! Nothing here knows what a pot or a profile is. [`crate::exec`] decides
//! what may be started; this module starts it.

use std::io;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::clients::ExecPlan;
use crate::error::{Error, Result};
use crate::paths::Env;

mod ansi;
mod ending;
mod environment;
mod lookup;
mod shell;
mod spawn;

pub use ansi::strip_ansi;
pub use environment::{covers, removed_variables};
pub use lookup::find_program;
pub(crate) use shell::{Briefly, start_shell_briefly};

use ending::{Limits, Reach, ask, exit_code, group_kill, signal_of, wait_limited, wait_until};
use lookup::is_runnable;
use spawn::{collect, collect_errors, start, text_of};

/// The exit code of a program that ran out of time, as `timeout(1)` uses it.
pub const TIMEOUT_EXIT: i32 = 124;

/// Seconds a program that ran out of time gets to end by itself before it is
/// killed.
pub const KILL_GRACE_SECS: u64 = 5;

/// How much of a program's output [`capture`] keeps.
pub const MAX_CAPTURE_BYTES: u64 = 1024 * 1024;

/// Run `plan` to its end in `cwd` and return its exit code, or
/// [`TIMEOUT_EXIT`] when it ran out of time. A program ended by a signal
/// gives 128 plus the signal number, and an exit code outside 0 to 255 gives
/// 1; neither is ever reported as 0.
///
/// The program is started by the absolute path [`find_program`] returns; one
/// that is not found, or cannot be started, is [`crate::Error::Client`]. Its
/// environment is this process's without [`removed_variables`], which spare
/// what the plan's `env_keep` covers, and with the plan's `env` on top. The plan's `stdin` text is written on a thread of its
/// own and the input is then closed; a pipe the program closed early is not
/// an error. Without `stdin` the input is the null device, which reads as
/// closed from the start. The program inherits standard output and error. It
/// stays in this process's group, so an interrupt from the terminal reaches
/// it.
///
/// A program that runs out of time is told to end (`kill -TERM <pid>` with
/// the `kill` of `/bin` or else of `/usr/bin` or else the one `/bin/sh` is
/// built with; on Windows
/// `%SystemRoot%\\System32\\taskkill.exe /T /F /PID <pid>`) and killed after
/// [`KILL_GRACE_SECS`], or at once when there is no such helper, or it
/// cannot be started or fails. On Unix that ends the program that was
/// started and nothing else: what it started itself may keep running. Only a
/// group of its own would let all of it be ended, and the terminal sends an
/// interrupt to its own group only. On Windows `taskkill /T` ends the tree.
pub fn run_to_end(plan: &ExecPlan, cwd: &Path, timeout_secs: u64, env: Env) -> Result<i32> {
    run_within(plan, cwd, Limits::for_secs(timeout_secs), env)
}

/// How a program that was watched came to its end; see [`run_watched`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// It ended by itself or ran out of time, with the exit code that
    /// [`run_to_end`] gives.
    Exited(i32),
    /// It was ended because the watch said so.
    Stopped,
}

/// How often [`run_watched`] asks its watch.
pub const WATCH_INTERVAL: Duration = Duration::from_secs(1);

/// [`run_to_end`] with a `watch` that is asked every [`WATCH_INTERVAL`]
/// whether the program has to stop. When it says yes, the program is ended
/// the way one that ran out of time is.
pub fn run_watched(
    plan: &ExecPlan,
    cwd: &Path,
    timeout_secs: u64,
    env: Env,
    mut watch: impl FnMut() -> bool,
) -> Result<Ending> {
    let limits = Limits::for_secs(timeout_secs);
    let outputs = (Stdio::inherit(), Stdio::inherit());
    let mut child = start(plan, None, cwd, env, outputs, Reach::Program)?;
    let started = Instant::now();
    loop {
        let left = limits.time.saturating_sub(started.elapsed());
        if left > WATCH_INTERVAL {
            let status = wait_until(&mut child, WATCH_INTERVAL).map_err(lost(&plan.program))?;
            if let Some(status) = status {
                return Ok(Ending::Exited(exit_code(status.code(), signal_of(status))));
            }
            if !watch() {
                continue;
            }
        }
        // The last stretch before the time limit, or none at all when the
        // watch said stop: what is still running after it is ended.
        let stopped = left > WATCH_INTERVAL;
        let limits = Limits {
            time: if stopped { Duration::ZERO } else { left },
            ..limits
        };
        let status =
            wait_limited(&mut child, limits, Reach::Program, env).map_err(lost(&plan.program))?;
        return Ok(match status {
            Some(status) => Ending::Exited(exit_code(status.code(), signal_of(status))),
            None if stopped => Ending::Stopped,
            None => Ending::Exited(TIMEOUT_EXIT),
        });
    }
}

/// [`run_to_end`] with both limits given.
fn run_within(plan: &ExecPlan, cwd: &Path, limits: Limits, env: Env) -> Result<i32> {
    let outputs = (Stdio::inherit(), Stdio::inherit());
    let mut child = start(plan, None, cwd, env, outputs, Reach::Program)?;
    let status =
        wait_limited(&mut child, limits, Reach::Program, env).map_err(lost(&plan.program))?;
    Ok(status.map_or(TIMEOUT_EXIT, |status| {
        exit_code(status.code(), signal_of(status))
    }))
}

/// The error for a program that was started and then could not be waited for.
/// Only the kind of the error is quoted: its text is the system's.
fn lost(program: &str) -> impl Fn(io::Error) -> Error + '_ {
    move |error| {
        let kind = error.kind();
        Error::Client(format!("{program} could not be waited for: {kind}"))
    }
}

/// Run `plan` in `cwd` like [`run_to_end`], but return what it wrote to
/// standard output, read on a thread of its own and up to
/// [`MAX_CAPTURE_BYTES`]; what comes after that is read and dropped, so that
/// the program is not held up. Standard error is discarded. A program that is
/// not found, a non-zero exit, a timeout and output that is not UTF-8 are
/// [`crate::Error::Client`], and the error never quotes the output. So is
/// output that is still open [`KILL_GRACE_SECS`] after the program ended,
/// because something it started holds on to it.
///
/// Like [`run_to_end`], the program stays in this process's group: `refresh`
/// and `models` run it while a person waits at the terminal, and an
/// interrupt from there has to reach it as well. A program that runs out of
/// time is ended, and what it started itself may keep running.
pub fn capture(plan: &ExecPlan, cwd: &Path, timeout_secs: u64, env: Env) -> Result<String> {
    let limits = Limits::for_secs(timeout_secs);
    begin(plan, None, cwd, env, Reach::Program)?.finish(limits, env)
}

/// How long a program that `capture_briefly` ran out of time gets to end by
/// itself, and how long its output may stay open after it ended.
const BRIEF_GRACE: Duration = Duration::from_millis(100);

/// A program that was started for its output, with the reader of that
/// output already at work.
struct Started {
    /// The program.
    child: Child,
    /// What it writes to standard output, once that is closed.
    output: Receiver<io::Result<(Vec<u8>, bool)>>,
    /// The name it was started by, for messages.
    program: String,
    /// Whom the end of the program reaches.
    reach: Reach,
    /// When it was started; its time limit counts from here.
    started: Instant,
}

/// Start the plan's program for its output, in `cwd`, with standard error
/// discarded and the text `raw_tail` behind its arguments, if there is any.
fn begin(
    plan: &ExecPlan,
    raw_tail: Option<&str>,
    cwd: &Path,
    env: Env,
    reach: Reach,
) -> Result<Started> {
    let outputs = (Stdio::piped(), Stdio::null());
    let started = Instant::now();
    let mut child = start(plan, raw_tail, cwd, env, outputs, reach)?;
    let output = collect(&mut child, MAX_CAPTURE_BYTES);
    Ok(Started {
        child,
        output,
        program: plan.program.clone(),
        reach,
        started,
    })
}

impl Started {
    /// Wait for the program within `limits`, the time counted from its
    /// start, and return what it printed; see [`capture`]. When the program
    /// ended and something in its group still holds its output open, the
    /// group is killed before the error is returned. That is for Unix: on
    /// Windows `taskkill /T` has found the tree only while the program was
    /// still running, and what a program that ended on its own left behind
    /// is not reached; the error is returned all the same.
    fn finish(mut self, limits: Limits, env: Env) -> Result<String> {
        let left = Limits {
            time: limits.time.saturating_sub(self.started.elapsed()),
            ..limits
        };
        let failed = |what: &str| Error::Client(format!("{} {what}", self.program));
        let status =
            wait_limited(&mut self.child, left, self.reach, env).map_err(lost(&self.program))?;
        let status = status.ok_or_else(|| failed("ran out of time"))?;
        if !status.success() {
            let code = exit_code(status.code(), signal_of(status));
            return Err(failed(&format!("ended with exit code {code}")));
        }
        // The program has ended, so the reader is at the end too, unless
        // something the program started still holds the pipe open.
        let read = self.output.recv_timeout(limits.grace).ok();
        let Some((bytes, cut)) = read.and_then(|read| read.ok()) else {
            // What holds the pipe is still in the group, so the group's id
            // is still taken and the kill reaches it and nothing else.
            let kill = group_kill(self.child.id(), self.reach, cfg!(windows), &is_runnable);
            ask(kill, limits.grace.max(BRIEF_GRACE));
            return Err(failed("left its output open or unreadable"));
        };
        text_of(bytes, cut).ok_or_else(|| failed("printed text that is not UTF-8"))
    }
}

/// What [`capture_all`] saw of a program: how it ended and what it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    /// Its exit code as [`run_to_end`] reports it, or [`TIMEOUT_EXIT`].
    pub code: i32,
    /// Standard output, up to the limit.
    pub stdout: Vec<u8>,
    /// Standard error, up to the limit.
    pub stderr: Vec<u8>,
    /// Whether either output went beyond the limit, so that the rest was
    /// dropped.
    pub cut: bool,
}

/// Run `plan` in `cwd` with both outputs captured, each up to `limit` bytes,
/// and the rest read and dropped. The program leads a process group of its
/// own on Unix, and a program that runs out of time is ended with all of the
/// group ([`TIMEOUT_EXIT`] is then its code), so that nothing it started can
/// outlive the limit. It gets no interrupt from the terminal: the time limit
/// is what ends it. What it wrote is returned whatever its exit code; output
/// that is still open [`KILL_GRACE_SECS`] after it ended is an error, and the
/// group is killed first.
pub fn capture_all(
    plan: &ExecPlan,
    cwd: &Path,
    timeout_secs: u64,
    env: Env,
    limit: u64,
) -> Result<Captured> {
    capture_all_within(plan, cwd, Limits::for_secs(timeout_secs), env, limit)
}

/// [`capture_all`] with both limits given.
fn capture_all_within(
    plan: &ExecPlan,
    cwd: &Path,
    limits: Limits,
    env: Env,
    limit: u64,
) -> Result<Captured> {
    let outputs = (Stdio::piped(), Stdio::piped());
    let mut child = start(plan, None, cwd, env, outputs, Reach::Group)?;
    let stdout = collect(&mut child, limit);
    let stderr = collect_errors(&mut child, limit);
    let status =
        wait_limited(&mut child, limits, Reach::Group, env).map_err(lost(&plan.program))?;
    let code = status.map_or(TIMEOUT_EXIT, |status| {
        exit_code(status.code(), signal_of(status))
    });
    let read = |output: &Receiver<io::Result<(Vec<u8>, bool)>>| {
        output
            .recv_timeout(limits.grace)
            .ok()
            .and_then(|read| read.ok())
    };
    let (Some((stdout, cut_out)), Some((stderr, cut_err))) = (read(&stdout), read(&stderr)) else {
        let kill = group_kill(child.id(), Reach::Group, cfg!(windows), &is_runnable);
        ask(kill, limits.grace.max(BRIEF_GRACE));
        return Err(Error::Client(format!(
            "{} left its output open or unreadable",
            plan.program
        )));
    };
    Ok(Captured {
        code,
        stdout,
        stderr,
        cut: cut_out || cut_err,
    })
}

#[cfg(test)]
mod tests;
