//! An invented machine for the tests of this module and of [`crate::exec`]:
//! stand-ins for the clients, and a home and a state directory in a tempdir.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::{DEPTH_ENV, World};
use crate::clients::{
    self, Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput, RunMode,
    SourceCtx,
};
use crate::config::{Config, Pot};
use crate::error::{Error, Result};
use crate::paths::{self, Dirs, Env};
use crate::quota::{Reading, Window};
use crate::store::Store;
use crate::time::Unix;

/// The instant the tests call "now"; any value far from zero will do.
pub(crate) const NOW: Unix = 1_800_000_000;

/// How the program is named in the commands it shows.
pub(crate) const PROGRAM: &str = "tokendealer";

/// The variable that moves the directory of the stand-in for Claude Code.
pub(crate) const CLAUDE_DIR_ENV: &str = "EXAMPLE_CLAUDE_DIR";

/// The variable that names a session of the stand-in for Claude Code.
pub(crate) const CLAUDE_SESSION_ENV: &str = "EXAMPLE_CLAUDE_SESSION";

/// An account variable of the stand-in for Claude Code.
pub(crate) const CLAUDE_ACCOUNT_ENV: &str = "EXAMPLE_CLAUDE_ACCOUNT";

/// The variable that names a session of the stand-in for Kiro.
pub(crate) const KIRO_SESSION_ENV: &str = "EXAMPLE_KIRO_SESSION";

/// The account variable of the stand-in for Kiro.
pub(crate) const KIRO_ACCOUNT_ENV: &str = "EXAMPLE_KIRO_ACCOUNT";

/// What the stand-in for Claude Code hands to the programs it starts,
/// besides its session id.
pub(crate) const CLAUDE_EXTRA_ENV: &str = "EXAMPLE_CLAUDE_CHANNEL";

/// The variable of the stand-in for Copilot that lifts the limits of a
/// mode.
pub(crate) const COPILOT_ALLOW_ENV: &str = "EXAMPLE_COPILOT_ALLOW";

/// The account variable of the stand-in for Copilot.
pub(crate) const COPILOT_ACCOUNT_ENV: &str = "EXAMPLE_COPILOT_ACCOUNT";

/// A variable every stand-in sets in the plans it makes.
pub(crate) const ADAPTER_ENV: &str = "EXAMPLE_SET_BY";

/// A variable every stand-in removes in the plans it makes.
pub(crate) const ADAPTER_REMOVES: &str = "EXAMPLE_REMOVED_BY_ADAPTER";

/// Where the stand-in for Claude Code keeps its files, below the home
/// directory, unless [`CLAUDE_DIR_ENV`] or a pot says otherwise.
const CLAUDE_DIR: &str = ".example-claude";

/// The directory below the home directory in which a test tells the
/// stand-ins what usage to report.
const USAGE_DIR: &str = "example-usage";

/// What a usage file holds when the stand-in is to fail.
const BROKEN: &str = "broken";

/// Two profiles as a user would write them, the stricter one first.
pub(crate) const PROFILES: &str = r#"
[[profile]]
name = "work"
remotes = ["git.example.com/*"]
paths = ["~/work/*"]

[[profile]]
name = "private"
paths = ["~/src/*"]
"#;

/// A client whose answers are fixed, so that a test decides what a
/// client is like.
pub(crate) struct Fake {
    /// The client it stands in for.
    kind: ClientKind,
    /// Its program.
    program: &'static str,
    /// Its account variables.
    accounts: &'static [&'static str],
    /// The variable that names its sessions, if it has one.
    session: Option<&'static str>,
    /// The variable that moves its directory, if it has one.
    dir_env: Option<&'static str>,
    /// Whether it has a command that prints usage.
    usage_command: bool,
    /// Whether its hooks can refuse a prompt.
    refuses_prompts: bool,
    /// Whether its hooks can refuse a tool call.
    refuses_tools: bool,
    /// Whether its hooks can put a tool call to the user.
    asks_tools: bool,
    /// Whether what a hook says on session start reaches its assistant.
    context_on_start: bool,
}

/// Stands in for Claude Code: a session variable, and a directory
/// variable that decides which pot a session draws from.
static CLAUDE: Fake = Fake {
    kind: ClientKind::ClaudeCode,
    program: "example-claude",
    accounts: &[CLAUDE_ACCOUNT_ENV, CLAUDE_DIR_ENV],
    session: Some(CLAUDE_SESSION_ENV),
    dir_env: Some(CLAUDE_DIR_ENV),
    usage_command: false,
    refuses_prompts: true,
    refuses_tools: true,
    asks_tools: true,
    context_on_start: true,
};

/// Stands in for Kiro: a session variable and one directory for all.
/// Its hooks cannot refuse a prompt.
static KIRO: Fake = Fake {
    kind: ClientKind::Kiro,
    program: "example-kiro",
    accounts: &[KIRO_ACCOUNT_ENV],
    session: Some(KIRO_SESSION_ENV),
    dir_env: None,
    usage_command: false,
    refuses_prompts: false,
    refuses_tools: true,
    asks_tools: false,
    context_on_start: true,
};

/// Stands in for Copilot: no session variable, and a usage command. Its
/// hooks cannot refuse a prompt, and what they say on session start
/// reaches nobody.
static COPILOT: Fake = Fake {
    kind: ClientKind::Copilot,
    program: "example-copilot",
    accounts: &[COPILOT_ACCOUNT_ENV],
    session: None,
    dir_env: None,
    usage_command: true,
    refuses_prompts: false,
    refuses_tools: true,
    asks_tools: false,
    context_on_start: false,
};

/// Stands in for a Claude Code whose hooks cannot refuse a tool call.
static CLAUDE_WITHOUT_TOOL_REFUSAL: Fake = Fake {
    refuses_tools: false,
    ..CLAUDE
};

/// The stand-ins for clients that cannot refuse a tool call, which no real
/// client is yet; what a test puts into [`World::clients`] to see what a hook
/// does then.
pub(crate) fn fakes_that_cannot_refuse_tools(kind: ClientKind) -> &'static dyn Client {
    match kind {
        ClientKind::ClaudeCode => &CLAUDE_WITHOUT_TOOL_REFUSAL,
        other => fakes(other),
    }
}

/// The stand-in for a client; what a test puts into [`World::clients`].
pub(crate) fn fakes(kind: ClientKind) -> &'static dyn Client {
    match kind {
        ClientKind::ClaudeCode => &CLAUDE,
        ClientKind::Kiro => &KIRO,
        ClientKind::Copilot => &COPILOT,
    }
}

impl Client for Fake {
    fn client_dirs(&self, _config: &Config, _home: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    fn kind(&self) -> ClientKind {
        self.kind
    }

    fn program(&self) -> &'static str {
        self.program
    }

    fn account_env(&self) -> &'static [&'static str] {
        self.accounts
    }

    /// The names of the real clients' shell tools.
    fn shell_tools(&self) -> &'static [&'static str] {
        match self.kind {
            ClientKind::ClaudeCode => &["Bash", "PowerShell"],
            ClientKind::Kiro => &["execute_bash", "shell"],
            ClientKind::Copilot => &["bash", "powershell"],
        }
    }

    fn session_env(&self) -> Option<&'static str> {
        self.session
    }

    /// Only the stand-in for Claude Code hands more than its id to the
    /// programs it starts, as the real one does.
    fn session_extras(&self) -> &'static [&'static str] {
        if self.kind == ClientKind::ClaudeCode {
            &[CLAUDE_EXTRA_ENV]
        } else {
            &[]
        }
    }

    /// Only the stand-in for Copilot has a variable that lifts a mode.
    fn mode_env(&self) -> &'static [&'static str] {
        if self.kind == ClientKind::Copilot {
            &[COPILOT_ALLOW_ENV]
        } else {
            &[]
        }
    }

    /// The directory variable the stand-in was given, if any.
    fn dir_env(&self) -> Option<&'static str> {
        self.dir_env
    }

    /// True without a directory variable; with one, when it names the
    /// pot's directory.
    fn owns_session(&self, pot: &Pot, env: Env, home: &Path) -> bool {
        let Some(variable) = self.dir_env() else {
            return true;
        };
        let session_dir = env(variable).map_or_else(|| home.join(CLAUDE_DIR), PathBuf::from);
        let pot_dir = clients::pot_home(pot, CLAUDE_DIR, home);
        paths::normalize(&session_dir) == paths::normalize(&pot_dir)
    }

    /// No test hands a payload to a stand-in.
    fn parse_event(&self, _event_arg: Option<&str>, _payload: &str) -> Result<Event> {
        Err(Error::Client("a stand-in reads no payload".to_string()))
    }

    /// A tool call always, and a prompt where the stand-in is one that
    /// refuses prompts.
    fn can_block(&self, kind: EventKind) -> bool {
        match kind {
            EventKind::PreToolUse => self.refuses_tools,
            EventKind::PromptSubmit => self.refuses_prompts,
            _ => false,
        }
    }

    /// A tool call where the stand-in is one that asks.
    fn can_ask(&self, kind: EventKind) -> bool {
        kind == EventKind::PreToolUse && self.asks_tools
    }

    /// A prompt always, and a session start where the stand-in is one
    /// that hands it on.
    fn takes_context(&self, kind: EventKind) -> bool {
        match kind {
            EventKind::PromptSubmit => true,
            EventKind::SessionStart => self.context_on_start,
            _ => false,
        }
    }

    fn render(&self, _event: &Event, _decision: &Decision) -> HookOutput {
        HookOutput::default()
    }

    /// The reading a test left in [`USAGE_DIR`] for the pot, if any. Each
    /// call leaves a mark there that says how many bytes it was allowed.
    fn read_usage(&self, pot: &Pot, ctx: &SourceCtx) -> Result<Option<Reading>> {
        let dir = ctx.home.join(USAGE_DIR);
        fs::create_dir_all(&dir).map_err(|source| Error::io(&dir, source))?;
        let mark = dir.join(format!("{}.asked", pot.id));
        fs::write(&mark, format!("{:?}", ctx.max_bytes))
            .map_err(|source| Error::io(&mark, source))?;
        match fs::read_to_string(dir.join(format!("{}.json", pot.id))) {
            Ok(text) if text == BROKEN => Err(Error::Client("example failure".to_string())),
            Ok(text) => Ok(serde_json::from_str(&text).ok()),
            Err(_) => Ok(None),
        }
    }

    fn usage_command(&self, _pot: &Pot, _home: &Path) -> Option<ExecPlan> {
        self.usage_command.then(|| ExecPlan {
            program: self.program.to_string(),
            args: vec!["usage".to_string()],
            ..ExecPlan::default()
        })
    }

    fn absorb_usage(&self, _pot: &Pot, _output: &str, _ctx: &SourceCtx) -> Result<Option<Reading>> {
        Ok(None)
    }

    /// A plan that shows what it was given: the mode and the pot's
    /// arguments as arguments, the prompt on standard input. It sets
    /// [`ADAPTER_ENV`], and [`DEPTH_ENV`] to a value of its own, and
    /// removes [`ADAPTER_REMOVES`].
    fn exec_plan(&self, pot: &Pot, mode: RunMode, prompt: &str, home: &Path) -> ExecPlan {
        let mut args = vec![format!("--mode={mode:?}")];
        args.extend(clients::pot_args(pot, home));
        let env = [(ADAPTER_ENV, "adapter"), (DEPTH_ENV, "9")];
        ExecPlan {
            program: self.program.to_string(),
            args,
            stdin: Some(prompt.to_string()),
            env: env
                .into_iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            env_remove: vec![ADAPTER_REMOVES.to_string()],
            env_keep: Vec::new(),
        }
    }

    fn install_plan(
        &self,
        _config: &Config,
        _exe: &Path,
        _home: &Path,
        _remove: bool,
    ) -> Result<Vec<FilePlan>> {
        Ok(Vec::new())
    }
}

/// A machine with a home directory, a state directory, an environment
/// and a clock, all of them the test's own.
pub(crate) struct Machine {
    /// The configuration, parsed from text as a user would write it.
    pub(crate) config: Config,
    /// Where things are; everything lies in the tempdir.
    pub(crate) dirs: Dirs,
    /// The state directory.
    pub(crate) store: Store,
    /// The environment a hook or a command would see.
    pub(crate) env: BTreeMap<String, String>,
    /// How many bytes of client logs may be read.
    pub(crate) max_bytes: Option<u64>,
    /// The current time.
    pub(crate) now: Unix,
    /// What the word `tokendealer` on the machine's `PATH` is: the program
    /// itself, or only a copy of it where no link could be made.
    pub(crate) program_on_path: Made,
    /// Keeps the tempdir until the machine is dropped.
    _tempdir: TempDir,
}

impl Machine {
    /// A machine whose configuration has these lines under `[settings]`,
    /// the [`PROFILES`], and these pots.
    pub(crate) fn new(settings: &str, pots: &str) -> Self {
        let text = format!("version = 1\n[settings]\n{settings}\n{PROFILES}\n{pots}");
        let tempdir = tempfile::tempdir().unwrap();
        let home = tempdir.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let dirs = Dirs {
            home,
            config_file: tempdir.path().join("config.toml"),
            state_dir: tempdir.path().join("state"),
        };
        let mut env = BTreeMap::new();
        // The word `tokendealer` leads to the program under test, as it does
        // on a machine that has installed it.
        let own = tempdir.path().join("own-bin");
        fs::create_dir_all(&own).unwrap();
        let made = link_to_this_program(&own.join(PROGRAM_FILE));
        env.insert("PATH".to_string(), own.to_string_lossy().into_owned());
        Self {
            config: Config::parse(&text).unwrap(),
            store: Store::open(&dirs.state_dir).unwrap(),
            dirs,
            env,
            max_bytes: None,
            now: NOW,
            program_on_path: made,
            _tempdir: tempdir,
        }
    }

    /// Whether the word `tokendealer` on the machine's `PATH` is only a copy
    /// of the program, because no link could be made. A test that needs `PATH`
    /// to lead to this very file returns at once when this is so, and the
    /// reason is printed.
    pub(crate) fn lacks_the_program_on_path(&self) -> bool {
        let lacks = !self.program_on_path.is_the_program();
        if lacks {
            eprintln!("skipped: only a copy of the program could be put on PATH, not a link");
        }
        lacks
    }

    /// Set a variable in the machine's environment.
    pub(crate) fn set(&mut self, name: &str, value: &str) {
        self.env.insert(name.to_string(), value.to_string());
    }

    /// Put the program of every stand-in on the machine's `PATH`: an
    /// empty file that a lookup takes for a program and nobody starts.
    pub(crate) fn install_clients(&mut self) {
        let bin = self.dir("bin");
        for kind in ClientKind::ALL {
            let name = fakes(kind).program();
            // Windows starts no file without an extension.
            let extension = if cfg!(windows) { ".exe" } else { "" };
            let file = bin.join(format!("{name}{extension}"));
            fs::write(&file, "").unwrap();
            make_runnable(&file);
        }
        let own = self.env.get("PATH").cloned().unwrap_or_default();
        let both = std::env::join_paths([bin.as_path(), Path::new(&own)]).unwrap();
        self.set("PATH", &both.to_string_lossy());
    }

    /// A directory below the home directory, created if need be.
    pub(crate) fn dir(&self, below_home: &str) -> PathBuf {
        let dir = self.dirs.home.join(below_home);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Run `act` in the world of this machine.
    pub(crate) fn with<R>(&self, act: impl FnOnce(&World) -> R) -> R {
        let env = |name: &str| self.env.get(name).cloned();
        let world = World {
            config: &self.config,
            store: &self.store,
            dirs: &self.dirs,
            env: &env,
            clients: fakes,
            program: PROGRAM,
            max_bytes: self.max_bytes,
            now: self.now,
        };
        act(&world)
    }

    /// Let the stand-in report this reading when it is asked for the
    /// usage of this pot.
    pub(crate) fn client_says(&self, pot_id: &str, reading: &Reading) {
        let text = serde_json::to_string(reading).unwrap();
        self.write_usage(pot_id, &text);
    }

    /// Let the stand-in fail when it is asked for the usage of this pot.
    pub(crate) fn client_fails(&self, pot_id: &str) {
        self.write_usage(pot_id, BROKEN);
    }

    /// What the stand-in was allowed to read when it was last asked for
    /// the usage of this pot; `None` when it was never asked.
    pub(crate) fn asked(&self, pot_id: &str) -> Option<String> {
        let mark = self
            .dirs
            .home
            .join(USAGE_DIR)
            .join(format!("{pot_id}.asked"));
        fs::read_to_string(mark).ok()
    }

    /// Put `text` where the stand-in looks for the usage of a pot.
    fn write_usage(&self, pot_id: &str, text: &str) {
        let dir = self.dir(USAGE_DIR);
        fs::write(dir.join(format!("{pot_id}.json")), text).unwrap();
    }
}

/// The file name a lookup of the bare word `tokendealer` finds.
const PROGRAM_FILE: &str = if cfg!(windows) {
    "tokendealer.exe"
} else {
    "tokendealer"
};

/// How a file that stands for the program under test was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Made {
    /// A symbolic link to the program.
    Symlink,
    /// A hard link: the same file under a second name.
    HardLink,
    /// A copy: another file with the same bytes.
    Copy,
}

impl Made {
    /// Whether the file is the program itself, which is what the check that
    /// `PATH` leads to this program looks for. A copy is another file.
    pub(crate) fn is_the_program(self) -> bool {
        self != Made::Copy
    }
}

/// A function that makes `link` lead to `target`.
pub(crate) type Linker = fn(&Path, &Path) -> std::io::Result<()>;

/// Make `link` lead to the executable this test process runs from. A
/// symbolic link is tried first. Windows makes one only with Developer Mode
/// or the privilege for it, so a hard link follows, which needs the same
/// volume, and a copy comes last. The answer says which it was, for a test
/// that needs the same file to skip itself when it was a copy.
pub(crate) fn link_to_this_program(link: &Path) -> Made {
    let exe = std::env::current_exe().unwrap();
    #[cfg(unix)]
    let symlink: Linker = |target, link| std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let symlink: Linker = |target, link| std::os::windows::fs::symlink_file(target, link);
    link_with(
        &exe,
        link,
        [symlink, |target, link| fs::hard_link(target, link)],
    )
}

/// [`link_to_this_program`] with the two ways of linking handed in, so that a
/// test can make the first ones fail.
pub(crate) fn link_with(target: &Path, link: &Path, linkers: [Linker; 2]) -> Made {
    let [symlink, hard_link] = linkers;
    if symlink(target, link).is_ok() {
        return Made::Symlink;
    }
    if hard_link(target, link).is_ok() {
        return Made::HardLink;
    }
    fs::copy(target, link).unwrap();
    Made::Copy
}

/// Give a file the execute bits a lookup on `PATH` asks for.
#[cfg(unix)]
fn make_runnable(file: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Give a file what a lookup on `PATH` asks for. Without execute bits
/// that is nothing.
#[cfg(not(unix))]
fn make_runnable(_file: &Path) {}

/// A window that has used `used` and resets `resets_in` seconds after
/// [`NOW`].
pub(crate) fn window(name: &str, used: f64, resets_in: i64) -> Window {
    Window {
        name: name.to_string(),
        used,
        resets_at: Some(NOW + resets_in),
        length_secs: None,
        detail: None,
    }
}

/// A reading for `pot_id` with these windows, taken `age` seconds before
/// [`NOW`].
pub(crate) fn reading(pot_id: &str, age: i64, windows: Vec<Window>) -> Reading {
    Reading {
        pot: pot_id.to_string(),
        observed_at: NOW - age,
        source: "example-logs".to_string(),
        estimate: false,
        windows,
        note: None,
    }
}
