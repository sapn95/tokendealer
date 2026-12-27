//! Starting a program: building its command, feeding its input and reading
//! its output on threads of their own.

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use super::ending::Reach;
use super::environment::removed_variables;
use super::lookup::find_program;
use crate::clients::ExecPlan;
use crate::error::{Error, Result};
use crate::paths::Env;

/// Start the plan's program in `cwd` with `outputs` as its standard output
/// and error, and begin feeding it its input. `raw_tail` is put behind the
/// plan's arguments as it is; see [`ShellLine`](super::shell::ShellLine). With [`Reach::Group`] the
/// program leads a process group of its own on Unix.
pub(super) fn start(
    plan: &ExecPlan,
    raw_tail: Option<&str>,
    cwd: &Path,
    env: Env,
    outputs: (Stdio, Stdio),
    reach: Reach,
) -> Result<Child> {
    let (stdout, stderr) = outputs;
    let program = find_program(&plan.program, env)
        .ok_or_else(|| Error::Client(format!("{} is not on PATH", plan.program)))?;
    let mut command = command(plan, &program, cwd);
    if let Some(tail) = raw_tail {
        append_verbatim(&mut command, tail);
    }
    if reach == Reach::Group {
        own_group(&mut command);
    }
    let mut child = command
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        // Only the kind of the error: its text is the system's, and nothing
        // of a plan's arguments may find its way into a message.
        .map_err(|error| {
            let kind = error.kind();
            Error::Client(format!("{} could not be started: {kind}", plan.program))
        })?;
    feed(&mut child, plan.stdin.as_deref());
    Ok(child)
}

/// The command for a plan, without a shell in between: the program by its
/// absolute path, the arguments one by one, and the environment with the
/// [`removed_variables`] taken away before the plan's own are set, so that a
/// plan can clear `EXAMPLE_*` and still set one of them.
pub(super) fn command(plan: &ExecPlan, program: &Path, cwd: &Path) -> Command {
    let mut command = Command::new(program);
    command.args(&plan.args).current_dir(cwd);
    for name in removed_variables(plan) {
        command.env_remove(name);
    }
    command.envs(&plan.env);
    // Without text the program must not sit waiting on the terminal.
    command.stdin(if plan.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    command
}

/// Let the command's program lead a new process group, whose id is its
/// process id, so that the group can be ended as a whole.
#[cfg(unix)]
fn own_group(command: &mut Command) {
    std::os::unix::process::CommandExt::process_group(command, 0);
}

/// Windows has no process groups to end; `taskkill /T` ends the tree.
#[cfg(not(unix))]
fn own_group(_command: &mut Command) {}

/// Put `text` behind the arguments of a command exactly as it is. Windows
/// hands a program one command line and leaves the splitting to the program,
/// so text can be passed on untouched there, which is what `cmd.exe` needs
/// for the command it is to run.
#[cfg(windows)]
fn append_verbatim(command: &mut Command, text: &str) {
    use std::os::windows::process::CommandExt;
    command.raw_arg(text);
}

/// Put `text` behind the arguments of a command. Off Windows a program gets
/// its arguments one by one and there is no command line to append to, so
/// the text is one more argument. No [`shell_line`](super::shell::shell_line) asks for this there.
#[cfg(not(windows))]
fn append_verbatim(command: &mut Command, text: &str) {
    command.arg(text);
}

/// Write `text` to the program's input on a thread of its own and close the
/// input. A thread, because a program that writes before it reads would
/// otherwise block on its output while this side blocks on its input. Nobody
/// waits for the thread: it ends with the write, or with this process.
pub(super) fn feed(child: &mut Child, text: Option<&str>) {
    let (Some(mut input), Some(text)) = (child.stdin.take(), text.map(str::to_owned)) else {
        return;
    };
    thread::spawn(move || {
        // A program may end without reading all of its input. That is its
        // business, and its exit code says how it went.
        let _ = input.write_all(text.as_bytes());
    });
}

/// Read the program's standard output on a thread of its own. The result
/// arrives once the output is closed; when there is no output to read, the
/// receiver finds the channel closed instead.
pub(super) fn collect(child: &mut Child, limit: u64) -> Receiver<io::Result<(Vec<u8>, bool)>> {
    read_on_thread(child.stdout.take(), limit)
}

/// [`collect`] for standard error.
pub(super) fn collect_errors(
    child: &mut Child,
    limit: u64,
) -> Receiver<io::Result<(Vec<u8>, bool)>> {
    read_on_thread(child.stderr.take(), limit)
}

/// Read `output`, if there is one, on a thread of its own with
/// [`read_bounded`], and hand the result over through the receiver.
fn read_on_thread(
    output: Option<impl Read + Send + 'static>,
    limit: u64,
) -> Receiver<io::Result<(Vec<u8>, bool)>> {
    let (sender, receiver) = mpsc::channel();
    if let Some(output) = output {
        thread::spawn(move || {
            // The receiver is gone when the program ran out of time.
            let _ = sender.send(read_bounded(output, limit));
        });
    }
    receiver
}

/// The first `limit` bytes of `source`, and whether there were more. The rest
/// is read and dropped: a program whose pipe is full stops, and would then
/// run into its time limit instead of ending.
pub(super) fn read_bounded(mut source: impl Read, limit: u64) -> io::Result<(Vec<u8>, bool)> {
    let mut kept = Vec::new();
    source.by_ref().take(limit).read_to_end(&mut kept)?;
    let dropped = io::copy(&mut source, &mut io::sink())?;
    Ok((kept, dropped > 0))
}

/// Captured bytes as text, or `None` when they are not UTF-8. Output that
/// was `cut` at the limit may end in the middle of a character; that
/// character is dropped rather than held against the program.
pub(super) fn text_of(mut bytes: Vec<u8>, cut: bool) -> Option<String> {
    if cut
        && let Err(error) = std::str::from_utf8(&bytes)
        && error.error_len().is_none()
    {
        bytes.truncate(error.valid_up_to());
    }
    String::from_utf8(bytes).ok()
}
