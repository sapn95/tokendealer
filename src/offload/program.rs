//! The client program an offload starts, and the check that it knows every
//! flag the offload relies on.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::clients::ExecPlan;
use crate::error::{Error, Result};
use crate::paths::{self, Env};
use crate::process;
use crate::store::Store;

use super::plan::REQUIRED_FLAGS;

/// The program looked for on `PATH` when the configuration names none.
const PROGRAM: &str = "claude";

/// Where what the probe found is kept.
pub(crate) const PROBE_CACHE: &str = "offload-flags.json";

/// Seconds `--version` and `--help` may take.
const PROBE_TIMEOUT_SECS: u64 = 30;

/// The client as the offload starts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Program {
    /// Its absolute path, links resolved.
    pub(crate) path: PathBuf,
    /// The version it reported.
    pub(crate) version: String,
}

/// What a probe found, by the file it looked at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Probe {
    /// The file.
    path: String,
    /// Its size.
    size: u64,
    /// When it was last changed, in nanoseconds.
    modified: u128,
    /// The version it reported.
    version: String,
}

/// Find the client: `configured` when it is set, else [`PROGRAM`] on `PATH`,
/// in both cases resolved to the file behind any link. A script, a file that
/// starts with `#!`, is refused unless it is the configured one: a launcher
/// could add flags, variables or a directory of its own. Then the version
/// and the help of the file are read once per path, size, time and version,
/// and every flag of [`REQUIRED_FLAGS`] must be in the help.
pub(crate) fn resolve(
    configured: &str,
    home: &Path,
    env: Env,
    store: &Store,
    environment: &dyn Fn(ExecPlan) -> ExecPlan,
) -> Result<Program> {
    let named = !configured.is_empty();
    let found = if named {
        let path = paths::expand_tilde(configured, home);
        process::find_program(&path.to_string_lossy(), env)
    } else {
        process::find_program(PROGRAM, env)
    };
    let found = found.ok_or_else(|| refused("the claude program is not found"))?;
    let path = fs::canonicalize(&found).map_err(|error| Error::io(&found, error))?;
    if !named && is_script(&path) {
        return Err(refused(
            "claude on PATH is a script, such as a launcher; name the program itself with \
             offload.program",
        ));
    }
    let meta = fs::metadata(&path).map_err(|error| Error::io(&path, error))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    let shown = path.to_string_lossy().into_owned();
    let cached: Option<Probe> = store.read(PROBE_CACHE).ok().flatten();
    if let Some(probe) = cached.filter(|probe| {
        probe.path == shown && probe.size == meta.len() && probe.modified == modified
    }) {
        return Ok(Program {
            path,
            version: probe.version,
        });
    }
    let run = |flag: &str| {
        let plan = environment(ExecPlan {
            program: shown.clone(),
            args: vec![flag.to_string()],
            ..ExecPlan::default()
        });
        process::capture(&plan, home, PROBE_TIMEOUT_SECS, env)
    };
    let version = version_of(&run("--version")?)
        .ok_or_else(|| refused("the claude program did not say its version"))?;
    let help = run("--help")?;
    if let Some(flag) = missing_flag(&help) {
        return Err(refused(&format!(
            "claude {version} does not know the flag {flag}, which the offload needs"
        )));
    }
    let probe = Probe {
        path: shown,
        size: meta.len(),
        modified,
        version: version.clone(),
    };
    // A cache that cannot be written only means the next run asks again.
    let _ = store.write(PROBE_CACHE, &probe);
    Ok(Program { path, version })
}

/// A refusal about the program.
fn refused(why: &str) -> Error {
    Error::Policy(format!("offload: {why}"))
}

/// Whether the file starts with `#!`.
pub(crate) fn is_script(path: &Path) -> bool {
    let mut start = [0u8; 2];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut start))
        .is_ok_and(|()| &start == b"#!")
}

/// The version at the start of the first line of `--version`: digits and
/// dots, as in `2.1.358 (Claude Code)`.
pub(crate) fn version_of(output: &str) -> Option<String> {
    let first = output.lines().next()?.trim();
    let version: String = first
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let parts = version.split('.').filter(|part| !part.is_empty()).count();
    (parts >= 2 && version.len() <= 32).then_some(version)
}

/// The first of [`REQUIRED_FLAGS`] that `help` does not name as a word.
pub(crate) fn missing_flag(help: &str) -> Option<&'static str> {
    REQUIRED_FLAGS.into_iter().find(|flag| {
        !help.match_indices(flag).any(|(at, _)| {
            let after = help
                .get(at + flag.len()..)
                .and_then(|rest| rest.chars().next());
            after.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '-'))
        })
    })
}
