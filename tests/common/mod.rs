//! An invented machine for the end-to-end tests.
//!
//! Every test gets a tempdir with a home directory, a state directory, a
//! configuration file and a directory of stand-in clients, and starts the
//! built binary with an environment that names nothing else. Nothing of the
//! real user is read or written: not the configuration, not a client's
//! directory, and no real client is ever on the `PATH` a test hands out.

// Each test file uses its own part of this module.
#![allow(dead_code)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

/// Two profiles as a user would write them, the stricter one first.
pub const PROFILES: &str = r#"
[[profile]]
name = "work"
remotes = ["git.example.com/*"]
paths = ["~/work/*"]

[[profile]]
name = "private"
paths = ["~/src/*"]
"#;

/// A pot of each client: Kiro for work, Claude Code for private, and Copilot
/// for work with the proof of its account that two profiles ask for.
pub const POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]

[[pot]]
id = "copilot-work"
client = "copilot"
profiles = ["work"]
require = [{ file = "~/.copilot/config.json", contains = "example-user" }]
"#;

/// A word no fixture holds but a prompt. Finding it anywhere after a hook
/// ran means that the text of a prompt was kept.
pub const MARKER: &str = "Zebrafinch";

/// The session id the hook payloads carry.
pub const SESSION: &str = "0a1b2c3d-0000-4000-8000-000000000001";

/// A path in the one spelling the binary prints for it: what the library's
/// own [`tokendealer::paths::resolve_dir`] makes of it, on every system.
/// A test that spelled a path its own way would compare the temp directory
/// as the system hands it out (through a link on macOS, as a short `8.3`
/// name on a Windows runner) with the directory the binary resolved.
pub fn resolved(path: &Path) -> PathBuf {
    // The base is only joined onto a relative path, and none is given here.
    tokendealer::paths::resolve_dir(path, path)
}

/// The built binary, in the spelling it is started under and so finds
/// itself under: the tests compare whole lines that name the program by its
/// path.
pub fn binary() -> PathBuf {
    resolved(Path::new(env!("CARGO_BIN_EXE_tokendealer")))
}

/// How the binary names itself in a command while `PATH` does not find it:
/// its path as the one word the library writes for the shell of the
/// platform.
pub fn program() -> String {
    tokendealer::install::shown_word(&binary().to_string_lossy(), cfg!(windows))
}

/// How a text of the hook tells the assistant to call this program: the word
/// of [`program`] when the command grammar lets that stand as a first word,
/// else the bare name that `PATH` finds. On Windows that is always the bare
/// name, because a path there holds backslashes.
pub fn command_word() -> String {
    let word = program();
    match tokendealer::commandline::plain_words(&word) {
        Ok(words) if words.len() == 1 => word,
        _ => "tokendealer".to_string(),
    }
}

/// What a text of the hook adds when no plain word names this program: the
/// note that `tokendealer` has to be on `PATH`. Nothing where there is one,
/// as on Linux and macOS, where the path of the binary is plain.
pub fn path_note() -> &'static str {
    match tokendealer::commandline::plain_words(&program()) {
        Ok(words) if words.len() == 1 => "",
        _ => tokendealer::dealer::NOT_ON_PATH,
    }
}

/// How a file that stands for the binary on `PATH` was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    /// A symbolic link to the binary.
    Symlink,
    /// A hard link: the same file under a second name.
    HardLink,
    /// A copy: another file with the same bytes.
    Copy,
}

impl Made {
    /// Whether the file is the binary itself, which is what the check that
    /// `PATH` leads to this program looks for.
    pub fn is_the_binary(self) -> bool {
        self != Made::Copy
    }
}

/// The clients, as the tests speak to their hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    /// Claude Code.
    Claude,
    /// Kiro.
    Kiro,
    /// GitHub Copilot CLI.
    Copilot,
}

/// The hook events the tests fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A session begins.
    Start,
    /// The user sends a prompt.
    Prompt,
    /// The assistant is about to use a tool.
    Tool,
}

impl Client {
    /// Every client.
    pub const ALL: [Client; 3] = [Client::Claude, Client::Kiro, Client::Copilot];

    /// The name on the command line and in the configuration.
    pub fn name(self) -> &'static str {
        match self {
            Client::Claude => "claude-code",
            Client::Kiro => "kiro",
            Client::Copilot => "copilot",
        }
    }

    /// The name the client gives its shell tool in a tool-call hook.
    pub fn shell_tool(self) -> &'static str {
        match self {
            Client::Claude => "Bash",
            Client::Kiro => "execute_bash",
            Client::Copilot => "bash",
        }
    }

    /// The client's own name for an event.
    fn event_name(self, event: Event) -> &'static str {
        match (self, event) {
            (Client::Copilot, Event::Start) => "sessionStart",
            (Client::Copilot, Event::Prompt) => "userPromptSubmitted",
            (Client::Copilot, Event::Tool) => "preToolUse",
            (_, Event::Start) => "SessionStart",
            (_, Event::Prompt) => "UserPromptSubmit",
            (_, Event::Tool) => "PreToolUse",
        }
    }

    /// The arguments its hook file calls the binary with for an event.
    /// Copilot's payload does not name the event, so its command line does.
    pub fn hook_args(self, event: Event) -> Vec<String> {
        let mut args = vec!["hook".to_string(), self.name().to_string()];
        if self == Client::Copilot {
            args.push(self.event_name(event).to_string());
        }
        args
    }

    /// The payload it hands its hook for an event in `cwd`, in the shape its
    /// adapter documents. `text` is what the user typed or what a tool is
    /// asked to do; it stands in every member that carries such text.
    pub fn payload(self, event: Event, cwd: &Path, text: &str) -> String {
        let cwd = cwd.to_string_lossy();
        let mut payload = match self {
            Client::Copilot => json!({
                "sessionId": SESSION,
                "timestamp": 1_795_821_794_452_u64,
                "cwd": cwd,
            }),
            Client::Claude | Client::Kiro => json!({
                "session_id": SESSION,
                "hook_event_name": self.event_name(event),
                "cwd": cwd,
            }),
        };
        let members = payload.as_object_mut().unwrap();
        for (name, value) in self.text_members(event, text) {
            members.insert(name.to_string(), value);
        }
        payload.to_string()
    }

    /// The members of a payload that carry text of the user or of a tool.
    fn text_members(self, event: Event, text: &str) -> Vec<(&'static str, Value)> {
        let input = json!({ "command": text });
        match (self, event) {
            (Client::Copilot, Event::Start) => vec![("initialPrompt", json!(text))],
            (Client::Copilot, Event::Tool) => {
                vec![("toolName", json!(self.shell_tool())), ("toolArgs", input)]
            }
            (_, Event::Tool) => vec![
                ("tool_name", json!(self.shell_tool())),
                ("tool_input", input),
            ],
            (_, Event::Start) => Vec::new(),
            (_, Event::Prompt) => vec![("prompt", json!(text))],
        }
    }
}

/// What a run of the binary left behind.
#[derive(Debug)]
pub struct Ran {
    /// Its standard output.
    pub out: String,
    /// Its standard error.
    pub err: String,
    /// Its exit code.
    pub code: i32,
}

impl Ran {
    /// Standard output as JSON.
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap_or_else(|_| panic!("not JSON: {:?}", self.out))
    }
}

/// One start of the binary, put together piece by piece.
pub struct Call<'a> {
    /// The machine it runs on.
    bench: &'a Bench,
    /// Its arguments.
    args: Vec<OsString>,
    /// What it reads on standard input; nothing when `None`.
    input: Option<Vec<u8>>,
    /// Variables on top of those every call gets.
    env: Vec<(String, String)>,
    /// The directory it is started in.
    dir: PathBuf,
}

impl Call<'_> {
    /// Give it this text on standard input.
    pub fn input(mut self, text: impl AsRef<[u8]>) -> Self {
        self.input = Some(text.as_ref().to_vec());
        self
    }

    /// Set one more variable in its environment.
    pub fn env(mut self, name: &str, value: &str) -> Self {
        self.env.push((name.to_string(), value.to_string()));
        self
    }

    /// Start it in this directory.
    pub fn dir(mut self, dir: &Path) -> Self {
        self.dir = dir.to_path_buf();
        self
    }

    /// Start the binary and return it running, with its standard input
    /// still open and nothing written to it.
    pub fn spawn(self) -> Child {
        let mut command = Command::new(binary());
        command
            .args(&self.args)
            .current_dir(&self.dir)
            .env_clear()
            .envs(self.bench.base_env())
            // A coverage run tells the binary where to write its profile. Left
            // out, the profile lands in the bench's home and the tests that
            // count the files there see one too many.
            .envs(profile_env())
            .envs(self.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.spawn().unwrap()
    }

    /// Start the binary, hand it its input and wait for it.
    pub fn run(mut self) -> Ran {
        let input = self.input.take().unwrap_or_default();
        let mut child = self.spawn();
        let mut stdin = child.stdin.take().unwrap();
        // A command that ends without reading closes the pipe; that is its
        // business and no fault of the test.
        let _ = stdin.write_all(&input);
        drop(stdin);
        ran(child)
    }
}

/// The variables a coverage run needs the binary to see. The profile pattern
/// is made absolute, since the binary starts in another directory, and a `%t`
/// in it needs the `TMPDIR` that `env_clear` took away.
fn profile_env() -> Vec<(&'static str, OsString)> {
    let Some(pattern) = std::env::var_os("LLVM_PROFILE_FILE") else {
        return Vec::new();
    };
    let mut env = Vec::new();
    if pattern.to_string_lossy().contains("%t")
        && let Some(tmp) = std::env::var_os("TMPDIR")
    {
        env.push(("TMPDIR", tmp));
    }
    let path = PathBuf::from(&pattern);
    let pattern = match std::env::current_dir() {
        Ok(cwd) if path.is_relative() => cwd.join(path).into_os_string(),
        _ => pattern,
    };
    env.push(("LLVM_PROFILE_FILE", pattern));
    env
}

/// Wait for a started binary and collect what it left behind.
fn ran(child: Child) -> Ran {
    let output = child.wait_with_output().unwrap();
    Ran {
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output
            .status
            .code()
            .expect("the binary was ended by a signal"),
    }
}

/// Wait for a started binary to end by itself, its standard input staying
/// open all the while. One that is still running after `patience` is killed
/// and fails the test: without that bound, a hook that hangs would hang the
/// test run instead of failing it.
pub fn ends_within(mut child: Child, patience: Duration) -> Ran {
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > patience {
            child.kill().unwrap();
            panic!("the binary was still running after {patience:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    ran(child)
}

/// The machine of one test.
pub struct Bench {
    /// Keeps the tempdir until the test is over.
    _tempdir: TempDir,
    /// The tempdir as [`resolved`] spells it, which is how the binary
    /// prints a directory below it.
    root: PathBuf,
}

impl Bench {
    /// A machine without a configuration file.
    pub fn bare() -> Self {
        let tempdir = tempfile::tempdir().unwrap();
        let root = resolved(tempdir.path());
        for dir in ["home", "bin", "notes"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        Self {
            _tempdir: tempdir,
            root,
        }
    }

    /// A machine whose configuration has these lines under `[settings]`, the
    /// [`PROFILES`], and these pots.
    pub fn new(settings: &str, pots: &str) -> Self {
        let bench = Self::bare();
        bench.write_config(&format!(
            "version = 1\n[settings]\n{settings}\n{PROFILES}\n{pots}"
        ));
        bench
    }

    /// A machine with default settings and the [`POTS`].
    pub fn standard() -> Self {
        Self::new("", POTS)
    }

    /// The home directory.
    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// The state directory. It does not exist until the binary creates it.
    pub fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    /// The configuration file.
    pub fn config_file(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    /// The directory of the stand-in clients, which is on `PATH`.
    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }

    /// The directory the stand-in clients write down what they were given.
    pub fn notes(&self) -> PathBuf {
        self.root.join("notes")
    }

    /// A directory below the home directory, created if need be.
    pub fn dir(&self, below_home: &str) -> PathBuf {
        let dir = self.home().join(below_home);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Put `text` in place of the configuration file.
    pub fn write_config(&self, text: &str) {
        fs::write(self.config_file(), text).unwrap();
    }

    /// The variables every call gets: where the home directory, the
    /// configuration and the state are, and a `PATH` of the stand-ins and
    /// the system's own tools. Nothing of the environment of the test run
    /// comes along.
    fn base_env(&self) -> Vec<(String, OsString)> {
        let mut path = vec![self.bin()];
        if cfg!(unix) {
            path.extend([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
        }
        let home = self.home().into_os_string();
        let mut env = vec![
            ("HOME".to_string(), home.clone()),
            ("USERPROFILE".to_string(), home),
            ("PATH".to_string(), std::env::join_paths(path).unwrap()),
            ("TOKENDEALER_CONFIG".to_string(), self.config_file().into()),
            ("TOKENDEALER_STATE".to_string(), self.state().into()),
        ];
        // Windows starts no process without it.
        if let Some(root) = std::env::var_os("SystemRoot") {
            env.push(("SystemRoot".to_string(), root));
        }
        env
    }

    /// A start of the binary with these arguments, in the home directory and
    /// with nothing on standard input.
    pub fn call<S: AsRef<OsStr>>(&self, args: &[S]) -> Call<'_> {
        Call {
            bench: self,
            args: args.iter().map(|arg| arg.as_ref().to_os_string()).collect(),
            input: None,
            env: Vec::new(),
            dir: self.home(),
        }
    }

    /// Fire a hook of `client` for a session in `cwd` whose prompt or tool
    /// input is `text`.
    pub fn hook(&self, client: Client, event: Event, cwd: &Path, text: &str) -> Ran {
        self.hook_call(client, event, cwd, text).run()
    }

    /// The start of the binary that [`Bench::hook`] runs, for a test that
    /// has something to add to it.
    pub fn hook_call(&self, client: Client, event: Event, cwd: &Path, text: &str) -> Call<'_> {
        self.call(&client.hook_args(event))
            .input(client.payload(event, cwd, text))
            .dir(cwd)
    }

    /// Make `PATH` find this binary under the bare name `tokendealer`, as it
    /// does on a machine that has installed it, and say how: a symbolic link
    /// where the system allows one, else a hard link, else a copy. Windows
    /// makes a symbolic link only with Developer Mode or the privilege for
    /// it. A copy is another file, so a test that needs `PATH` to lead to
    /// this very file has to skip itself when [`Made::Copy`] comes back.
    pub fn put_binary_on_path(&self) -> Made {
        let name = if cfg!(windows) {
            "tokendealer.exe"
        } else {
            "tokendealer"
        };
        let link = self.bin().join(name);
        #[cfg(unix)]
        let symlink = std::os::unix::fs::symlink::<&Path, &Path>;
        #[cfg(windows)]
        let symlink = std::os::windows::fs::symlink_file::<&Path, &Path>;
        if symlink(&binary(), &link).is_ok() {
            return Made::Symlink;
        }
        if fs::hard_link(binary(), &link).is_ok() {
            return Made::HardLink;
        }
        fs::copy(binary(), &link).unwrap();
        Made::Copy
    }

    /// Put a stand-in client on `PATH`: a shell script of this name with
    /// this body.
    #[cfg(unix)]
    pub fn stand_in(&self, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let text = self.root.join(format!("{name}.txt"));
        let script = self.bin().join(name);
        fs::write(&text, format!("#!/bin/sh\n{body}\n")).unwrap();
        // The script is put in place by another process. Were it written
        // from here, a test on another thread could start a child in that
        // moment, the child would hold the open file for an instant, and
        // starting the script would fail as "text file busy".
        let copied = Command::new("/bin/cp").arg(&text).arg(&script).status();
        assert!(copied.unwrap().success());
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Put a client on `PATH` that ends at once, on every system: what a
    /// test needs that only asks whether the client is installed.
    pub fn installed(&self, name: &str) {
        #[cfg(unix)]
        self.stand_in(name, "exit 0");
        #[cfg(windows)]
        fs::write(self.bin().join(format!("{name}.cmd")), "@exit /b 0\r\n").unwrap();
    }

    /// Put a stand-in on `PATH` that writes down its arguments, the names of
    /// its variables and its standard input, prints `answer` and ends with
    /// `exit`.
    #[cfg(unix)]
    pub fn recording_stand_in(&self, name: &str, answer: &str, exit: i32) {
        let notes = self.notes().join(name);
        let notes = notes.to_string_lossy();
        self.stand_in(
            name,
            &format!(
                "printf '%s\\n' \"$@\" > '{notes}.args'\n\
                 env | sed 's/=.*//' | sort > '{notes}.env'\n\
                 cat > '{notes}.stdin'\n\
                 printf '%s\\n' '{answer}'\n\
                 exit {exit}"
            ),
        );
    }

    /// What the stand-in `name` wrote down under `kind` (`args`, `env` or
    /// `stdin`); `None` when it was never started.
    pub fn note(&self, name: &str, kind: &str) -> Option<String> {
        fs::read_to_string(self.notes().join(format!("{name}.{kind}"))).ok()
    }

    /// Every file below the state directory that holds `needle`.
    pub fn state_files_with(&self, needle: &str) -> Vec<PathBuf> {
        files_below(&self.state())
            .into_iter()
            .filter(|file| contains(&fs::read(file).unwrap_or_default(), needle.as_bytes()))
            .collect()
    }
}

/// Every file below `dir`, sorted; none when there is no such directory.
pub fn files_below(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(files_below(&path));
        } else {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// Whether `bytes` hold `needle` anywhere.
fn contains(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|part| part == needle)
}

/// A directory as the binary names it in a line for people, such as the
/// answer to a pin: resolved, with forward slashes.
pub fn dir_text(dir: &Path) -> String {
    tokendealer::paths::normalize(&resolved(dir))
}

/// A directory as a hook writes it into a command or a refusal: the
/// [`dir_text`] as the one word the library makes of it for the shell of the
/// platform.
pub fn dir_word(dir: &Path) -> String {
    tokendealer::install::shown_word(&dir_text(dir), cfg!(windows))
}

/// The lines of a text, for a test that says how many there may be.
pub fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}
