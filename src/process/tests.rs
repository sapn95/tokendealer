use std::collections::BTreeMap;
use std::fs;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::process::Command;
#[cfg(unix)]
use std::thread;

use super::ending::*;
use super::environment::*;
use super::lookup::*;
use super::shell::*;
use super::spawn::*;
use super::*;

mod ansi;
mod capture;
mod ending;
mod environment;
#[cfg(unix)]
mod groups;
mod lookup;
mod shell;
#[cfg(unix)]
mod spawn;
#[cfg(unix)]
mod timeouts;
#[cfg(windows)]
mod windows;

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
    locate(name, path, pathext, true, runnable).map(|found| found.to_string_lossy().into_owned())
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

#[cfg(unix)]
/// Whether this machine has a program that asks a process to end. A
/// test of that request has nothing to say on one without, and says so
/// instead of failing: a system without procps is no fault of the code.
fn can_ask_to_end() -> bool {
    let found = end_request(4242, Reach::Program, &env_of(&[]), false, &is_runnable);
    let found = found.is_some();
    if !found {
        eprintln!("skipped: none of {KILL_PROGRAMS:?} is on this machine");
    }
    found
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

#[test]
fn a_program_that_cannot_be_waited_for_is_named_with_the_kind_of_the_error_only() {
    let error = io::Error::new(io::ErrorKind::TimedOut, "secret detail of the system");
    let message = client_error::<()>(Err(lost("example-tool")(error)));
    assert_eq!(message, "example-tool could not be waited for: timed out");
}
