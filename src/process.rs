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
mod tests;
