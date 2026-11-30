use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};

use super::install_plan::HOOK_FILE;
use super::lines::{Call, NANO_PER_CREDIT, Totals, call_of_line, totals_of_line};
use super::reading::{SESSION_STATE, scan_key};
use super::scan::EVENT_LOG;
use super::state::{Cache, LogState};
use super::*;
use crate::clients::Tool;
use crate::clients::pots::same_dir;
use crate::config::{Config, Pot};
use crate::error::Error;
use crate::install::{self, Shell};
use crate::store::Store;
use crate::time::{self, Unix};

/// The session most fixtures belong to. The id is invented.
const SESSION: &str = "5619bd77-0000-4000-8000-000000000001";

/// A second session, sorted after [`SESSION`].
const OTHER_SESSION: &str = "5619bd77-0000-4000-8000-000000000002";

/// What the user typed in the fixtures. It must never turn up anywhere.
const PROMPT: &str = "Example prompt text";

/// A moment in the month the tests call the current one.
const THIS_MONTH: &str = "2026-11-27T23:23:14.551Z";

/// A moment in the month before it.
const LAST_MONTH: &str = "2026-10-30T08:00:00.000Z";

/// One AI credit in the nano units the logs count in.
const CREDIT: u64 = 1_000_000_000;

/// The monthly limit of the fixture pot that counts credits.
const CREDIT_LIMIT: f64 = 1000.0;

/// The monthly limit of the fixture pot that counts premium requests.
const REQUEST_LIMIT: f64 = 300.0;

/// The longest line a scan parses, as the contract states it. Written out
/// here so that the tests do not follow the code if its bound changes.
const MEBIBYTE: usize = 1024 * 1024;

/// The instant the tests call "now": the morning of 28 November 2026.
fn now() -> Unix {
    instant("2026-11-28T10:00:00Z")
}

/// The time an RFC 3339 text of a fixture names.
fn instant(text: &str) -> Unix {
    time::parse_rfc3339(text).unwrap()
}

/// The payload of a session start, as the client sends it.
fn session_start_payload() -> String {
    format!(
        r#"{{"sessionId":"{SESSION}","timestamp":1795821794220,"cwd":"/home/example-user/src/example","source":"new","initialPrompt":"{PROMPT}"}}"#
    )
}

/// The payload of a prompt, as the client sends it.
fn prompt_payload() -> String {
    format!(
        r#"{{"sessionId":"{SESSION}","timestamp":1795821794452,"cwd":"/home/example-user/src/example","prompt":"{PROMPT}"}}"#
    )
}

/// An event of `kind` in the fixture session.
fn event(kind: EventKind) -> Event {
    Event {
        client: ClientKind::Copilot,
        kind,
        session_id: Some(SESSION.to_string()),
        cwd: Some(PathBuf::from("/home/example-user/src/example")),
        tool: None,
        override_asked: false,
        tool_use_id: None,
    }
}

/// A decision that refuses with `reason`.
fn block(reason: &str) -> Decision {
    Decision {
        block: Some(reason.to_string()),
        context: None,
        ask: false,
    }
}

/// A decision that adds `text` to what the assistant knows.
fn context(text: &str) -> Decision {
    Decision {
        block: None,
        context: Some(text.to_string()),
        ask: false,
    }
}

/// What a hook wrote to standard output, read back as JSON.
fn answer(output: &HookOutput) -> Value {
    serde_json::from_str(&output.stdout).unwrap()
}

/// A `session.usage_checkpoint` line as the client writes it, without its
/// newline.
fn checkpoint(at: &str, nano: u64, requests: u32) -> String {
    format!(
        r#"{{"type":"session.usage_checkpoint","data":{{"totalNanoAiu":{nano},"totalPremiumRequests":{requests},"modelCacheState":[]}},"id":"3e46e50a-0000-4000-8000-000000000002","timestamp":"{at}","parentId":"4d8ed984-0000-4000-8000-000000000003"}}"#
    )
}

/// A `session.shutdown` line as the client writes it, without its newline.
fn shutdown(at: &str, nano: u64, cost: u32) -> String {
    format!(
        r#"{{"type":"session.shutdown","data":{{"accountingSnapshot":{{"totalPremiumRequestCost":{cost}.0,"totalUserRequests":1,"totalNanoAiu":{nano}.0,"aiCreditsStatus":"complete"}}}},"id":"3e46e50a-0000-4000-8000-000000000004","timestamp":"{at}"}}"#
    )
}

/// A `session.usage_record` line as the client writes it after one call
/// of a model, without its newline: the call used `nano` units, cost
/// `cost` premium requests and was started by `initiator`, which is
/// `user` for a prompt and `agent` for what the assistant did on its own.
fn usage_record(at: &str, nano: u64, cost: f64, initiator: &str) -> String {
    format!(
        r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"example-model","inputTokens":1200,"outputTokens":80,"cost":{cost:?},"duration":2244,"initiator":"{initiator}","copilotUsage":{{"totalNanoAiu":{nano}}},"accounting":{{"sequence":1,"usageId":"3e46e50a-0000-4000-8000-000000000006"}}}},"apiCallIdFromUsageId":true}},"id":"3e46e50a-0000-4000-8000-000000000007","timestamp":"{at}","parentId":"4d8ed984-0000-4000-8000-000000000003"}}"#
    )
}

/// The record of a call the user's prompt started: one premium request.
fn user_call(at: &str, nano: u64) -> String {
    usage_record(at, nano, 1.0, "user")
}

/// The record of a call the assistant made on its own while working on a
/// prompt. It has a cost like any call, and is no premium request.
fn agent_call(at: &str, nano: u64) -> String {
    usage_record(at, nano, 1.0, "agent")
}

/// A `user.message` line: conversation, which states no totals.
fn user_message(at: &str) -> String {
    format!(
        r#"{{"type":"user.message","data":{{"content":"{PROMPT}"}},"id":"3e46e50a-0000-4000-8000-000000000005","timestamp":"{at}"}}"#
    )
}

/// A checkpoint line of exactly `length` bytes, made that long by a member
/// of padding. It is valid JSON whatever its length.
fn padded_checkpoint(at: &str, nano: u64, length: usize) -> String {
    let line = |padding: &str| {
        format!(
            r#"{{"type":"session.usage_checkpoint","padding":"{padding}","data":{{"totalNanoAiu":{nano},"totalPremiumRequests":1}},"timestamp":"{at}"}}"#
        )
    };
    let padding = "x".repeat(length - line("").len());
    line(&padding)
}

/// Lines as the content of a log: each one ended by a newline.
fn text(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// Set the modification time of a file.
fn date(path: &Path, modified: Unix) {
    let time = UNIX_EPOCH + Duration::from_secs(u64::try_from(modified).unwrap());
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

/// Add text to the end of a file.
fn append(path: &Path, more: &str) {
    use std::io::Write;
    let mut file = File::options().append(true).open(path).unwrap();
    file.write_all(more.as_bytes()).unwrap();
}

/// A configuration with one profile and whatever `body` adds.
fn config(body: &str) -> Config {
    Config::parse(&format!(
        "version = 1\n[[profile]]\nname = \"work\"\n{body}"
    ))
    .unwrap()
}

/// A Copilot pot with the id `id` and whatever `extra` sets, as TOML.
fn pot_table(id: &str, extra: &str) -> String {
    format!("[[pot]]\nid = \"{id}\"\nclient = \"copilot\"\nprofiles = [\"work\"]\n{extra}\n")
}

/// The Copilot pot `copilot-work` with whatever `extra` sets.
fn pot(extra: &str) -> Pot {
    config(&pot_table("copilot-work", extra)).pots.remove(0)
}

/// A pot in the default directory whose plan counts credits.
fn credit_pot() -> Pot {
    pot(&format!(
        "limit = {{ amount = {CREDIT_LIMIT}, unit = \"credits\" }}"
    ))
}

/// A pot in the default directory whose plan counts premium requests.
fn request_pot() -> Pot {
    pot(&format!(
        "limit = {{ amount = {REQUEST_LIMIT}, unit = \"requests\" }}"
    ))
}

/// A machine in a temporary directory: a home directory with the client's
/// files, and a state directory next to it.
struct Machine {
    /// Holds everything; removed when the test ends.
    root: tempfile::TempDir,
    /// The state directory.
    store: Store,
}

impl Machine {
    /// A machine on which the client has never run.
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("state")).unwrap();
        Self { root, store }
    }

    /// The user's home directory.
    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    /// The `session-state` of the client's default directory.
    fn sessions(&self) -> PathBuf {
        self.home().join(DEFAULT_HOME).join(SESSION_STATE)
    }

    /// Where the event log of a session is.
    fn log(&self, session: &str) -> PathBuf {
        self.sessions().join(session).join(EVENT_LOG)
    }

    /// Write the event log of a session and return its path.
    fn write_log(&self, session: &str, lines: &[String]) -> PathBuf {
        let log = self.log(session);
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(&log, text(lines)).unwrap();
        log
    }

    /// What `read_usage` answers for `pot` with this limit on new bytes.
    fn usage(&self, pot: &Pot, max_bytes: Option<u64>) -> Option<Reading> {
        let ctx = SourceCtx {
            store: &self.store,
            home: &self.home(),
            now: now(),
            max_bytes,
        };
        Copilot.read_usage(pot, &ctx).unwrap()
    }

    /// The share of the credit limit an unlimited scan finds used.
    fn share(&self) -> f64 {
        self.usage(&credit_pot(), None).unwrap().windows[0].used
    }

    /// The scan cache of `pot` as it is stored.
    fn cache(&self, pot: &Pot) -> Cache {
        self.store.read(&scan_key(&pot.id)).unwrap().unwrap()
    }

    /// The file the scan cache of `pot` is stored in.
    fn cache_file(&self, pot: &Pot) -> PathBuf {
        self.store.root().join(scan_key(&pot.id))
    }
}

/// The share of the credit limit that `credits` are.
fn of_limit(credits: f64) -> f64 {
    credits / CREDIT_LIMIT
}

/// The home directory of the fixtures that touch no file.
fn home() -> &'static Path {
    Path::new("/home/example-user")
}

mod hooks;
mod install_plan;
mod lines;
mod reading;
mod run_plan;
mod scan;
mod session;
mod tool;
