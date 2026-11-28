//! Running a command line of the user's own through a shell, within a
//! fraction of a second.

use std::path::Path;
use std::time::Duration;

use super::ending::{Limits, Reach};
use super::{BRIEF_GRACE, Started, begin};
use crate::clients::ExecPlan;
use crate::error::Result;
use crate::paths::Env;

/// A command line of the user's own, ready to be run through a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ShellLine {
    /// The shell with its own arguments, and the input for the command.
    pub(super) plan: ExecPlan,
    /// Text that is put behind the arguments exactly as it is, without the
    /// quoting an argument gets. Only `cmd.exe` needs it.
    pub(super) raw_tail: Option<String>,
}

/// How a command line is run through the shell of the platform, with `input`
/// on its standard input and the environment as it is. The platform is
/// passed in so that a test on any system can check both.
///
/// Off Windows that is `sh -c <command>`: one argument, which no quoting
/// touches. On Windows it is `cmd /D /S /C "<command>"`, and the last part
/// must reach `cmd.exe` as it stands here. The usual quoting of an argument
/// writes every `"` inside it as `\"`, which `cmd.exe` does not undo, so a
/// command such as `node "C:\Program Files\example\status.js"` would
/// arrive in pieces. With `/S`, `cmd.exe` takes off exactly the outer pair
/// of quotes and runs the rest as the user wrote it; `/D` keeps a command
/// from the registry from running first.
pub(super) fn shell_line(command: &str, input: &str, windows: bool) -> ShellLine {
    let (shell, flags, raw_tail) = if windows {
        (
            "cmd",
            vec!["/D", "/S", "/C"],
            Some(format!("\"{command}\"")),
        )
    } else {
        ("sh", vec!["-c", command], None)
    };
    ShellLine {
        plan: ExecPlan {
            program: shell.to_string(),
            args: flags.into_iter().map(str::to_string).collect(),
            stdin: Some(input.to_string()),
            ..ExecPlan::default()
        },
        raw_tail,
    }
}

/// Start a command line of the user's own through the shell of the platform
/// ([`shell_line`]) in `cwd`, with `input` on its standard input, and return
/// it running; [`Briefly::finish`] then waits for what it prints. The
/// chained status line command is started through this, before our own
/// segment is made, so that the time our segment takes does not come off
/// the time the command has.
pub(crate) fn start_shell_briefly(
    command: &str,
    input: &str,
    cwd: &Path,
    env: Env,
) -> Result<Briefly> {
    let line = shell_line(command, input, cfg!(windows));
    start_briefly(&line, cwd, env)
}

/// Start a [`ShellLine`] for [`Briefly::finish`]. The shell leads a process
/// group of its own on Unix, so that a command that runs out of its part of
/// a second can be ended with everything that stayed in its group. A status
/// line is drawn while nobody types at the terminal, so no interrupt is
/// missed there. A command that touches the terminal, such as `stty`, is
/// stopped by the system as a background job would be, and is ended when
/// its time is up.
pub(super) fn start_briefly(line: &ShellLine, cwd: &Path, env: Env) -> Result<Briefly> {
    let started = begin(&line.plan, line.raw_tail.as_deref(), cwd, env, Reach::Group)?;
    Ok(Briefly(started))
}

/// A command line of the user's own that runs, from [`start_shell_briefly`].
pub(crate) struct Briefly(Started);

impl Briefly {
    /// What the command prints, within `limit` from its start; see
    /// [`capture`](super::capture) for what is an error. A command that runs out of its
    /// time gets 100 ms to end by itself instead of [`KILL_GRACE_SECS`](super::KILL_GRACE_SECS): it
    /// runs inside the deadline of a hook, where five seconds of grace would
    /// be longer than everything around it may take.
    pub(crate) fn finish(self, limit: Duration, env: Env) -> Result<String> {
        let limits = Limits {
            time: limit,
            grace: BRIEF_GRACE,
        };
        self.0.finish(limits, env)
    }
}

/// [`start_briefly`] and [`Briefly::finish`] in one. Only Unix tests call
/// it, through the stage's helper of the same name.
#[cfg(test)]
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) fn capture_briefly(
    line: &ShellLine,
    cwd: &Path,
    limit: Duration,
    env: Env,
) -> Result<String> {
    start_briefly(line, cwd, env)?.finish(limit, env)
}
