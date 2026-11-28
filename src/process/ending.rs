//! Waiting for a program within its time limit, and ending it when the time
//! is up.

use std::io;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::lookup::{is_runnable, join};
use super::{BRIEF_GRACE, KILL_GRACE_SECS};
use crate::paths::{Env, is_absolute};

/// How long to sleep between two looks at a running program. Short enough
/// that nobody waits for a program that has already ended.
pub(super) const POLL: Duration = Duration::from_millis(20);

/// Where the helper that asks a process to end is looked for on Unix, in
/// this order. It is named by its path and never searched for on `PATH`: a
/// `kill` from somewhere else must not be handed the id of a process.
pub(super) const KILL_PROGRAMS: [&str; 2] = ["/bin/kill", "/usr/bin/kill"];

/// Where the shell is that stands in when neither of [`KILL_PROGRAMS`] is
/// there: a system without procps still has the `kill` its shell is built
/// with. Named by its path like the others.
pub(super) const KILL_SHELL: &str = "/bin/sh";

/// How long a program may run, and how long it then gets to end by itself.
/// The grace period is a field so that a test does not wait
/// [`KILL_GRACE_SECS`] to see a kill.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    /// The time limit of the program.
    pub(super) time: Duration,
    /// The time between asking it to end and killing it.
    pub(super) grace: Duration,
}

impl Limits {
    /// The limits of a program that may run for `timeout_secs`.
    pub(super) fn for_secs(timeout_secs: u64) -> Self {
        Self {
            time: Duration::from_secs(timeout_secs),
            grace: Duration::from_secs(KILL_GRACE_SECS),
        }
    }
}

/// A helper program that asks another one to end, with its arguments.
pub(super) type EndRequest = (String, Vec<String>);

/// Whom the end of a program that ran out of time reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reach {
    /// The program alone. It stays in this process's group, so that an
    /// interrupt from the terminal reaches it, and what it started itself
    /// may outlive it.
    Program,
    /// The program and everything it started that stayed in its process
    /// group: on Unix the program is put into a group of its own, which is
    /// then ended as a whole, and what moved to another group with `setsid`
    /// or `setpgid` is not reached. On Windows `taskkill /T` ends the tree
    /// either way. A program in a group of its own does not get an
    /// interrupt from the terminal, and the system stops it when it reads
    /// from the terminal or changes the terminal's settings.
    Group,
}

/// Wait for the program within its time limit. `None` means it ran out of
/// time; it has then been ended and reaped, and with [`Reach::Group`] so has
/// everything that stayed in its group. What left the group with `setsid` or
/// `setpgid` is beyond its reach.
pub(super) fn wait_limited(
    child: &mut Child,
    limits: Limits,
    reach: Reach,
    env: Env,
) -> io::Result<Option<ExitStatus>> {
    let status = wait_until(child, limits.time)?;
    if status.is_none() {
        let windows = cfg!(windows);
        let request = end_request(child.id(), reach, env, windows, &is_runnable);
        let kill = group_kill(child.id(), reach, windows, &is_runnable);
        end(child, request, kill, limits.grace)?;
    }
    Ok(status)
}

/// Wait up to `limit` for the program to end, looking at it every [`POLL`].
/// `None` when it is still running after that.
pub(super) fn wait_until(child: &mut Child, limit: Duration) -> io::Result<Option<ExitStatus>> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let left = limit.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Ok(None);
        }
        thread::sleep(left.min(POLL));
    }
}

/// End a program that ran out of time: ask it through `request`, give it the
/// grace period, then kill it. Without a helper that did its job there is
/// nothing to wait for, and the kill comes at once.
///
/// `kill` is the helper that kills the program's group, when it has one of
/// its own. It runs as soon as the program has ended or the grace period is
/// over, whichever comes first, and in both cases: what the program started
/// may ignore the request to end, and may outlive it. It is waited for with
/// what is left of the grace period, and at least 100 ms. The group's id is
/// still the group's then. Before the program is reaped its id stays taken,
/// and afterwards a system does not hand out the id of a group that still
/// has a member, so the kill reaches what is left of the group. An empty
/// group's id could only be taken again by a new process that also leads a
/// group, within the moment between the two, and the system would have to
/// run through every process id there is for that.
pub(super) fn end(
    child: &mut Child,
    request: Option<EndRequest>,
    kill: Option<EndRequest>,
    grace: Duration,
) -> io::Result<()> {
    let asked = Instant::now();
    let mut ended = false;
    if ask(request, grace) {
        let left = grace.saturating_sub(asked.elapsed());
        ended = wait_until(child, left)?.is_some();
    }
    if kill.is_some() {
        // What is left of the grace period, but never so little that the
        // helper has no time to start.
        let left = grace.saturating_sub(asked.elapsed()).max(BRIEF_GRACE);
        ask(kill, left);
    }
    if ended {
        return Ok(());
    }
    // An error means the program ended in this very moment.
    let _ = child.kill();
    child.wait().map(drop)
}

/// Run the helper that asks a program to end, and say whether it did so. The
/// helper is waited for before anybody looks at the program again: until
/// then the program cannot be reaped, so its process id cannot have passed
/// to another process by the time the helper uses it.
pub(super) fn ask(request: Option<EndRequest>, grace: Duration) -> bool {
    let Some((program, args)) = request else {
        return false;
    };
    let helper = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut helper) = helper else {
        return false;
    };
    match wait_until(&mut helper, grace) {
        Ok(Some(status)) => status.success(),
        _ => {
            // A helper that hangs is ended like anything else.
            let _ = helper.kill();
            let _ = helper.wait();
            false
        }
    }
}

/// The helper that asks the process `pid` to end, by absolute path and
/// without a shell: `kill -TERM` on Unix, which a program can catch to tidy
/// up, and `taskkill /T /F` on Windows, which ends the whole tree, because
/// there a `.cmd` file runs inside a `cmd.exe` that would otherwise leave
/// the real program behind.
///
/// On Unix the helper is the first of [`KILL_PROGRAMS`] that `runnable`
/// accepts, and with [`Reach::Group`] it is sent to the group whose id is
/// `pid`: `kill -TERM -- -<pid>`. A system without procps has neither, and
/// the helper is then [`KILL_SHELL`] running its own `kill`. Only without
/// that file as well the answer is `None`: the caller then kills at once
/// instead of starting a file that is not there. `None` on Windows while
/// `SystemRoot` does not
/// hold an absolute path. The platform and the look at the file system are
/// passed in so that a test on any system can check every case.
pub(super) fn end_request(
    pid: u32,
    reach: Reach,
    env: Env,
    windows: bool,
    runnable: &dyn Fn(&Path) -> bool,
) -> Option<EndRequest> {
    if !windows {
        return unix_signal("-TERM", pid, reach, runnable);
    }
    let root = env("SystemRoot").filter(|root| is_absolute(root, true))?;
    let program = join(&join(&root, "System32", true), "taskkill.exe", true);
    let args = ["/T", "/F", "/PID", &pid.to_string()]
        .map(str::to_string)
        .to_vec();
    Some((program, args))
}

/// The helper that kills the process group whose id is `pid`, `kill -KILL
/// -- -<pid>`, for a program that leads a group of its own. `None` for one
/// that does not, on Windows, where `taskkill /T` has ended the tree, and on
/// a system with neither one of [`KILL_PROGRAMS`] nor [`KILL_SHELL`].
pub(super) fn group_kill(
    pid: u32,
    reach: Reach,
    windows: bool,
    runnable: &dyn Fn(&Path) -> bool,
) -> Option<EndRequest> {
    if windows || reach != Reach::Group {
        return None;
    }
    unix_signal("-KILL", pid, reach, runnable)
}

/// `kill <signal> <pid>` with the first of [`KILL_PROGRAMS`] that `runnable`
/// accepts, or `kill <signal> -- -<pid>` for the group of that id. The `--`
/// keeps the negative id from being read as an option. Without any of them
/// the same is asked of the `kill` that [`KILL_SHELL`] has built in, in the
/// form POSIX gives it: `kill -s <signal without dash> ...`.
pub(super) fn unix_signal(
    signal: &str,
    pid: u32,
    reach: Reach,
    runnable: &dyn Fn(&Path) -> bool,
) -> Option<EndRequest> {
    let target = match reach {
        Reach::Program => vec![pid.to_string()],
        Reach::Group => vec!["--".to_string(), format!("-{pid}")],
    };
    let mut programs = KILL_PROGRAMS.into_iter();
    if let Some(program) = programs.find(|program| runnable(Path::new(program))) {
        let args = std::iter::once(signal.to_string()).chain(target).collect();
        return Some((program.to_string(), args));
    }
    if !runnable(Path::new(KILL_SHELL)) {
        return None;
    }
    let name = signal.trim_start_matches('-');
    let args = ["-c", "kill \"$@\"", "sh", "-s", name]
        .map(str::to_string)
        .into_iter()
        .chain(target)
        .collect();
    Some((KILL_SHELL.to_string(), args))
}

/// The exit code to report for a program that ended with `code`, or was
/// ended by `signal`. Whatever does not fit 0 to 255 becomes 1, so that a
/// failure can never read as success.
pub(super) fn exit_code(code: Option<i32>, signal: Option<i32>) -> i32 {
    match (code, signal) {
        (Some(code @ 0..=255), _) => code,
        // What a shell reports for a signal. No system has more than 127.
        (None, Some(signal @ 1..=127)) => 128 + signal,
        _ => 1,
    }
}

/// The signal that ended the program, if one did.
#[cfg(unix)]
pub(super) fn signal_of(status: ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&status)
}

/// The signal that ended the program. Only Unix has signals.
#[cfg(not(unix))]
pub(super) fn signal_of(_status: ExitStatus) -> Option<i32> {
    None
}
