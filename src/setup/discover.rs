//! Finding out what is on this machine, without a network and without asking
//! a client anything but its version.
//!
//! Every client the program knows is asked through the [`crate::clients::Client`] trait:
//! which names its program may have, which directories of its own exist,
//! whether our hooks are in them and which accounts they say are signed in.
//! Nothing here names a client, so an adapter that implements the trait is
//! found without a change in this module.

use std::path::{Path, PathBuf};

use crate::clients::{ClientKind, ExecPlan};
use crate::dealer::ClientLookup;
use crate::paths::Env;
use crate::process;
use crate::render;

/// Seconds the version of a client may take to print.
pub const VERSION_TIMEOUT_SECS: u64 = 2;

/// The longest version line that is kept, in characters.
const MAX_VERSION_CHARS: usize = 60;

/// Where a machine's files are, and who answers for each client.
pub struct Machine<'a> {
    /// The environment: `PATH` is looked up here, and so are the variables
    /// that name a client's directory.
    pub env: Env<'a>,
    /// The user's home directory.
    pub home: &'a Path,
    /// The adapters.
    pub clients: ClientLookup,
}

/// Everything discovery found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    /// One entry per client the program knows, in the order of
    /// [`ClientKind::ALL`].
    pub clients: Vec<ClientFinding>,
}

/// What was found of one client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientFinding {
    /// Which client.
    pub kind: ClientKind,
    /// The program, when one of its names is on `PATH`.
    pub program: Option<Program>,
    /// Its directories that exist, and the default one when the program is
    /// there and the directory is not yet.
    pub homes: Vec<HomeFinding>,
}

/// A client's program on `PATH`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// The name it was found under.
    pub name: String,
    /// Where `PATH` leads to it.
    pub path: PathBuf,
    /// The first line it printed for its version, if it printed one in time.
    pub version: Option<String>,
}

/// One directory of a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeFinding {
    /// The directory.
    pub dir: PathBuf,
    /// Whether it is the one the client uses when nothing names another.
    pub is_default: bool,
    /// Whether it exists. Only the default directory of a client whose
    /// program is there can be reported without.
    pub exists: bool,
    /// Whether our hooks are installed in it.
    pub hooks: bool,
    /// The accounts its files say are signed in.
    pub accounts: Vec<String>,
}

/// Look for every client the program knows.
pub fn discover(machine: &Machine) -> Discovery {
    let clients = ClientKind::ALL
        .into_iter()
        .map(|kind| client_finding(machine, kind))
        .collect();
    Discovery { clients }
}

/// What is on this machine of one client.
fn client_finding(machine: &Machine, kind: ClientKind) -> ClientFinding {
    let adapter = (machine.clients)(kind);
    let program = adapter.program_names().into_iter().find_map(|name| {
        let path = process::find_program(name, machine.env)?;
        let version = version_of(machine, kind, name);
        Some(Program {
            name: name.to_string(),
            path,
            version,
        })
    });
    let default = adapter.default_home(machine.home);
    let mut homes: Vec<HomeFinding> = adapter
        .discover_homes(machine.home, machine.env)
        .into_iter()
        .map(|dir| home_finding(machine, kind, dir, &default, true))
        .collect();
    // A client that is installed has its default directory, even when only a
    // sibling of it exists so far.
    if program.is_some() && !homes.iter().any(|home| home.dir == default) {
        homes.insert(
            0,
            home_finding(machine, kind, default.clone(), &default, false),
        );
    }
    ClientFinding {
        kind,
        program,
        homes,
    }
}

/// What is known of one directory of a client.
fn home_finding(
    machine: &Machine,
    kind: ClientKind,
    dir: PathBuf,
    default: &Path,
    exists: bool,
) -> HomeFinding {
    let adapter = (machine.clients)(kind);
    HomeFinding {
        is_default: dir == default,
        hooks: adapter.hooks_installed(&dir),
        accounts: adapter.accounts(&dir),
        exists,
        dir,
    }
}

/// The version a program prints for the arguments its adapter names: the
/// first line, made printable and cut short. `None` when it prints nothing,
/// fails or takes longer than [`VERSION_TIMEOUT_SECS`].
fn version_of(machine: &Machine, kind: ClientKind, name: &str) -> Option<String> {
    let adapter = (machine.clients)(kind);
    let plan = ExecPlan {
        program: name.to_string(),
        args: adapter
            .version_args()
            .iter()
            .map(ToString::to_string)
            .collect(),
        ..ExecPlan::default()
    };
    let output = process::capture(&plan, machine.home, VERSION_TIMEOUT_SECS, machine.env).ok()?;
    let line = render::printable(
        output
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())?,
    );
    Some(line.chars().take(MAX_VERSION_CHARS).collect())
}

/// How a directory is written to people: with `~` for the home directory.
pub fn tilde(dir: &Path, home: &Path) -> String {
    match dir.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => {
            let parts: Vec<String> = rest
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            format!("~/{}", parts.join("/"))
        }
        Err(_) => dir.to_string_lossy().into_owned(),
    }
}

/// What discovery found, as lines for people.
pub fn report(found: &Discovery, home: &Path) -> String {
    let mut text = String::from("Found on this machine:\n");
    for client in &found.clients {
        text.push_str(&format!("  {}: {}\n", client.kind, program_line(client)));
        for home_dir in &client.homes {
            text.push_str(&format!("    {}\n", home_line(home_dir, home)));
        }
    }
    text
}

/// The line about a client's program.
fn program_line(client: &ClientFinding) -> String {
    match &client.program {
        None => "its program is not on PATH".to_string(),
        Some(program) => {
            let version = program.version.as_deref().unwrap_or("version unknown");
            format!(
                "{} at {} ({version})",
                program.name,
                render::printable(&program.path.to_string_lossy())
            )
        }
    }
}

/// The line about one directory of a client.
fn home_line(finding: &HomeFinding, home: &Path) -> String {
    let dir = render::printable(&tilde(&finding.dir, home));
    let mut facts: Vec<String> = Vec::new();
    if !finding.exists {
        facts.push("not created yet".to_string());
    }
    if finding.is_default {
        facts.push("default".to_string());
    }
    facts.push(if finding.hooks {
        "hooks installed".to_string()
    } else {
        "no hooks yet".to_string()
    });
    if !finding.accounts.is_empty() {
        facts.push(format!("signed in as {}", finding.accounts.join(", ")));
    }
    format!("{dir}: {}", facts.join("; "))
}
