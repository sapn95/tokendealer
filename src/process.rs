//! Starting other programs: finding them, giving them a clean environment,
//! and making sure they end.
//!
//! Nothing here knows what a pot or a profile is. [`crate::exec`] decides
//! what may be started; this module starts it.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use crate::clients::ExecPlan;
use crate::error::{Error, Result};
use crate::paths::{Env, is_absolute};

/// The exit code of a program that ran out of time, as `timeout(1)` uses it.
pub const TIMEOUT_EXIT: i32 = 124;

/// Seconds a program that ran out of time gets to end by itself before it is
/// killed.
pub const KILL_GRACE_SECS: u64 = 5;

/// How much of a program's output [`capture`] keeps.
pub const MAX_CAPTURE_BYTES: u64 = 1024 * 1024;

/// How long to sleep between two looks at a running program. Short enough
/// that nobody waits for a program that has already ended.
const POLL: Duration = Duration::from_millis(20);

/// The extensions of files Windows can create a process from, in lower case.
const RUNNABLE_EXTENSIONS: [&str; 4] = [".com", ".exe", ".bat", ".cmd"];

/// What Windows takes `PATHEXT` to be while the variable is not set.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// Where the helper that asks a process to end is looked for on Unix, in
/// this order. It is named by its path and never searched for on `PATH`: a
/// `kill` from somewhere else must not be handed the id of a process.
const KILL_PROGRAMS: [&str; 2] = ["/bin/kill", "/usr/bin/kill"];

/// The character every escape sequence starts with.
const ESC: char = '\u{1b}';

/// The character that ends an OSC sequence, besides `ESC \`.
const BEL: char = '\u{7}';

/// The absolute path of a program on `PATH`.
///
/// Only absolute entries of `PATH` are searched, in order; empty and relative
/// entries are skipped, and the current directory is never searched. On Unix
/// a match is a regular file with an execute bit. On Windows a name without
/// an extension is tried with those extensions of `PATHEXT` a process can be
/// created from (`.com`, `.exe`, `.bat`, `.cmd`), in `PATHEXT` order and
/// spelled in lower case, and never without one; a name that already ends in
/// one of the four is tried as it is, and a `PATHEXT` that is not set counts
/// as those four. A `name` with a path separator must be absolute and is only
/// checked the same way.
pub fn find_program(name: &str, env: Env) -> Option<PathBuf> {
    let path = env("PATH").unwrap_or_default();
    let pathext = env("PATHEXT").unwrap_or_default();
    locate(name, &path, &pathext, cfg!(windows), &is_runnable)
}

/// The rule behind [`find_program`]: the first candidate that `runnable`
/// accepts. The platform and the look at the file system are passed in so
/// that a test on any system can check both rule sets.
fn locate(
    name: &str,
    path: &str,
    pathext: &str,
    windows: bool,
    runnable: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    candidates(name, path, pathext, windows)
        .into_iter()
        .map(PathBuf::from)
        .find(|candidate| runnable(candidate))
}

/// Every file that may be the program `name`, in the order in which it is
/// tried. Built as text with the separator of the platform asked about, not
/// of the one this runs on.
fn candidates(name: &str, path: &str, pathext: &str, windows: bool) -> Vec<String> {
    if name.is_empty() {
        return Vec::new();
    }
    let names = spellings(name, pathext, windows);
    if has_separator(name, windows) {
        // A path is taken as it stands or not at all. Searching for it below
        // each entry, or reading it against the current directory, would run
        // whatever a repository happens to hold.
        return if is_absolute(name, windows) {
            names
        } else {
            Vec::new()
        };
    }
    let separator = if windows { ';' } else { ':' };
    path.split(separator)
        .filter(|dir| is_absolute(dir, windows))
        .flat_map(|dir| names.iter().map(move |name| join(dir, name, windows)))
        .collect()
}

/// The file names that `name` can stand for. Only Windows has more than one:
/// there a name without a runnable extension is spelled out with each one
/// `PATHEXT` allows, and is never tried bare, because Windows would not start
/// such a file either.
fn spellings(name: &str, pathext: &str, windows: bool) -> Vec<String> {
    if !windows || has_runnable_extension(name) {
        return vec![name.to_string()];
    }
    runnable_extensions(pathext)
        .map(|extension| format!("{name}{extension}"))
        .collect()
}

/// Whether `name` already ends in an extension a process can be created from.
fn has_runnable_extension(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    RUNNABLE_EXTENSIONS
        .iter()
        .any(|extension| name.ends_with(extension))
}

/// The entries of `PATHEXT` a process can be created from, in its order and
/// in lower case, so that the answer does not depend on how the variable
/// happens to spell them. `PATHEXT` also lists script types such as `.JS`
/// that only a shell knows how to open; nothing here goes through a shell.
fn runnable_extensions(pathext: &str) -> impl Iterator<Item = &'static str> {
    let listed = if pathext.is_empty() {
        DEFAULT_PATHEXT
    } else {
        pathext
    };
    listed.split(';').filter_map(|entry| {
        RUNNABLE_EXTENSIONS
            .into_iter()
            .find(|extension| entry.eq_ignore_ascii_case(extension))
    })
}

/// Whether `name` is a path rather than the name of a program. On Windows a
/// colon counts as well: `C:tool` is a path relative to a drive.
fn has_separator(name: &str, windows: bool) -> bool {
    name.contains('/') || (windows && name.contains(['\\', ':']))
}

/// `name` below `dir`, as text in the spelling of the platform. An entry of
/// `PATH` may or may not end in a separator; the result has exactly one.
fn join(dir: &str, name: &str, windows: bool) -> String {
    let closed = dir.ends_with('/') || (windows && dir.ends_with('\\'));
    let separator = match (closed, windows) {
        (true, _) => "",
        (false, true) => "\\",
        (false, false) => "/",
    };
    format!("{dir}{separator}{name}")
}

/// Whether `path` is a file this user could start: a regular file, looked at
/// through symbolic links, with at least one execute bit. A directory has
/// execute bits too, which is why the kind is checked first.
#[cfg(unix)]
fn is_runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

/// Whether `path` is a file this user could start. Without execute bits that
/// is any regular file; the extension has already been checked by the caller.
#[cfg(not(unix))]
fn is_runnable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|file| file.is_file())
}

/// Whether an entry of an `env_remove`, `env_keep`, `env_clear` or `env_pass`
/// list covers a variable: an entry is a name, or a prefix ending in `*`. Names compare
/// without regard to case on Windows only. An entry that is only `*`, and an
/// empty one, cover nothing.
pub fn covers(entry: &str, variable: &str) -> bool {
    covers_on(entry, variable, cfg!(windows))
}

/// The rule behind [`covers`], with the platform passed in so that a test on
/// any system can check both.
fn covers_on(entry: &str, variable: &str, windows: bool) -> bool {
    let (entry, variable) = (folded(entry, windows), folded(variable, windows));
    match entry.strip_suffix('*') {
        // The configuration refuses a lone `*`. Should one get here anyway,
        // it must not mean "every variable there is".
        Some("") => false,
        Some(prefix) => variable.starts_with(prefix),
        None => !entry.is_empty() && entry == variable,
    }
}

/// `name` in the spelling names are compared in: upper case on Windows, where
/// `Path` and `PATH` are one variable, and untouched everywhere else.
fn folded(name: &str, windows: bool) -> String {
    if windows {
        name.to_uppercase()
    } else {
        name.to_string()
    }
}

/// The names of the variables in this process's environment that a plan
/// takes away, sorted: those its `env_remove` covers, without those its
/// `env_keep` covers. A plan can only say `AWS_*`; which variables that means
/// is known here, where the real environment can be listed, and so this is
/// also the one place where keeping `AWS_PROFILE` can spare that variable
/// from the prefix. A variable whose name is not Unicode is skipped: no entry
/// could name it.
pub fn removed_variables(plan: &ExecPlan) -> Vec<String> {
    let names = std::env::vars_os().filter_map(|(name, _)| name.into_string().ok());
    removed_names(names, &plan.env_remove, &plan.env_keep, cfg!(windows))
}

/// Those of `names` that one of `remove` covers and none of `keep` does,
/// sorted and each once. Keeping wins wherever both apply, whether the two
/// entries are names or prefixes. Kept apart from the look at the real
/// environment so that a test can state the rule without changing its own
/// environment.
fn removed_names(
    names: impl Iterator<Item = String>,
    remove: &[String],
    keep: &[String],
    windows: bool,
) -> Vec<String> {
    let covered = |entries: &[String], name: &str| {
        let mut entries = entries.iter();
        entries.any(|entry| covers_on(entry, name, windows))
    };
    let mut removed: Vec<String> = names
        .filter(|name| covered(remove, name) && !covered(keep, name))
        .collect();
    removed.sort();
    removed.dedup();
    removed
}

/// How long a program may run, and how long it then gets to end by itself.
/// The grace period is a field so that a test does not wait
/// [`KILL_GRACE_SECS`] to see a kill.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// The time limit of the program.
    time: Duration,
    /// The time between asking it to end and killing it.
    grace: Duration,
}

impl Limits {
    /// The limits of a program that may run for `timeout_secs`.
    fn for_secs(timeout_secs: u64) -> Self {
        Self {
            time: Duration::from_secs(timeout_secs),
            grace: Duration::from_secs(KILL_GRACE_SECS),
        }
    }
}

/// A helper program that asks another one to end, with its arguments.
type EndRequest = (String, Vec<String>);

/// Whom the end of a program that ran out of time reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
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
/// the `kill` of `/bin` or else of `/usr/bin`; on Windows
/// `%SystemRoot%\\System32\\taskkill.exe /T /F /PID <pid>`) and killed after
/// [`KILL_GRACE_SECS`], or at once when there is no such helper, or it
/// cannot be started or fails. On Unix that ends the program that was
/// started and nothing else: what it started itself may keep running. Only a
/// group of its own would let all of it be ended, and the terminal sends an
/// interrupt to its own group only. On Windows `taskkill /T` ends the tree.
pub fn run_to_end(plan: &ExecPlan, cwd: &Path, timeout_secs: u64, env: Env) -> Result<i32> {
    run_within(plan, cwd, Limits::for_secs(timeout_secs), env)
}

/// [`run_to_end`] with both limits given.
fn run_within(plan: &ExecPlan, cwd: &Path, limits: Limits, env: Env) -> Result<i32> {
    let outputs = (Stdio::inherit(), Stdio::inherit());
    let mut child = start(plan, None, cwd, env, outputs, Reach::Program)?;
    let status = wait_limited(&mut child, limits, Reach::Program, env)
        .map_err(|error| lost(plan, &error))?;
    Ok(status.map_or(TIMEOUT_EXIT, |status| {
        exit_code(status.code(), signal_of(status))
    }))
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

/// How long a program that [`capture_briefly`] ran out of time gets to end by
/// itself, and how long its output may stay open after it ended.
const BRIEF_GRACE: Duration = Duration::from_millis(100);

/// A command line of the user's own, ready to be run through a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ShellLine {
    /// The shell with its own arguments, and the input for the command.
    plan: ExecPlan,
    /// Text that is put behind the arguments exactly as it is, without the
    /// quoting an argument gets. Only `cmd.exe` needs it.
    raw_tail: Option<String>,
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
fn shell_line(command: &str, input: &str, windows: bool) -> ShellLine {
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
fn start_briefly(line: &ShellLine, cwd: &Path, env: Env) -> Result<Briefly> {
    let started = begin(&line.plan, line.raw_tail.as_deref(), cwd, env, Reach::Group)?;
    Ok(Briefly(started))
}

/// A command line of the user's own that runs, from [`start_shell_briefly`].
pub(crate) struct Briefly(Started);

impl Briefly {
    /// What the command prints, within `limit` from its start; see
    /// [`capture`] for what is an error. A command that runs out of its
    /// time gets 100 ms to end by itself instead of [`KILL_GRACE_SECS`]: it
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
fn capture_briefly(line: &ShellLine, cwd: &Path, limit: Duration, env: Env) -> Result<String> {
    start_briefly(line, cwd, env)?.finish(limit, env)
}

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
    /// group is killed before the error is returned.
    fn finish(mut self, limits: Limits, env: Env) -> Result<String> {
        let left = Limits {
            time: limits.time.saturating_sub(self.started.elapsed()),
            ..limits
        };
        let failed = |what: &str| Error::Client(format!("{} {what}", self.program));
        let lost = |error: io::Error| {
            let kind = error.kind();
            Error::Client(format!("{} could not be waited for: {kind}", self.program))
        };
        let status = wait_limited(&mut self.child, left, self.reach, env).map_err(lost)?;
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

/// Start the plan's program in `cwd` with `outputs` as its standard output
/// and error, and begin feeding it its input. `raw_tail` is put behind the
/// plan's arguments as it is; see [`ShellLine`]. With [`Reach::Group`] the
/// program leads a process group of its own on Unix.
fn start(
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
fn command(plan: &ExecPlan, program: &Path, cwd: &Path) -> Command {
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
/// the text is one more argument. No [`shell_line`] asks for this there.
#[cfg(not(windows))]
fn append_verbatim(command: &mut Command, text: &str) {
    command.arg(text);
}

/// Write `text` to the program's input on a thread of its own and close the
/// input. A thread, because a program that writes before it reads would
/// otherwise block on its output while this side blocks on its input. Nobody
/// waits for the thread: it ends with the write, or with this process.
fn feed(child: &mut Child, text: Option<&str>) {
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
fn collect(child: &mut Child, limit: u64) -> Receiver<io::Result<(Vec<u8>, bool)>> {
    let (sender, receiver) = mpsc::channel();
    if let Some(output) = child.stdout.take() {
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
fn read_bounded(mut source: impl Read, limit: u64) -> io::Result<(Vec<u8>, bool)> {
    let mut kept = Vec::new();
    source.by_ref().take(limit).read_to_end(&mut kept)?;
    let dropped = io::copy(&mut source, &mut io::sink())?;
    Ok((kept, dropped > 0))
}

/// Captured bytes as text, or `None` when they are not UTF-8. Output that
/// was `cut` at the limit may end in the middle of a character; that
/// character is dropped rather than held against the program.
fn text_of(mut bytes: Vec<u8>, cut: bool) -> Option<String> {
    if cut
        && let Err(error) = std::str::from_utf8(&bytes)
        && error.error_len().is_none()
    {
        bytes.truncate(error.valid_up_to());
    }
    String::from_utf8(bytes).ok()
}

/// The error for a program that was started and then could not be waited for.
fn lost(plan: &ExecPlan, error: &io::Error) -> Error {
    let kind = error.kind();
    Error::Client(format!("{} could not be waited for: {kind}", plan.program))
}

/// Wait for the program within its time limit. `None` means it ran out of
/// time; it has then been ended and reaped, and with [`Reach::Group`] so has
/// everything that stayed in its group. What left the group with `setsid` or
/// `setpgid` is beyond its reach.
fn wait_limited(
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
fn wait_until(child: &mut Child, limit: Duration) -> io::Result<Option<ExitStatus>> {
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
fn end(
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
fn ask(request: Option<EndRequest>, grace: Duration) -> bool {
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
/// the answer is `None`: the caller then kills at once instead of starting a
/// file that is not there. `None` on Windows while `SystemRoot` does not
/// hold an absolute path. The platform and the look at the file system are
/// passed in so that a test on any system can check every case.
fn end_request(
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
/// a system without one of [`KILL_PROGRAMS`].
fn group_kill(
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
/// keeps the negative id from being read as an option.
fn unix_signal(
    signal: &str,
    pid: u32,
    reach: Reach,
    runnable: &dyn Fn(&Path) -> bool,
) -> Option<EndRequest> {
    let mut programs = KILL_PROGRAMS.into_iter();
    let program = programs.find(|program| runnable(Path::new(program)))?;
    let target = match reach {
        Reach::Program => vec![pid.to_string()],
        Reach::Group => vec!["--".to_string(), format!("-{pid}")],
    };
    let args = std::iter::once(signal.to_string()).chain(target).collect();
    Some((program.to_string(), args))
}

/// The exit code to report for a program that ended with `code`, or was
/// ended by `signal`. Whatever does not fit 0 to 255 becomes 1, so that a
/// failure can never read as success.
fn exit_code(code: Option<i32>, signal: Option<i32>) -> i32 {
    match (code, signal) {
        (Some(code @ 0..=255), _) => code,
        // What a shell reports for a signal. No system has more than 127.
        (None, Some(signal @ 1..=127)) => 128 + signal,
        _ => 1,
    }
}

/// The signal that ended the program, if one did.
#[cfg(unix)]
fn signal_of(status: ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&status)
}

/// The signal that ended the program. Only Unix has signals.
#[cfg(not(unix))]
fn signal_of(_status: ExitStatus) -> Option<i32> {
    None
}

/// Where [`strip_ansi`] is in the text.
#[derive(Clone, Copy)]
enum Ansi {
    /// In ordinary text.
    Text,
    /// After `ESC`, or after `ESC` and intermediate characters.
    Escape,
    /// In a CSI sequence, `ESC [`, before its final character.
    Csi,
    /// In an OSC sequence, `ESC ]`, before its end.
    Osc,
}

/// Remove ANSI escape sequences (colours, cursor movement) and carriage
/// returns from terminal output.
///
/// Removed are CSI sequences (`ESC [` up to the final character), OSC
/// sequences (`ESC ]` up to `BEL` or `ESC \`) and the short escapes: `ESC`,
/// any intermediate characters and one final character, which covers the
/// two-character ones and `ESC ( B`. Everything else stays, text that is not
/// ASCII included. A sequence that breaks off is dropped as far as it went,
/// and the text after it stays; only an OSC sequence without an end takes
/// the rest of the text with it.
pub fn strip_ansi(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut state = Ansi::Text;
    for c in text.chars() {
        state = step(state, c, &mut clean);
    }
    clean
}

/// Take one character in: keep it in `clean` or drop it, and say where that
/// leaves [`strip_ansi`].
fn step(state: Ansi, c: char, clean: &mut String) -> Ansi {
    match (state, c) {
        (Ansi::Osc, BEL) => Ansi::Text,
        // Either the `ESC \` that ends the sequence or the start of the next
        // one; the escape rules below handle both.
        (Ansi::Osc, ESC) => Ansi::Escape,
        (Ansi::Osc, _) => Ansi::Osc,
        (Ansi::Escape, '[') => Ansi::Csi,
        (Ansi::Escape, ']') => Ansi::Osc,
        (Ansi::Escape, ' '..='/') => Ansi::Escape,
        (Ansi::Escape, '0'..='~') => Ansi::Text,
        (Ansi::Csi, ' '..='?') => Ansi::Csi,
        (Ansi::Csi, '@'..='~') => Ansi::Text,
        // From here on the character is ordinary, also when it breaks a
        // sequence off: a line end must not vanish into a broken colour code.
        (_, ESC) => Ansi::Escape,
        (_, '\r') => Ansi::Text,
        (_, c) => {
            clean.push(c);
            Ansi::Text
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;

    use super::*;

    /// A machine described by its environment variables. The lookup owns a
    /// copy of them, hence `use<>`: it borrows nothing.
    fn env_of(variables: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let variables: BTreeMap<String, String> = variables
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        move |name| variables.get(name).cloned()
    }

    /// A machine on which every file asked about can be run, so that the
    /// answer shows which candidate is tried first.
    fn anything(_: &Path) -> bool {
        true
    }

    /// A machine on which exactly `files` can be run.
    fn only(files: &[&str]) -> impl Fn(&Path) -> bool + use<> {
        let files: Vec<String> = files.iter().map(ToString::to_string).collect();
        move |path| {
            files
                .iter()
                .any(|file| Some(file.as_str()) == path.to_str())
        }
    }

    /// What [`locate`] finds on a Unix machine, as text: two paths can be
    /// equal as paths and still be spelled differently.
    fn on_unix(name: &str, path: &str, runnable: &dyn Fn(&Path) -> bool) -> Option<String> {
        locate(name, path, "", false, runnable).map(|found| found.to_string_lossy().into_owned())
    }

    /// What [`locate`] finds on a Windows machine, as text.
    fn on_windows(
        name: &str,
        path: &str,
        pathext: &str,
        runnable: &dyn Fn(&Path) -> bool,
    ) -> Option<String> {
        locate(name, path, pathext, true, runnable)
            .map(|found| found.to_string_lossy().into_owned())
    }

    /// The `PATHEXT` of an ordinary Windows machine.
    const PATHEXT: &str = ".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WSF;.MSC";

    /// A plan that starts `program` and nothing else.
    fn plan_for(program: &str) -> ExecPlan {
        ExecPlan {
            program: program.to_string(),
            ..ExecPlan::default()
        }
    }

    /// The message of the client error that `result` must be.
    fn client_error<T: std::fmt::Debug>(result: Result<T>) -> String {
        match result {
            Err(Error::Client(message)) => message,
            other => panic!("expected a client error, got {other:?}"),
        }
    }

    #[test]
    fn the_first_path_entry_that_holds_the_program_wins() {
        let files = only(&["/usr/bin/example-tool", "/opt/example/bin/example-tool"]);
        assert_eq!(
            on_unix(
                "example-tool",
                "/usr/local/bin:/opt/example/bin:/usr/bin",
                &files
            ),
            Some("/opt/example/bin/example-tool".to_string())
        );
    }

    #[test]
    fn a_program_no_path_entry_holds_is_not_found() {
        let files = only(&["/opt/example/bin/other-tool"]);
        assert_eq!(on_unix("example-tool", "/opt/example/bin", &files), None);
    }

    #[test]
    fn an_empty_path_entry_does_not_stand_for_the_current_directory() {
        assert_eq!(
            candidates("example-tool", ":/usr/bin::", "", false),
            ["/usr/bin/example-tool"]
        );
    }

    #[test]
    fn a_relative_path_entry_is_skipped() {
        assert_eq!(
            candidates("example-tool", "bin:.:./tools:../bin:/usr/bin", "", false),
            ["/usr/bin/example-tool"]
        );
    }

    #[test]
    fn on_windows_a_path_entry_without_drive_and_root_is_skipped() {
        assert_eq!(
            candidates(
                "example-tool.exe",
                r"tools;.;C:tools;\tools;C:\Example\bin",
                PATHEXT,
                true
            ),
            [r"C:\Example\bin\example-tool.exe"]
        );
    }

    #[test]
    fn a_path_entry_that_ends_in_a_separator_gets_no_second_one() {
        assert_eq!(
            candidates("example-tool", "/usr/bin/", "", false),
            ["/usr/bin/example-tool"]
        );
        assert_eq!(
            candidates("example-tool.exe", r"C:\Example\bin\", PATHEXT, true),
            [r"C:\Example\bin\example-tool.exe"]
        );
    }

    #[test]
    fn path_entries_are_split_at_the_separator_of_the_platform() {
        assert_eq!(
            candidates("example-tool", "/opt/a;b:/usr/bin", "", false),
            ["/opt/a;b/example-tool", "/usr/bin/example-tool"]
        );
        assert_eq!(
            candidates("example-tool.exe", r"C:\Example;D:\Tools", PATHEXT, true),
            [r"C:\Example\example-tool.exe", r"D:\Tools\example-tool.exe"]
        );
    }

    #[test]
    fn off_windows_a_name_is_tried_as_it_is_whatever_pathext_says() {
        assert_eq!(
            candidates("example-tool", "/usr/bin", PATHEXT, false),
            ["/usr/bin/example-tool"]
        );
    }

    #[test]
    fn on_windows_extensions_are_tried_in_pathext_order() {
        assert_eq!(
            on_windows("example-tool", r"C:\Example", ".CMD;.EXE", &anything),
            Some(r"C:\Example\example-tool.cmd".to_string())
        );
        assert_eq!(
            on_windows("example-tool", r"C:\Example", ".EXE;.CMD", &anything),
            Some(r"C:\Example\example-tool.exe".to_string())
        );
    }

    #[test]
    fn on_windows_every_extension_is_tried_in_one_entry_before_the_next_entry() {
        let files = only(&[r"C:\First\example-tool.cmd", r"D:\Second\example-tool.exe"]);
        assert_eq!(
            on_windows("example-tool", r"C:\First;D:\Second", ".EXE;.CMD", &files),
            Some(r"C:\First\example-tool.cmd".to_string())
        );
    }

    #[test]
    fn on_windows_only_the_four_extensions_a_process_starts_from_are_tried() {
        assert_eq!(
            candidates(
                "example-tool",
                r"C:\Example",
                ".JS;.com;.VBS;.Exe;.PS1;.BAT;.MSC;.cmd",
                true
            ),
            [
                r"C:\Example\example-tool.com",
                r"C:\Example\example-tool.exe",
                r"C:\Example\example-tool.bat",
                r"C:\Example\example-tool.cmd",
            ]
        );
    }

    #[test]
    fn on_windows_a_name_is_never_tried_without_an_extension() {
        let files = only(&[r"C:\Example\example-tool"]);
        assert_eq!(
            on_windows("example-tool", r"C:\Example", PATHEXT, &files),
            None
        );
        assert_eq!(
            on_windows("example-tool", r"C:\Example", ".JS;.VBS", &anything),
            None
        );
    }

    #[test]
    fn on_windows_a_name_with_a_runnable_extension_is_tried_as_it_is() {
        for name in [
            "example-tool.com",
            "example-tool.exe",
            "example-tool.bat",
            "example-tool.CMD",
        ] {
            assert_eq!(
                candidates(name, r"C:\Example", PATHEXT, true),
                [format!(r"C:\Example\{name}")]
            );
        }
    }

    #[test]
    fn on_windows_a_dot_in_a_name_is_not_yet_an_extension() {
        assert_eq!(
            on_windows("example-tool3.11", r"C:\Example", ".EXE", &anything),
            Some(r"C:\Example\example-tool3.11.exe".to_string())
        );
    }

    #[test]
    fn on_windows_a_pathext_that_is_not_set_counts_as_the_four_extensions() {
        assert_eq!(
            candidates("example-tool", r"C:\Example", "", true),
            [
                r"C:\Example\example-tool.com",
                r"C:\Example\example-tool.exe",
                r"C:\Example\example-tool.bat",
                r"C:\Example\example-tool.cmd",
            ]
        );
    }

    #[test]
    fn a_relative_name_with_a_separator_is_refused() {
        for name in [
            "bin/example-tool",
            "./example-tool",
            "../bin/example-tool",
            "example-tool/",
        ] {
            assert_eq!(on_unix(name, "/usr/bin", &anything), None, "{name}");
        }
        for name in [
            r"bin\example-tool.exe",
            r".\example-tool.exe",
            "bin/example-tool.exe",
            "C:example-tool.exe",
            r"\Example\example-tool.exe",
        ] {
            assert_eq!(
                on_windows(name, r"C:\Example", PATHEXT, &anything),
                None,
                "{name}"
            );
        }
    }

    #[test]
    fn an_absolute_name_is_checked_where_it_points_and_not_searched() {
        let elsewhere = only(&["/usr/bin/opt/example/bin/example-tool"]);
        assert_eq!(
            on_unix("/opt/example/bin/example-tool", "/usr/bin", &elsewhere),
            None
        );
        assert_eq!(
            on_unix("/opt/example/bin/example-tool", "/usr/bin", &anything),
            Some("/opt/example/bin/example-tool".to_string())
        );
    }

    #[test]
    fn on_windows_an_absolute_name_gets_its_extension_like_any_other() {
        assert_eq!(
            candidates(r"C:\Example\example-tool", r"D:\Tools", ".EXE;.CMD", true),
            [
                r"C:\Example\example-tool.exe",
                r"C:\Example\example-tool.cmd"
            ]
        );
        assert_eq!(
            candidates(r"\\example-host\share\example-tool.cmd", "", PATHEXT, true),
            [r"\\example-host\share\example-tool.cmd"]
        );
    }

    #[test]
    fn an_empty_name_is_no_program() {
        assert_eq!(on_unix("", "/usr/bin", &anything), None);
        assert_eq!(on_windows("", r"C:\Example", PATHEXT, &anything), None);
    }

    #[test]
    fn without_a_path_nothing_is_found() {
        assert_eq!(find_program("example-tool", &env_of(&[])), None);
    }

    /// A file named `name` in `dir` with the permission bits `mode`. It is
    /// only looked at, never started.
    #[cfg(unix)]
    fn file_with_mode(dir: &Path, name: &str, mode: u32) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        fs::write(&path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    /// Two directories below a tempdir and the `PATH` that lists the first
    /// before the second.
    #[cfg(unix)]
    fn two_entries(tmp: &Path) -> (PathBuf, PathBuf, String) {
        let (first, second) = (tmp.join("first"), tmp.join("second"));
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let path = format!("{}:{}", first.display(), second.display());
        (first, second, path)
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_an_execute_bit_is_found_on_path() {
        let tmp = tempfile::tempdir().unwrap();
        let (first, _, path) = two_entries(tmp.path());
        let tool = file_with_mode(&first, "example-tool", 0o700);
        let env = env_of(&[("PATH", &path)]);
        assert_eq!(find_program("example-tool", &env), Some(tool));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_without_an_execute_bit_is_passed_over() {
        let tmp = tempfile::tempdir().unwrap();
        let (first, second, path) = two_entries(tmp.path());
        file_with_mode(&first, "example-tool", 0o644);
        let tool = file_with_mode(&second, "example-tool", 0o755);
        let env = env_of(&[("PATH", &path)]);
        assert_eq!(find_program("example-tool", &env), Some(tool));
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_with_the_name_of_the_program_is_passed_over() {
        let tmp = tempfile::tempdir().unwrap();
        let (first, second, path) = two_entries(tmp.path());
        fs::create_dir(first.join("example-tool")).unwrap();
        let tool = file_with_mode(&second, "example-tool", 0o755);
        let env = env_of(&[("PATH", &path)]);
        assert_eq!(find_program("example-tool", &env), Some(tool));
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_to_a_program_is_found() {
        let tmp = tempfile::tempdir().unwrap();
        let (first, second, path) = two_entries(tmp.path());
        let tool = file_with_mode(&second, "example-tool-1.2", 0o755);
        std::os::unix::fs::symlink(tool, first.join("example-tool")).unwrap();
        let env = env_of(&[("PATH", &path)]);
        assert_eq!(
            find_program("example-tool", &env),
            Some(first.join("example-tool"))
        );
    }

    #[test]
    fn an_entry_that_is_a_name_covers_that_variable_only() {
        assert!(covers_on("EXAMPLE_TOKEN", "EXAMPLE_TOKEN", false));
        assert!(!covers_on("EXAMPLE_TOKEN", "EXAMPLE_TOKEN_FILE", false));
        assert!(!covers_on("EXAMPLE_TOKEN", "EXAMPLE", false));
    }

    #[test]
    fn an_entry_that_ends_in_a_star_covers_every_name_with_that_start() {
        assert!(covers_on("EXAMPLE_*", "EXAMPLE_TOKEN", false));
        assert!(covers_on("EXAMPLE_*", "EXAMPLE_", false));
        assert!(!covers_on("EXAMPLE_*", "EXAMPLE", false));
        assert!(!covers_on("EXAMPLE_*", "MY_EXAMPLE_TOKEN", false));
    }

    #[test]
    fn an_entry_that_is_only_a_star_covers_nothing() {
        for windows in [false, true] {
            assert!(!covers_on("*", "EXAMPLE_TOKEN", windows));
            assert!(!covers_on("*", "*", windows));
            assert!(!covers_on("*", "", windows));
        }
    }

    #[test]
    fn an_empty_entry_covers_nothing() {
        assert!(!covers_on("", "", false));
        assert!(!covers_on("", "EXAMPLE_TOKEN", false));
    }

    #[test]
    fn case_matters_off_windows() {
        assert!(!covers_on("Example_Token", "EXAMPLE_TOKEN", false));
        assert!(!covers_on("example_*", "EXAMPLE_TOKEN", false));
    }

    #[test]
    fn case_is_ignored_on_windows() {
        assert!(covers_on("Example_Token", "EXAMPLE_TOKEN", true));
        assert!(covers_on("example_*", "EXAMPLE_TOKEN", true));
        assert!(covers_on("EXAMPLE_*", "example_token", true));
        assert!(!covers_on("example_*", "EXAMPLE", true));
    }

    #[test]
    fn covers_applies_the_rule_of_the_system_it_runs_on() {
        assert_eq!(covers("example_*", "EXAMPLE_TOKEN"), cfg!(windows));
        assert!(covers("EXAMPLE_*", "EXAMPLE_TOKEN"));
    }

    #[test]
    fn the_covered_names_come_back_sorted_and_the_others_not_at_all() {
        let names = [
            "HOME",
            "EXAMPLE_TOKEN",
            "AWS_REGION",
            "EXAMPLE",
            "AWS_PROFILE",
        ];
        let entries = ["AWS_*".to_string(), "EXAMPLE_TOKEN".to_string()];
        let mut expected: Vec<String> = names
            .iter()
            .filter(|name| name.starts_with("AWS_") || **name == "EXAMPLE_TOKEN")
            .map(ToString::to_string)
            .collect();
        expected.sort();
        let covered = removed_names(names.iter().map(ToString::to_string), &entries, &[], false);
        assert_eq!(covered, expected);
        assert_eq!(covered, ["AWS_PROFILE", "AWS_REGION", "EXAMPLE_TOKEN"]);
    }

    #[test]
    fn a_name_two_entries_cover_is_listed_once() {
        let entries = ["EXAMPLE_*".to_string(), "EXAMPLE_TOKEN".to_string()];
        let names = ["EXAMPLE_TOKEN".to_string()];
        assert_eq!(
            removed_names(names.into_iter(), &entries, &[], false),
            ["EXAMPLE_TOKEN"]
        );
    }

    /// What is taken away from an environment that holds three cloud
    /// variables and a token, when `remove` is to go and `keep` is to stay.
    fn removed_of(remove: &[&str], keep: &[&str], windows: bool) -> Vec<String> {
        let names = ["AWS_PROFILE", "AWS_REGION", "AWS_SESSION", "EXAMPLE_TOKEN"];
        let owned = |entries: &[&str]| entries.iter().map(ToString::to_string).collect::<Vec<_>>();
        removed_names(
            owned(&names).into_iter(),
            &owned(remove),
            &owned(keep),
            windows,
        )
    }

    #[test]
    fn a_kept_name_is_spared_from_the_prefix_that_removes_it() {
        assert_eq!(
            removed_of(&["AWS_*"], &["AWS_PROFILE"], false),
            ["AWS_REGION", "AWS_SESSION"]
        );
    }

    #[test]
    fn a_kept_prefix_spares_a_variable_that_is_removed_by_name() {
        assert_eq!(
            removed_of(&["AWS_REGION", "EXAMPLE_TOKEN"], &["AWS_*"], false),
            ["EXAMPLE_TOKEN"]
        );
    }

    #[test]
    fn a_kept_entry_spares_nothing_it_does_not_cover() {
        assert_eq!(
            removed_of(
                &["AWS_*", "EXAMPLE_TOKEN"],
                &["AWS_PROFILE_*", "EXAMPLE"],
                false
            ),
            ["AWS_PROFILE", "AWS_REGION", "AWS_SESSION", "EXAMPLE_TOKEN"]
        );
    }

    #[test]
    fn a_kept_variable_that_nothing_removes_is_not_listed() {
        assert_eq!(
            removed_of(&[], &["AWS_PROFILE"], false),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_kept_name_is_matched_without_regard_to_case_on_windows_only() {
        assert_eq!(removed_of(&["AWS_*"], &["aws_profile"], false).len(), 3);
        assert_eq!(
            removed_of(&["AWS_*"], &["aws_profile"], true),
            ["AWS_REGION", "AWS_SESSION"]
        );
    }

    #[test]
    fn removed_variables_are_looked_up_in_the_real_environment() {
        // The one variable a test run cannot be without.
        let mut plan = plan_for("example-tool");
        plan.env_remove = vec!["PATH".to_string(), "EXAMPLE_ABSENT_*".to_string()];
        let removed = removed_variables(&plan);
        assert_eq!(removed.len(), 1);
        assert!(removed.iter().all(|name| name.eq_ignore_ascii_case("PATH")));
    }

    #[test]
    fn an_exit_code_from_0_to_255_is_reported_as_it_is() {
        for code in [0, 1, 2, 124, 255] {
            assert_eq!(exit_code(Some(code), None), code);
        }
    }

    #[test]
    fn an_exit_code_outside_0_to_255_is_reported_as_1() {
        // 0xC0000005 is how Windows reports an access violation.
        for code in [-1, 256, i32::MIN, i32::MAX, -1_073_741_819] {
            assert_eq!(exit_code(Some(code), None), 1);
        }
    }

    #[test]
    fn a_signal_is_reported_as_128_plus_its_number() {
        for signal in [1, 9, 15] {
            assert_eq!(exit_code(None, Some(signal)), 128 + signal);
        }
    }

    #[test]
    fn an_end_without_code_and_signal_is_never_reported_as_0() {
        assert_eq!(exit_code(None, None), 1);
        assert_eq!(exit_code(None, Some(0)), 1);
        assert_eq!(exit_code(None, Some(i32::MAX)), 1);
    }

    /// The request to end the process 4242 on a Unix machine on which
    /// exactly `files` can be run.
    fn unix_end_request(files: &[&str]) -> Option<EndRequest> {
        end_request(4242, Reach::Program, &env_of(&[]), false, &only(files))
    }

    /// `program` with these arguments, as a request.
    fn helper(program: &str, args: &[&str]) -> Option<EndRequest> {
        let args = args.iter().map(ToString::to_string).collect();
        Some((program.to_string(), args))
    }

    #[test]
    fn on_unix_a_program_in_a_group_of_its_own_is_asked_to_end_with_its_group() {
        let request = end_request(4242, Reach::Group, &env_of(&[]), false, &anything);
        assert_eq!(request, helper("/bin/kill", &["-TERM", "--", "-4242"]));
    }

    #[test]
    fn on_unix_the_group_of_a_program_is_killed_and_a_program_alone_has_none() {
        let kill = group_kill(4242, Reach::Group, false, &anything);
        assert_eq!(kill, helper("/bin/kill", &["-KILL", "--", "-4242"]));
        assert_eq!(group_kill(4242, Reach::Program, false, &anything), None);
        assert_eq!(group_kill(4242, Reach::Group, false, &only(&[])), None);
    }

    #[test]
    fn on_windows_no_group_is_killed_because_taskkill_ends_the_tree() {
        assert_eq!(group_kill(4242, Reach::Group, true, &anything), None);
        let env = env_of(&[("SystemRoot", r"C:\Windows")]);
        let request = end_request(4242, Reach::Group, &env, true, &anything);
        let args = ["/T", "/F", "/PID", "4242"];
        assert_eq!(request, helper(r"C:\Windows\System32\taskkill.exe", &args));
    }

    /// The request that `program` sends the process 4242 the signal to end.
    fn term_with(program: &str) -> Option<EndRequest> {
        let args = vec!["-TERM".to_string(), "4242".to_string()];
        Some((program.to_string(), args))
    }

    #[test]
    fn on_unix_a_program_is_asked_to_end_with_bin_kill_and_term() {
        let both = unix_end_request(&["/usr/bin/kill", "/bin/kill"]);
        assert_eq!(both, term_with("/bin/kill"));
    }

    #[test]
    fn on_unix_the_kill_of_usr_bin_asks_where_bin_has_none() {
        assert_eq!(
            unix_end_request(&["/usr/bin/kill"]),
            term_with("/usr/bin/kill")
        );
    }

    #[test]
    fn on_unix_without_a_kill_program_nobody_is_asked() {
        assert_eq!(unix_end_request(&["/usr/local/bin/kill"]), None);
    }

    #[test]
    fn a_command_line_runs_through_sh_as_one_argument() {
        let command = "example-statusline --short \"a b\"";
        let line = shell_line(command, "{}", false);
        let args = vec!["-c".to_string(), command.to_string()];
        assert_eq!((line.plan.program.as_str(), line.plan.args), ("sh", args));
        assert_eq!(line.raw_tail, None);
    }

    #[test]
    fn on_windows_a_command_line_reaches_cmd_unquoted_by_us_inside_one_pair_of_quotes() {
        let command = r#"node "C:\Program Files\example\status.js""#;
        let line = shell_line(command, "{}", true);
        let flags = ["/D", "/S", "/C"].map(str::to_string).to_vec();
        assert_eq!((line.plan.program.as_str(), line.plan.args), ("cmd", flags));
        assert_eq!(line.raw_tail, Some(format!("\"{command}\"")));
    }

    #[test]
    fn a_command_line_gets_the_input_and_the_environment_as_they_are() {
        for windows in [false, true] {
            let plan = shell_line("example-statusline", "{\"example\":1}", windows).plan;
            assert_eq!(plan.stdin.as_deref(), Some("{\"example\":1}"));
            assert!(plan.env.is_empty() && plan.env_remove.is_empty());
        }
    }

    #[test]
    fn on_windows_a_program_is_asked_to_end_with_taskkill_below_the_system_root() {
        let env = env_of(&[("SystemRoot", r"C:\Windows")]);
        let args = ["/T", "/F", "/PID", "4242"].map(str::to_string).to_vec();
        assert_eq!(
            end_request(4242, Reach::Program, &env, true, &anything),
            Some((r"C:\Windows\System32\taskkill.exe".to_string(), args))
        );
    }

    #[test]
    fn on_windows_there_is_no_helper_without_an_absolute_system_root() {
        let none = env_of(&[]);
        assert_eq!(
            end_request(4242, Reach::Program, &none, true, &anything),
            None
        );
        let relative = env_of(&[("SystemRoot", "Windows")]);
        assert_eq!(
            end_request(4242, Reach::Program, &relative, true, &anything),
            None
        );
    }

    #[test]
    fn a_helper_that_cannot_be_started_has_not_asked() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("no-such-helper");
        let request = (missing.to_string_lossy().into_owned(), Vec::new());
        assert!(!ask(Some(request), Duration::from_secs(30)));
        assert!(!ask(None, Duration::from_secs(30)));
    }

    #[test]
    fn output_up_to_the_limit_is_kept_whole() {
        let (kept, cut) = read_bounded(&b"Example"[..], 7).unwrap();
        assert_eq!((kept.as_slice(), cut), (&b"Example"[..], false));
    }

    #[test]
    fn output_past_the_limit_is_cut_and_said_to_be() {
        let (kept, cut) = read_bounded(&b"Example output"[..], 7).unwrap();
        assert_eq!((kept.as_slice(), cut), (&b"Example"[..], true));
    }

    #[test]
    fn output_past_the_limit_is_still_read_to_its_end() {
        let mut source = io::Cursor::new(vec![b'x'; 10_000]);
        read_bounded(&mut source, 100).unwrap();
        assert_eq!(source.position(), 10_000);
    }

    #[test]
    fn a_character_the_limit_cut_in_two_is_dropped() {
        let text = "Büro";
        let cut_in_u_umlaut = text.as_bytes()[..2].to_vec();
        assert_eq!(text_of(cut_in_u_umlaut, true), Some("B".to_string()));
    }

    #[test]
    fn half_a_character_at_the_end_of_whole_output_is_not_text() {
        let half = "Büro".as_bytes()[..2].to_vec();
        assert_eq!(text_of(half, false), None);
    }

    #[test]
    fn a_wrong_byte_inside_cut_output_is_not_text() {
        assert_eq!(text_of(vec![b'a', 0xff, b'b'], true), None);
    }

    #[test]
    fn coloured_output_becomes_plain_text() {
        let coloured =
            "\u{1b}[38;5;141mCredits\u{1b}[0m (199.37 of 10000 covered in plan), 2.0%\r\n";
        assert_eq!(
            strip_ansi(coloured),
            "Credits (199.37 of 10000 covered in plan), 2.0%\n"
        );
    }

    #[test]
    fn cursor_movement_and_erasing_are_removed() {
        let spinner = "\u{1b}[?25l\u{1b}[2K\u{1b}[1GLoading usage\u{1b}[1A\u{1b}[?25h";
        assert_eq!(strip_ansi(spinner), "Loading usage");
    }

    #[test]
    fn a_title_sequence_ended_by_bel_is_removed() {
        let titled = "\u{1b}]0;Example title\u{7}5 hours left";
        assert_eq!(strip_ansi(titled), "5 hours left");
    }

    #[test]
    fn a_link_sequence_ended_by_escape_backslash_is_removed() {
        let linked =
            "see \u{1b}]8;;https://example.com/usage\u{1b}\\Usage\u{1b}]8;;\u{1b}\\ for more";
        assert_eq!(strip_ansi(linked), "see Usage for more");
    }

    #[test]
    fn two_character_escapes_are_removed() {
        assert_eq!(strip_ansi("\u{1b}7saved\u{1b}8\u{1b}c"), "saved");
    }

    #[test]
    fn an_escape_with_an_intermediate_character_is_removed_whole() {
        // What `tput sgr0` prints: back to the ASCII set, then colours off.
        assert_eq!(strip_ansi("Plan\u{1b}(B\u{1b}[m: Example"), "Plan: Example");
    }

    #[test]
    fn carriage_returns_are_removed_and_other_controls_stay() {
        assert_eq!(strip_ansi("a\r\nb\rc\td\u{7}\n"), "a\nbc\td\u{7}\n");
    }

    #[test]
    fn text_that_is_not_ascii_stays() {
        let text = "\u{1b}[1mBüro\u{1b}[0m – 20 % übrig ✓ 残り";
        assert_eq!(strip_ansi(text), "Büro – 20 % übrig ✓ 残り");
    }

    #[test]
    fn text_without_escapes_is_left_alone() {
        let text = "[plan] 12 of 50 requests; resets ~14:00 (UTC)\n";
        assert_eq!(strip_ansi(text), text);
    }

    #[test]
    fn a_colour_code_that_breaks_off_does_not_take_the_next_line_with_it() {
        assert_eq!(strip_ansi("\u{1b}[31\nnext line"), "\nnext line");
        assert_eq!(strip_ansi("\u{1b}[31\u{1b}[0mtext"), "text");
        assert_eq!(strip_ansi("text\u{1b}"), "text");
    }

    #[test]
    fn a_program_that_is_not_on_path_is_a_client_error() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_string_lossy().into_owned();
        let env = env_of(&[("PATH", &dir)]);
        let plan = plan_for("example-tool");
        let run = client_error(run_to_end(&plan, tmp.path(), 30, &env));
        let captured = client_error(capture(&plan, tmp.path(), 30, &env));
        assert_eq!(run, "example-tool is not on PATH");
        assert_eq!(captured, run);
    }

    /// Limits for a test that is not about time: far more than a script
    /// needs on a busy machine. Nothing in such a test runs into them.
    #[cfg(unix)]
    const ROOMY: Limits = Limits {
        time: Duration::from_secs(60),
        grace: Duration::from_secs(30),
    };

    /// What a test allows for something that must not take long: well below
    /// the twenty seconds after which a waiting script ends by itself, and
    /// well above what a busy machine needs to start and end a process.
    #[cfg(unix)]
    const SOON: Duration = Duration::from_secs(10);

    /// A loop that keeps a script alive for at most twenty seconds without a
    /// long-running command of its own: the shell gets to handle a signal
    /// between two short sleeps, and nothing is left behind when it is
    /// killed. Every script that waits has an end of its own like this one.
    #[cfg(unix)]
    const WAIT_20S: &str = "i=0\nwhile [ $i -lt 200 ]; do sleep 0.1; i=$((i+1)); done";

    /// A tempdir that holds one executable `#!/bin/sh` script, the plan that
    /// starts it by name, and the `PATH` that finds it.
    #[cfg(unix)]
    struct Stage {
        /// The directory the script lives and runs in.
        dir: tempfile::TempDir,
        /// The plan; a test adds input, arguments and variables.
        plan: ExecPlan,
    }

    #[cfg(unix)]
    impl Stage {
        /// The name the script is started by.
        const PROGRAM: &'static str = "example-tool";

        /// A stage whose script runs the shell commands in `body`.
        fn new(body: &str) -> Stage {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().unwrap();
            let text = dir.path().join("script.txt");
            let script = dir.path().join(Self::PROGRAM);
            fs::write(&text, format!("#!/bin/sh\n{body}\n")).unwrap();
            // The script is put in place by another process. Were it written
            // from here, a test on another thread could start a child in
            // that moment, the child would hold the open file for an
            // instant, and starting the script would fail as "text file
            // busy".
            let copied = Command::new("/bin/cp").arg(&text).arg(&script).status();
            assert!(copied.unwrap().success());
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            Stage {
                dir,
                plan: plan_for(Self::PROGRAM),
            }
        }

        /// The machine the script is found on: a `PATH` of the tempdir only.
        fn env(&self) -> impl Fn(&str) -> Option<String> + use<> {
            env_of(&[("PATH", &self.dir.path().to_string_lossy())])
        }

        /// Run the script to its end within `limits`.
        fn run(&self, limits: Limits) -> Result<i32> {
            run_within(&self.plan, self.dir.path(), limits, &self.env())
        }

        /// Capture what the script prints within `limits`.
        fn capture(&self, limits: Limits) -> Result<String> {
            let env = self.env();
            begin(&self.plan, None, self.dir.path(), &env, Reach::Program)?.finish(limits, &env)
        }

        /// Capture what the script prints within `limits`, with the script
        /// in a process group of its own, as a chained status line runs.
        fn capture_in_group(&self, limits: Limits) -> Result<String> {
            let env = self.env();
            begin(&self.plan, None, self.dir.path(), &env, Reach::Group)?.finish(limits, &env)
        }

        /// Capture what the script prints within `limit`, the way a helper
        /// is captured that has a part of a second.
        fn capture_briefly(&self, limit: Duration) -> Result<String> {
            let line = ShellLine {
                plan: self.plan.clone(),
                raw_tail: None,
            };
            capture_briefly(&line, self.dir.path(), limit, &self.env())
        }

        /// What the script wrote into the file `name` beside itself, without
        /// the line end; `None` when it wrote no such file.
        fn note(&self, name: &str) -> Option<String> {
            let text = fs::read_to_string(self.dir.path().join(name)).ok()?;
            Some(text.trim_end().to_string())
        }

        /// The process id the script wrote into the file `name`.
        fn pid(&self, name: &str) -> u32 {
            let written = self.note(name).expect("the script wrote its process id");
            written.parse().unwrap()
        }

        /// Start the script without the code under test and wait until it
        /// has written the file `ready`. From then on its traps are in
        /// place, however long the machine took to start it.
        fn spawn_ready(&self) -> Child {
            let child = Command::new(self.dir.path().join(Self::PROGRAM))
                .current_dir(self.dir.path())
                .spawn()
                .unwrap();
            let waiting = Instant::now();
            while self.note("ready").is_none() {
                assert!(waiting.elapsed() < ROOMY.time, "the script did not start");
                thread::sleep(POLL);
            }
            child
        }
    }

    /// Run the shell's own `kill` with `signal` on the process `pid`, and
    /// say whether there was such a process. `-0` sends nothing and only
    /// asks.
    #[cfg(unix)]
    fn shell_kill(signal: &str, pid: u32) -> bool {
        Command::new("/bin/sh")
            .args(["-c", "kill \"$1\" \"$2\" 2>/dev/null", "sh", signal])
            .arg(pid.to_string())
            .status()
            .unwrap()
            .success()
    }

    /// Limits for a program whose time is up the moment anybody looks, and
    /// that then gets `grace` to end.
    #[cfg(unix)]
    fn out_of_time(grace: Duration) -> Limits {
        Limits {
            time: Duration::ZERO,
            grace,
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_program_reads_the_plans_input_and_then_its_end() {
        let mut stage = Stage::new("cat");
        stage.plan.stdin = Some("Example input\nsecond line\n".to_string());
        assert_eq!(
            stage.capture(ROOMY).unwrap(),
            "Example input\nsecond line\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn input_larger_than_a_pipe_goes_in_while_the_output_comes_out() {
        let mut stage = Stage::new("cat");
        let input = "Example input\n".repeat(20_000);
        stage.plan.stdin = Some(input.clone());
        assert_eq!(stage.capture(ROOMY).unwrap(), input);
    }

    #[cfg(unix)]
    #[test]
    fn without_input_the_program_reads_the_end_at_once() {
        let stage = Stage::new("cat\necho done");
        assert_eq!(stage.capture(ROOMY).unwrap(), "done\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_does_not_read_its_input_is_not_an_error() {
        let mut stage = Stage::new("exit 0");
        // More than a pipe holds, so the write cannot have gone through.
        stage.plan.stdin = Some("Example input\n".repeat(100_000));
        assert_eq!(stage.run(ROOMY).unwrap(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn arguments_reach_the_program_one_by_one_and_unread_by_a_shell() {
        let mut stage = Stage::new("printf '%s\\n' \"$@\"");
        let args = ["two words", "$HOME", "*", "a;b", ""];
        stage.plan.args = args.iter().map(ToString::to_string).collect();
        assert_eq!(
            stage.capture(ROOMY).unwrap(),
            "two words\n$HOME\n*\na;b\n\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_cannot_be_started_is_a_client_error() {
        let stage = Stage::new("exit 0");
        let missing = stage.dir.path().join("no-such-directory");
        let result = run_within(&stage.plan, &missing, ROOMY, &stage.env());
        let message = client_error(result);
        assert!(message.starts_with("example-tool could not be started: "));
    }

    #[cfg(unix)]
    #[test]
    fn the_program_runs_in_the_given_directory() {
        let stage = Stage::new("pwd -P");
        let printed = stage.capture(ROOMY).unwrap();
        assert_eq!(
            Path::new(printed.trim_end()),
            fs::canonicalize(stage.dir.path()).unwrap()
        );
    }

    /// A script that prints one variable cargo gives every test run, or
    /// `removed` when it is not set.
    #[cfg(unix)]
    const PRINT_PKG_NAME: &str = "printf '%s' \"${CARGO_PKG_NAME-removed}\"";

    #[cfg(unix)]
    #[test]
    fn the_program_inherits_the_environment_of_this_process() {
        // Fails when the tests are not started by cargo; the two tests after
        // this one mean nothing then.
        let inherited = std::env::var("CARGO_PKG_NAME").expect("run the tests with cargo");
        let stage = Stage::new(PRINT_PKG_NAME);
        assert_eq!(stage.capture(ROOMY).unwrap(), inherited);
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_the_plan_removes_does_not_reach_the_program() {
        let mut stage = Stage::new(PRINT_PKG_NAME);
        stage.plan.env_remove = vec!["CARGO_PKG_*".to_string()];
        assert_eq!(stage.capture(ROOMY).unwrap(), "removed");
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_the_plan_keeps_reaches_the_program_despite_the_prefix() {
        let mut stage = Stage::new(PRINT_PKG_NAME);
        stage.plan.env_remove = vec!["CARGO_PKG_*".to_string()];
        stage.plan.env_keep = vec!["CARGO_PKG_NAME".to_string()];
        assert_eq!(stage.capture(ROOMY).unwrap(), env!("CARGO_PKG_NAME"));
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_next_to_a_kept_one_is_still_removed() {
        let mut stage = Stage::new("printf '%s' \"${CARGO_PKG_VERSION-removed}\"");
        stage.plan.env_remove = vec!["CARGO_PKG_*".to_string()];
        stage.plan.env_keep = vec!["CARGO_PKG_NAME".to_string()];
        assert_eq!(stage.capture(ROOMY).unwrap(), "removed");
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_the_plan_sets_reaches_the_program() {
        let mut stage = Stage::new("printf '%s' \"$EXAMPLE_SETTING\"");
        stage.plan.env = BTreeMap::from([("EXAMPLE_SETTING".to_string(), "a value".to_string())]);
        assert_eq!(stage.capture(ROOMY).unwrap(), "a value");
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_the_plan_removes_and_sets_has_the_plans_value() {
        let mut stage = Stage::new(PRINT_PKG_NAME);
        stage.plan.env_remove = vec!["CARGO_PKG_*".to_string()];
        stage.plan.env = BTreeMap::from([("CARGO_PKG_NAME".to_string(), "Example".to_string())]);
        assert_eq!(stage.capture(ROOMY).unwrap(), "Example");
    }

    #[cfg(unix)]
    #[test]
    fn the_exit_code_of_the_program_is_returned() {
        assert_eq!(Stage::new("exit 7").run(ROOMY).unwrap(), 7);
        assert_eq!(Stage::new("exit 0").run(ROOMY).unwrap(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_ended_by_a_signal_gives_128_plus_the_signal() {
        const SIGKILL: i32 = 9;
        let stage = Stage::new("kill -KILL $$");
        assert_eq!(stage.run(ROOMY).unwrap(), 128 + SIGKILL);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_runs_out_of_time_is_ended_and_reported_as_a_timeout() {
        // Three seconds leave a busy machine time to start the script and
        // let it write its process id before the limit.
        let stage = Stage::new("echo $$ > pid\nexec sleep 20");
        let started = Instant::now();
        let code = run_to_end(&stage.plan, stage.dir.path(), 3, &stage.env()).unwrap();
        assert_eq!(code, TIMEOUT_EXIT);
        assert!(started.elapsed() >= Duration::from_secs(3));
        assert!(started.elapsed() < SOON);
        assert!(!shell_kill("-0", stage.pid("pid")));
    }

    #[cfg(unix)]
    #[test]
    fn a_brief_capture_returns_what_the_program_printed() {
        let stage = Stage::new("printf 'Example line'");
        let printed = stage.capture_briefly(ROOMY.time);
        assert_eq!(printed.unwrap(), "Example line");
    }

    #[cfg(unix)]
    #[test]
    fn a_brief_capture_ends_a_program_that_takes_longer_than_its_part_of_a_second() {
        // The script ignores the request to end, so only the kill after the
        // brief grace can end it. Two seconds leave a busy machine time to
        // write the process id before the limit; the bound below still tells
        // a brief grace from the five seconds a task gets.
        let stage = Stage::new("trap '' TERM\necho $$ > pid\nexec sleep 20");
        let limit = Duration::from_secs(2);
        let started = Instant::now();
        let result = stage.capture_briefly(limit);
        let took = started.elapsed();
        assert_eq!(client_error(result), "example-tool ran out of time");
        assert!(took >= limit);
        assert!(
            took < limit + Duration::from_secs(KILL_GRACE_SECS),
            "{took:?}"
        );
        assert!(!shell_kill("-0", stage.pid("pid")));
    }

    /// Wait until no process `pid` is left, and say whether that happened
    /// within [`SOON`]. A process that was killed is gone only once its
    /// parent has reaped it, which for an orphan takes a moment.
    #[cfg(unix)]
    fn gone_soon(pid: u32) -> bool {
        let waiting = Instant::now();
        while shell_kill("-0", pid) {
            if waiting.elapsed() > SOON {
                return false;
            }
            thread::sleep(POLL);
        }
        true
    }

    /// A script that starts a sleep of its own in the background, notes its
    /// process id in `holder`, and then waits for twenty seconds. With
    /// `ignore` both ignore the request to end.
    #[cfg(unix)]
    fn with_a_background_sleep(ignore: bool) -> Stage {
        let trap = if ignore { "trap '' TERM\n" } else { "" };
        Stage::new(&format!(
            "{trap}sleep 20 &\necho $! > holder\necho ready > ready\nexec sleep 20"
        ))
    }

    /// Capture `stage` in a group of its own until it runs out of a time
    /// long enough for it to write `ready`, assert that it did, and return
    /// the id of the sleep it started in the background.
    #[cfg(unix)]
    fn captured_until_out_of_time(stage: &Stage, grace: Duration) -> u32 {
        let limits = Limits {
            time: Duration::from_secs(3),
            grace,
        };
        let message = client_error(stage.capture_in_group(limits));
        assert_eq!(message, "example-tool ran out of time");
        assert_eq!(stage.note("ready"), Some("ready".to_string()));
        stage.pid("holder")
    }

    #[cfg(unix)]
    #[test]
    fn a_capture_in_a_group_that_runs_out_of_time_ends_what_the_program_started() {
        if !can_ask_to_end() {
            return;
        }
        let stage = with_a_background_sleep(false);
        let holder = captured_until_out_of_time(&stage, ROOMY.grace);
        let gone = gone_soon(holder);
        // The sleep is this test's own, and is not left to run out.
        shell_kill("-KILL", holder);
        assert!(gone, "the background sleep outlived the capture");
    }

    #[cfg(unix)]
    #[test]
    fn a_capture_in_a_group_that_runs_out_of_time_kills_what_ignores_the_request_to_end() {
        if !can_ask_to_end() {
            return;
        }
        let stage = with_a_background_sleep(true);
        let holder = captured_until_out_of_time(&stage, Duration::from_millis(300));
        let gone = gone_soon(holder);
        shell_kill("-KILL", holder);
        assert!(gone, "the background sleep outlived the capture");
    }

    /// Whether this machine has a program that asks a process to end. A
    /// test of that request has nothing to say on one without, and says so
    /// instead of failing: a system without procps is no fault of the code.
    #[cfg(unix)]
    fn can_ask_to_end() -> bool {
        let found = end_request(4242, Reach::Program, &env_of(&[]), false, &is_runnable);
        let found = found.is_some();
        if !found {
            eprintln!("skipped: none of {KILL_PROGRAMS:?} is on this machine");
        }
        found
    }

    /// A script that notes that it was asked to end, and then does.
    #[cfg(unix)]
    fn obliging() -> Stage {
        Stage::new(&format!(
            "trap 'echo asked > asked; exit 0' TERM\necho ready > ready\n{WAIT_20S}"
        ))
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_ran_out_of_time_is_first_asked_to_end() {
        if !can_ask_to_end() {
            return;
        }
        let stage = obliging();
        let mut child = stage.spawn_ready();
        let status = wait_limited(
            &mut child,
            out_of_time(ROOMY.grace),
            Reach::Program,
            &env_of(&[]),
        )
        .unwrap();
        assert!(status.is_none());
        assert_eq!(stage.note("asked"), Some("asked".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_ends_when_asked_is_not_given_the_whole_grace_period() {
        if !can_ask_to_end() {
            return;
        }
        let stage = obliging();
        let mut child = stage.spawn_ready();
        let started = Instant::now();
        wait_limited(
            &mut child,
            out_of_time(ROOMY.grace),
            Reach::Program,
            &env_of(&[]),
        )
        .unwrap();
        assert!(started.elapsed() < SOON);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_ignores_the_request_is_killed_after_the_grace_period() {
        if !can_ask_to_end() {
            return;
        }
        let stage = Stage::new(&format!("trap '' TERM\necho ready > ready\n{WAIT_20S}"));
        let mut child = stage.spawn_ready();
        let pid = child.id();
        // Long enough that a busy machine starts the helper within it.
        let grace = Duration::from_secs(3);
        let started = Instant::now();
        wait_limited(&mut child, out_of_time(grace), Reach::Program, &env_of(&[])).unwrap();
        // It outlived the request, so only the kill can have ended it.
        assert!(started.elapsed() >= grace);
        assert!(started.elapsed() < SOON);
        assert!(!shell_kill("-0", pid));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_nobody_could_ask_is_killed_without_waiting() {
        let stage = Stage::new(&format!("echo ready > ready\n{WAIT_20S}"));
        let mut child = stage.spawn_ready();
        let pid = child.id();
        let started = Instant::now();
        end(&mut child, None, None, ROOMY.grace).unwrap();
        assert!(started.elapsed() < SOON);
        assert!(!shell_kill("-0", pid));
    }

    #[cfg(unix)]
    #[test]
    fn capture_reports_a_timeout_as_a_client_error() {
        let stage = Stage::new("echo Example-output\nexec sleep 20");
        let limits = Limits {
            time: Duration::from_secs(1),
            grace: ROOMY.grace,
        };
        let message = client_error(stage.capture(limits));
        assert_eq!(message, "example-tool ran out of time");
    }

    #[cfg(unix)]
    #[test]
    fn capture_reports_a_failed_program_without_quoting_what_it_printed() {
        let stage = Stage::new("echo Example-output\nexit 3");
        let message = client_error(stage.capture(ROOMY));
        assert_eq!(message, "example-tool ended with exit code 3");
    }

    #[cfg(unix)]
    #[test]
    fn capture_refuses_output_that_is_not_utf8_without_quoting_it() {
        let stage = Stage::new("printf 'Example-output \\377\\376\\n'");
        let message = client_error(stage.capture(ROOMY));
        assert_eq!(message, "example-tool printed text that is not UTF-8");
    }

    #[cfg(unix)]
    #[test]
    fn capture_discards_standard_error() {
        // The script itself says where its standard error leads.
        let stage = Stage::new(
            "echo Example-error >&2\n\
             if [ /dev/fd/2 -ef /dev/null ]; then echo discarded; else echo kept; fi",
        );
        assert_eq!(stage.capture(ROOMY).unwrap(), "discarded\n");
    }

    #[cfg(unix)]
    #[test]
    fn capture_keeps_the_limit_and_lets_the_program_write_the_rest() {
        // Past the limit by far more than a pipe holds: a program nobody
        // reads from any more would stop here, or fail at writing, and
        // either way never reach its last command.
        let written = MAX_CAPTURE_BYTES + 512 * 1024;
        let stage = Stage::new(&format!(
            "head -c {written} /dev/zero | tr '\\0' 'x' && echo end > finished"
        ));
        let output = stage.capture(ROOMY).unwrap();
        assert_eq!(output.len() as u64, MAX_CAPTURE_BYTES);
        assert!(output.bytes().all(|byte| byte == b'x'));
        assert_eq!(stage.note("finished"), Some("end".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn capture_does_not_wait_for_output_something_else_holds_open() {
        // The sleep in the background inherits the output and would keep it
        // open for twenty seconds after the script has ended.
        let stage = Stage::new("sleep 20 &\necho $! > holder\necho Example-output");
        let limits = Limits {
            time: ROOMY.time,
            grace: Duration::from_millis(300),
        };
        let started = Instant::now();
        let result = stage.capture(limits);
        let took = started.elapsed();
        // The sleep is this test's own, and is not left to run out.
        shell_kill("-TERM", stage.pid("holder"));
        assert_eq!(
            client_error(result),
            "example-tool left its output open or unreadable"
        );
        assert!(took < SOON);
    }

    #[cfg(unix)]
    #[test]
    fn a_capture_in_a_group_kills_what_holds_its_output_open() {
        if !can_ask_to_end() {
            return;
        }
        let stage = Stage::new("sleep 20 &\necho $! > holder\necho Example-output");
        let limits = Limits {
            time: ROOMY.time,
            grace: Duration::from_millis(300),
        };
        let result = stage.capture_in_group(limits);
        let holder = stage.pid("holder");
        let gone = gone_soon(holder);
        shell_kill("-KILL", holder);
        assert_eq!(
            client_error(result),
            "example-tool left its output open or unreadable"
        );
        assert!(gone, "the sleep that held the output outlived the capture");
    }

    /// The process group of the process `pid`, as `ps` reports it; `None`
    /// on a machine without `/bin/ps`.
    #[cfg(unix)]
    fn group_of(pid: u32) -> Option<String> {
        let ps = Command::new("/bin/ps")
            .args(["-o", "pgid=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        Some(String::from_utf8_lossy(&ps.stdout).trim().to_string())
    }

    /// The process group the script noted with [`NOTE_GROUP`]. `ps` pads the
    /// number with blanks on the left, which are not part of it.
    #[cfg(unix)]
    fn noted_group(stage: &Stage) -> Option<String> {
        stage.note("pgid").map(|group| group.trim().to_string())
    }

    /// A script that notes its process group in the file `pgid`.
    #[cfg(unix)]
    const NOTE_GROUP: &str = "/bin/ps -o pgid= -p $$ > pgid";

    #[cfg(unix)]
    #[test]
    fn a_task_stays_in_the_process_group_of_its_caller() {
        let Some(ours) = group_of(std::process::id()) else {
            eprintln!("skipped: /bin/ps is not on this machine");
            return;
        };
        let stage = Stage::new(NOTE_GROUP);
        assert_eq!(stage.run(ROOMY).unwrap(), 0);
        assert_eq!(noted_group(&stage), Some(ours));
    }

    #[cfg(unix)]
    #[test]
    fn a_capture_stays_in_the_process_group_of_its_caller() {
        let Some(ours) = group_of(std::process::id()) else {
            eprintln!("skipped: /bin/ps is not on this machine");
            return;
        };
        let stage = Stage::new(NOTE_GROUP);
        stage.capture(ROOMY).unwrap();
        assert_eq!(noted_group(&stage), Some(ours));
    }

    #[cfg(unix)]
    #[test]
    fn a_brief_capture_leads_a_process_group_of_its_own() {
        if group_of(std::process::id()).is_none() {
            eprintln!("skipped: /bin/ps is not on this machine");
            return;
        }
        let stage = Stage::new(&format!("echo $$ > pid\n{NOTE_GROUP}"));
        stage.capture_briefly(ROOMY.time).unwrap();
        assert_eq!(noted_group(&stage), Some(stage.pid("pid").to_string()));
    }

    /// A tempdir with one `.cmd` file in it, and the plan that starts it by
    /// its name without the extension.
    #[cfg(windows)]
    fn cmd_stage(body: &str) -> (tempfile::TempDir, ExecPlan) {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("example-tool.cmd");
        fs::write(script, format!("@echo off\r\n{body}\r\n")).unwrap();
        (dir, plan_for("example-tool"))
    }

    /// The machine a [`cmd_stage`] is found on: a `PATH` of its tempdir only.
    #[cfg(windows)]
    fn cmd_env(dir: &tempfile::TempDir) -> impl Fn(&str) -> Option<String> + use<> {
        env_of(&[("PATH", &dir.path().to_string_lossy())])
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_a_cmd_file_gets_the_variables_the_plan_sets() {
        let (dir, mut plan) = cmd_stage("echo %EXAMPLE_SETTING%");
        plan.env = BTreeMap::from([("EXAMPLE_SETTING".to_string(), "example".to_string())]);
        let output = capture(&plan, dir.path(), 60, &cmd_env(&dir)).unwrap();
        assert_eq!(output.trim_end(), "example");
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_a_command_line_with_quotes_arrives_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let spaced = dir.path().join("Example Tools");
        fs::create_dir(&spaced).unwrap();
        let script = spaced.join("example-status.cmd");
        fs::write(&script, "@echo off\r\necho %~1\r\n").unwrap();
        // Both the program and its argument hold a space, so both are in
        // quotes, the way a user writes a status line command.
        let command = format!("\"{}\" \"Example Model\"", script.display());
        let system = std::env::var("SystemRoot").unwrap();
        let path = format!("{system}\\System32");
        let env = env_of(&[("PATH", path.as_str())]);
        let limit = Duration::from_secs(30);
        let running = start_shell_briefly(&command, "", dir.path(), &env).unwrap();
        let printed = running.finish(limit, &env).unwrap();
        assert_eq!(printed.trim_end(), "Example Model");
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_the_exit_code_of_a_cmd_file_is_returned() {
        let (dir, plan) = cmd_stage("exit /b 7");
        let code = run_to_end(&plan, dir.path(), 60, &cmd_env(&dir)).unwrap();
        assert_eq!(code, 7);
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_a_program_without_a_runnable_file_is_a_client_error() {
        let (dir, _) = cmd_stage("exit /b 0");
        let plan = plan_for("example-other-tool");
        let message = client_error(run_to_end(&plan, dir.path(), 60, &cmd_env(&dir)));
        assert_eq!(message, "example-other-tool is not on PATH");
    }
}
