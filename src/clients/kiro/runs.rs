//! What one handed-over run has used: the sessions of the v2 engine.
//!
//! The v2 engine keeps a session in two files of `sessions/cli`:
//! `<id>.json` with its state and `<id>.jsonl` with its messages (kiro-cli
//! 3.14.0). The state names the directory and the time of creation, and once
//! a turn has ended it holds what each request of the turn was metered at. A
//! handed-over task is one turn, so its cost is known only when it is over.
//! Until then the answers in the message log are counted. Nothing of a
//! message is kept or parsed.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::DEFAULT_HOME;
use super::lines::CREDIT_UNIT;
use super::usage::SESSIONS_DIR;
use crate::clients::logs::modified_secs;
use crate::clients::{RunKey, RunUsage, pot_home};
use crate::config::Pot;
use crate::paths;
use crate::time::{self, Unix};

/// The directory of the v2 engine's sessions, below the session logs.
const CLI_DIR: &str = "cli";

/// The largest session state that is read.
const MAX_STATE_BYTES: u64 = 32 * 1024 * 1024;

/// How a line of the message log starts that holds an answer of the model.
/// Text inside a message has its quotes escaped, so it cannot look like this.
const ANSWER: &[u8] = br#""kind":"AssistantMessage""#;

/// How much of a line is looked at for [`ANSWER`]; the member stands in
/// front of the message.
const HEAD_BYTES: usize = 256;

/// The state of a session, reduced to what tells it apart and what it cost.
#[derive(Deserialize)]
struct SessionFile {
    /// The session's id.
    session_id: String,
    /// The directory it works in.
    cwd: String,
    /// When it was created, as RFC 3339 text.
    created_at: String,
    /// Its state.
    #[serde(default)]
    session_state: SessionState,
}

/// The `session_state` of a session.
#[derive(Default, Deserialize)]
struct SessionState {
    /// What is recorded about the conversation.
    #[serde(default)]
    conversation_metadata: Conversation,
}

/// The `conversation_metadata` of a session.
#[derive(Default, Deserialize)]
struct Conversation {
    /// One entry per turn that has ended.
    #[serde(default)]
    user_turn_metadatas: Vec<Turn>,
}

/// One turn that has ended.
#[derive(Deserialize)]
struct Turn {
    /// What each request of the turn was metered at.
    #[serde(default)]
    metering_usage: Vec<Metered>,
}

/// What one request was metered at.
#[derive(Deserialize)]
struct Metered {
    /// The amount.
    value: f64,
    /// What is counted: `credit`.
    unit: String,
}

impl SessionFile {
    /// The credits of the turns that have ended; `None` when no request of
    /// this session has been metered.
    fn credits(&self) -> Option<f64> {
        let turns = &self.session_state.conversation_metadata.user_turn_metadatas;
        let metered = turns.iter().flat_map(|turn| &turn.metering_usage);
        let amounts: Vec<f64> = metered
            .filter(|usage| usage.unit == CREDIT_UNIT)
            .map(|usage| usage.value)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .collect();
        (!amounts.is_empty()).then(|| amounts.iter().sum())
    }
}

/// What `run` has used so far; see
/// [`Client::run_usage`](crate::clients::Client::run_usage).
///
/// The client takes no id for a new session, so the session is found by its
/// directory and its time: of the sessions created in the run's directory at
/// or after its start, and not matched with another run, the earliest one. Two
/// runs that start in one directory at the same moment can get each other's
/// session that way. Each session still counts once.
pub(super) fn run_usage(pot: &Pot, home: &Path, run: &RunKey) -> Option<RunUsage> {
    let dir = pot_home(pot, DEFAULT_HOME, home)
        .join(SESSIONS_DIR)
        .join(CLI_DIR);
    let cwd = paths::normalize(run.cwd);
    let is_the_runs = |session: &(Unix, SessionFile, PathBuf)| {
        let (created, file, _) = session;
        if let Some(own) = run.own {
            return file.session_id == own;
        }
        *created >= run.started
            && !run.claimed.contains(&file.session_id)
            && paths::same_dir(&paths::normalize(Path::new(&file.cwd)), &cwd, cfg!(windows))
    };
    let sessions = states_since(&dir, run.started)?
        .into_iter()
        .filter_map(|path| {
            let file = read_state(&path)?;
            Some((time::parse_rfc3339(&file.created_at)?, file, path))
        });
    let (_, file, path) = sessions
        .filter(is_the_runs)
        .min_by_key(|(created, _, _)| *created)?;
    Some(RunUsage {
        amount: file.credits(),
        calls: answers(&path.with_extension("jsonl")),
        session: file.session_id,
    })
}

/// The session states in `dir` that were written at `since` or later: every
/// other one is of a session that ended before the run began, and is not
/// opened. `None` when the directory cannot be listed to its end: the session
/// of the run could be the one that is missing.
fn states_since(dir: &Path, since: Unix) -> Option<Vec<PathBuf>> {
    let entries: Vec<fs::DirEntry> = fs::read_dir(dir).ok()?.collect::<Result<_, _>>().ok()?;
    let paths = entries.iter().map(fs::DirEntry::path);
    let is_recent_state = |path: &PathBuf| {
        path.extension().is_some_and(|ext| ext == "json")
            && fs::symlink_metadata(path)
                .is_ok_and(|meta| meta.is_file() && modified_secs(&meta) >= since)
    };
    Some(paths.filter(is_recent_state).collect())
}

/// The state in the file at `path`, or `None` when it cannot be read as one:
/// the client may be writing it this very moment, and the next look comes
/// soon.
fn read_state(path: &Path) -> Option<SessionFile> {
    let mut bytes = Vec::new();
    let file = File::open(path).ok()?;
    file.take(MAX_STATE_BYTES).read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// How many answers of a model the message log at `path` holds; none when it
/// cannot be read. Only the head of a line is held in memory.
fn answers(path: &Path) -> u32 {
    let Ok(file) = File::open(path) else {
        return 0;
    };
    let mut reader = BufReader::new(file);
    let mut head = Vec::new();
    let mut count = 0;
    loop {
        head.clear();
        let limit = HEAD_BYTES as u64;
        match reader.by_ref().take(limit).read_until(b'\n', &mut head) {
            Ok(0) | Err(_) => return count,
            Ok(_) => {}
        }
        if head.windows(ANSWER.len()).any(|part| part == ANSWER) {
            count += 1;
        }
        if head.last() != Some(&b'\n') && reader.skip_until(b'\n').is_err() {
            return count;
        }
    }
}
