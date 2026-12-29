use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use tempfile::TempDir;

use super::cache::{ScanCache, scan_key};
use super::calibration::{Calibration, calibration_key, parse_usage};
use super::install_plan::{HOOK_FILE, HOOKS_DIR, client_dirs, hook_file};
use super::lines::{
    CREDIT_UNIT, Entry, MAX_LINE_BYTES, TurnSummary, USAGE_TYPE, entry_of_line, is_credit,
    read_line, usage_of_line,
};
use super::period::{month_before, period_around};
use super::run_plan::trust_flag;
use super::scan::LOG_FILE;
use super::usage::SESSIONS_DIR;
use super::*;
use crate::clients::Tool;
use crate::clients::hook_files::platform_shell;
use crate::config::{Config, Pot};
use crate::error::Error;
use crate::install::{self, Shell};
use crate::quota::Window;
use crate::store::Store;
use crate::time::{self, Unix};

/// The text of the prompt in the fixtures; it must never show up anywhere.
const PROMPT: &str = "Example prompt text";

/// The session id the hook payloads carry.
const SESSION: &str = "sess_0a1b2c3d-0000-4000-8000-000000000001";

/// The directory the hook payloads name.
const CWD: &str = "/home/example-user/src/example";

/// What `/usage` printed on 3.6.2, colour codes removed.
const USAGE_OUTPUT: &str = "Estimated Usage | resets on 2026-12-01 | KIRO POWER\n\
        Credits (199.37 of 10000 covered in plan), 2.0%\n\
        Overages: Enabled\n\
        Overages credits: 0.00 credits\n";

/// The id of the pot in the fixtures.
const POT: &str = "kiro-work";

/// The limit the pot in the fixtures is configured with.
const POT_LIMIT: f64 = 1000.0;

/// The program the hook files call in the fixtures.
const EXE: &str = "/usr/local/bin/tokendealer";

/// The instant an RFC 3339 text names.
fn at(text: &str) -> Unix {
    time::parse_rfc3339(text).unwrap()
}

/// The instant the tests call "now": late in November 2026.
fn now() -> Unix {
    at("2026-11-28T12:00:00Z")
}

/// A configuration with these lines under `[settings]`, the profile
/// `work`, and these pots.
fn config(settings: &str, pots: &str) -> Config {
    let text = format!("version = 1\n[settings]\n{settings}\n[[profile]]\nname = \"work\"\n{pots}");
    Config::parse(&text).unwrap()
}

/// The configuration text of a Kiro pot with these extra lines.
fn pot_text(id: &str, extra: &str) -> String {
    format!("[[pot]]\nid = \"{id}\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n{extra}\n")
}

/// The Kiro pot of the fixtures with these extra lines.
fn pot_with(extra: &str) -> Pot {
    config("", &pot_text(POT, extra)).pots.remove(0)
}

/// The Kiro pot of the fixtures, with a limit of [`POT_LIMIT`] credits.
fn pot() -> Pot {
    pot_with("limit = { amount = 1000, unit = \"credits\" }")
}

/// A hook payload the way the client sends it, with these extra members.
fn payload(event: &str, extra: serde_json::Value) -> String {
    let mut payload = json!({"session_id": SESSION, "hook_event_name": event, "cwd": CWD});
    payload
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    payload.to_string()
}

/// The payload of a prompt event, prompt included.
fn prompt_payload() -> String {
    payload("UserPromptSubmit", json!({"prompt": PROMPT}))
}

/// The payload of a tool event.
fn tool_payload() -> String {
    let input = json!({"path": format!("{CWD}/note.txt"), "offset": null, "limit": null});
    payload(
        "PreToolUse",
        json!({"tool_name": "read_file", "tool_input": input}),
    )
}

/// An event of this kind, as `parse_event` would give it.
fn event(kind: EventKind) -> Event {
    Event {
        client: ClientKind::Kiro,
        kind,
        session_id: Some(SESSION.to_string()),
        cwd: Some(PathBuf::from(CWD)),
        tool: None,
        override_asked: false,
        tool_use_id: None,
    }
}

/// A decision with these texts.
fn decision(block: Option<&str>, context: Option<&str>) -> Decision {
    Decision {
        block: block.map(str::to_string),
        context: context.map(str::to_string),
        ask: false,
    }
}

/// A usage line of a session log without its newline, written at
/// `timestamp`, with one credit summary per amount.
fn usage_json(timestamp: &str, credits: &[f64]) -> String {
    let summaries: Vec<_> = credits
        .iter()
        .map(|usage| json!({"unit": "credit", "unitPlural": "credits", "usage": usage}))
        .collect();
    let status = if credits.is_empty() {
        "failed"
    } else {
        "success"
    };
    json!({
        "id": "db14fc99-0000-4000-8000-000000000001-usage",
        "timestamp": timestamp,
        "payload": {
            "type": "usage_summary",
            "promptTurnSummaries": summaries,
            "elapsedTime": 2244,
            "status": status,
            "executionId": "db14fc99-0000-4000-8000-000000000001",
        },
    })
    .to_string()
}

/// A complete usage line of one turn that cost `credits`.
fn usage_line(timestamp: &str, credits: f64) -> String {
    format!("{}\n", usage_json(timestamp, &[credits]))
}

/// A complete log line that is not about usage.
fn other_line(timestamp: &str) -> String {
    let payload = json!({"type": "assistant", "content": "Example answer"});
    format!(
        "{}\n",
        json!({"id": "db14fc99", "timestamp": timestamp, "payload": payload})
    )
}

/// A usage line of exactly `len` bytes without its newline: the real line
/// with a member in front that holds nothing but padding.
fn padded_usage_json(timestamp: &str, credits: f64, len: usize) -> String {
    let line = usage_json(timestamp, &[credits]);
    let member = |pad: usize| format!("{{\"pad\":\"{}\",", "x".repeat(pad));
    let pad = len - line.len() - member(0).len() + 1;
    let padded = format!("{}{}", member(pad), line.strip_prefix('{').unwrap());
    assert_eq!(padded.len(), len);
    padded
}

/// A machine with a home directory and a state directory, both empty.
struct Machine {
    /// The home directory; it goes away with the machine.
    home: TempDir,
    /// The state directory, which lies outside the client's directory.
    store: Store,
}

impl Machine {
    /// A machine on which the client has never run.
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let store = Store::open(&home.path().join("state")).unwrap();
        Self { home, store }
    }

    /// What an adapter may look at, at `now` and with this byte limit.
    fn ctx(&self, now: Unix, max_bytes: Option<u64>) -> SourceCtx<'_> {
        SourceCtx {
            store: &self.store,
            home: self.home.path(),
            now,
            max_bytes,
        }
    }

    /// The client's `sessions` directory.
    fn sessions(&self) -> PathBuf {
        self.home.path().join(DEFAULT_HOME).join(SESSIONS_DIR)
    }

    /// The path of a session's log, with its directory created.
    fn log(&self, workspace: &str, session: &str) -> PathBuf {
        let dir = self.sessions().join(workspace).join(session);
        fs::create_dir_all(&dir).unwrap();
        dir.join(LOG_FILE)
    }

    /// Write `content` as the log of a session and return its path.
    fn write_log(&self, workspace: &str, session: &str, content: &str) -> PathBuf {
        let path = self.log(workspace, session);
        fs::write(&path, content).unwrap();
        path
    }

    /// Store a calibration for the pot of the fixtures.
    fn calibrate(&self, calibration: &Calibration) {
        self.store
            .write(&calibration_key(POT), calibration)
            .unwrap();
    }

    /// What `read_usage` gives at `now` with this byte limit.
    fn read_at(&self, pot: &Pot, now: Unix, max_bytes: Option<u64>) -> Option<Reading> {
        Kiro.read_usage(pot, &self.ctx(now, max_bytes)).unwrap()
    }

    /// The reading of an unlimited scan at [`now`].
    fn read(&self, pot: &Pot) -> Reading {
        self.read_at(pot, now(), None).unwrap()
    }

    /// The share of the month the pot of the fixtures has used.
    fn used(&self) -> f64 {
        month(&self.read(&pot())).used
    }

    /// The scan cache as it is stored.
    fn cache(&self) -> ScanCache {
        self.store.read(&scan_key(POT)).unwrap().unwrap()
    }

    /// The file the scan cache is stored in.
    fn cache_file(&self) -> PathBuf {
        self.store.root().join("kiro").join("kiro-work.scan.json")
    }
}

/// The one window of a reading.
fn month(reading: &Reading) -> &Window {
    assert_eq!(reading.windows.len(), 1);
    &reading.windows[0]
}

/// What the client counted on the evening of 27 November 2026, as
/// [`USAGE_OUTPUT`] states it.
fn calibration() -> Calibration {
    Calibration {
        used: 199.37,
        limit: 10_000.0,
        resets_at: at("2026-12-01T00:00:00Z"),
        observed_at: at("2026-11-27T23:00:00Z"),
    }
}

/// Set the modification time of a file.
fn set_modified(path: &Path, time: SystemTime) {
    let file = File::options().append(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

/// The plans for a configuration, with the home directory given.
fn plans(config: &Config, home: &Path, remove: bool) -> Vec<FilePlan> {
    Kiro.install_plan(config, Path::new(EXE), home, remove)
        .unwrap()
}

/// The triggers a planned hook file holds, in order.
fn triggers(plan: &FilePlan) -> Vec<String> {
    let file: serde_json::Value = serde_json::from_str(&plan.content).unwrap();
    let hooks = file["hooks"].as_array().unwrap();
    hooks
        .iter()
        .map(|hook| hook["trigger"].as_str().unwrap().to_string())
        .collect()
}

mod calibration;
mod hooks;
mod install_plan;
mod lines;
mod period;
mod reading;
mod run_plan;
mod runs;
mod scan;
mod session;
mod tool;
