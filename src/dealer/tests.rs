use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

use super::fixtures::{
    CLAUDE_DIR_ENV, CLAUDE_SESSION_ENV, KIRO_SESSION_ENV, Machine, NOW, reading, window,
};
use super::session::env_holds;
use super::text::{block, said, said_path};
use super::*;
use crate::clients::{ClientKind, Decision, Event, EventKind, Tool};
use crate::config::{self, Config, Pot};
use crate::error::{Error, Result};
use crate::install;
use crate::paths;
use crate::profile::{Resolved, Source};
use crate::quota::Reading;
use crate::rank;
use crate::store::{self, Session};

/// The pots of the invented user: one flat pot for work, and two pots of
/// one client that a variable tells apart.
const POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
when_env = { EXAMPLE_BACKEND = "" }

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
cost = "metered"
when_env = { EXAMPLE_BACKEND = "1" }
"#;

/// The variable that tells the two pots of the Claude stand-in apart.
const BACKEND: &str = "EXAMPLE_BACKEND";

/// The id of the session the events come from.
const SESSION: &str = "example-session-1";

/// The home directory of the invented user, for rules that are checked
/// on text alone.
const HOME: &str = "/home/example-user";

/// Three days and two hours in seconds, which reads `3d 2h`.
const IN_3D_2H: i64 = 3 * 86_400 + 2 * 3_600;

/// An age in seconds beyond [`PROMPT_MAX_AGE_SECS`]: a reading this old
/// makes every prompt ask the client again.
const STALE: i64 = 2 * PROMPT_MAX_AGE_SECS;

/// What a Kiro session in `~/work/repo` is told when nothing is known
/// about any pot yet.
const KIRO_BRIEF: &str = "\
[tokendealer] Profile work (directory matches ~/work/*).
[tokendealer] This session draws from kiro-work.
[tokendealer] Pots for work, best first: kiro-work (nothing known yet); claude-work (metered).";

/// A machine with the [`POTS`] and default settings.
fn machine() -> Machine {
    Machine::new("", POTS)
}

/// A machine with the [`POTS`] and these lines under `[settings]`.
fn machine_with(settings: &str) -> Machine {
    Machine::new(settings, POTS)
}

/// An event of the session [`SESSION`] in `cwd`.
fn event(client: ClientKind, kind: EventKind, cwd: &Path) -> Event {
    Event {
        client,
        kind,
        session_id: Some(SESSION.to_string()),
        cwd: Some(cwd.to_path_buf()),
        tool: None,
        override_asked: false,
        tool_use_id: None,
    }
}

/// The same event from a session whose client sent no id.
fn without_id(event: Event) -> Event {
    Event {
        session_id: None,
        ..event
    }
}

/// What the hook answers to `event` on `machine`.
fn answer(machine: &Machine, event: &Event) -> Decision {
    machine.with(|world| handle(world, event))
}

/// The decision that adds `text` to what the assistant knows.
fn says(text: &str) -> Decision {
    Decision {
        block: None,
        context: Some(text.to_string()),
        ask: false,
    }
}

/// The decision that refuses with `reason`.
fn refuses(reason: &str) -> Decision {
    Decision {
        block: Some(reason.to_string()),
        context: None,
        ask: false,
    }
}

/// A directory the way records and commands hold it.
fn shown(dir: &Path) -> String {
    paths::normalize(&resolved_dir(dir))
}

/// The record of the session [`SESSION`] of `client`.
fn record(machine: &Machine, client: ClientKind) -> Session {
    machine.store.session(client, SESSION).unwrap().unwrap()
}

/// The pot [`session_pot`] finds for a session of `client`, as a word.
fn pot_name(machine: &Machine, client: ClientKind) -> String {
    machine.with(|world| match session_pot(world, client) {
        SessionPot::Known(pot) => pot.id.clone(),
        SessionPot::Unidentified => "unidentified".to_string(),
        SessionPot::NoPots => "no pots".to_string(),
    })
}

/// The profile of a Kiro session in `dir`, with or without an id.
fn profile_of(machine: &Machine, id: Option<&str>, dir: &Path) -> Result<Option<Resolved>> {
    let session = id.map(|id| (ClientKind::Kiro, id));
    machine.with(|world| session_profile(world, session, dir))
}

/// Put text that is no JSON where a state file should be.
fn damage(machine: &Machine, key: &str) {
    let file = machine.dirs.state_dir.join(key);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, "{ not json").unwrap();
}

/// Whether the stand-in was asked for the usage of any of the [`POTS`].
fn usage_was_read(machine: &Machine) -> bool {
    ["kiro-work", "claude-private", "claude-work"]
        .iter()
        .any(|pot| machine.asked(pot).is_some())
}

/// Let the Kiro stand-in report that `kiro-work` has used `used` of a
/// month that ends `resets_in` seconds from now. The reading is old
/// enough for every prompt to ask again.
fn kiro_has_used(machine: &Machine, used: f64, resets_in: i64) {
    let month = window("month", used, resets_in);
    machine.client_says("kiro-work", &reading("kiro-work", STALE, vec![month]));
}

/// A prompt of the Kiro session in `~/work/repo`.
fn kiro_prompt(machine: &Machine) -> Decision {
    let repo = machine.dir("work/repo");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &repo);
    answer(machine, &prompt)
}

/// The lines of the brief for a work session on `machine` that draws
/// from `own`, with these readings.
fn brief_lines(machine: &Machine, own: Option<&str>, known: Vec<Reading>) -> Vec<String> {
    let text = machine.with(|world| {
        let pots = world.config.pots_for("work");
        let readings: BTreeMap<String, Reading> = known
            .into_iter()
            .map(|reading| (reading.pot.clone(), reading))
            .collect();
        let ranked = rank::rank(&pots, &readings, world.now);
        let own = own.map(|id| world.config.pot(id).unwrap());
        brief(world, &work_by_remote(), own, &ranked, &readings)
    });
    text.lines().map(str::to_string).collect()
}

/// An event of a Claude session in `~/work/repo`. Without the backend
/// variable it draws from `claude-private`, which work may not use.
fn claude_in_work(machine: &Machine, kind: EventKind) -> Event {
    event(ClientKind::ClaudeCode, kind, &machine.dir("work/repo"))
}

/// Whether `machine` holds a record of the session `id` of `client`.
fn has_record(machine: &Machine, client: ClientKind, id: &str) -> bool {
    machine.store.session(client, id).unwrap().is_some()
}

/// A reading of `kiro-work` taken `age` seconds ago, at `used` of a month.
fn kiro_reading(age: i64, used: f64) -> Reading {
    reading("kiro-work", age, vec![window("month", used, IN_3D_2H)])
}

/// What [`readings`] returns for the pots of these ids.
fn read(machine: &Machine, ids: &[&str], max_age_secs: i64) -> BTreeMap<String, Reading> {
    machine.with(|world| {
        let pots: Vec<&Pot> = ids.iter().map(|id| world.config.pot(id).unwrap()).collect();
        readings(world, &pots, max_age_secs)
    })
}

/// A machine with the [`POTS`] on which every stand-in is installed.
fn machine_with_clients(settings: &str) -> Machine {
    let mut machine = machine_with(settings);
    machine.install_clients();
    machine
}

/// A Copilot pot for `work` with the proof of its account that two
/// profiles ask for, and one for `private`.
const COPILOT_POTS: &str = r#"
[[pot]]
id = "copilot-work"
client = "copilot"
profiles = ["work"]
require = [{ file = "~/.example/account.json" }]
"#;

/// The last line of the default brief when a task can go to `kiro-work`.
const HANDOVER: &str = "A self-contained task can go to kiro-work instead: hand its text \
                            over with `tokendealer run -- 'the task'`, in single quotes and \
                            without apostrophes. `tokendealer models` lists the models of each \
                            pot, for `run --pot POT --model MODEL`.";

/// What a session on `claude-private` is told in a work directory.
const MISMATCH: &str = "This session draws from claude-private, which the profile work \
                            (directory matches ~/work/*) may not use. Pots for work: kiro-work, \
                            claude-work. Tell the user before you go on, and do not continue this \
                            work in this session.";

/// The work profile, found by a remote of the repository.
fn work_by_remote() -> Resolved {
    Resolved {
        profile: "work".to_string(),
        source: Source::Remote {
            pattern: "git.example.com/*".to_string(),
            remote: "git.example.com/team/repo".to_string(),
        },
    }
}

mod asking;
mod brief;
mod context_events;
mod fixtures_link;
mod handover;
mod handover_mode;
mod hook;
mod linked_rules;
mod mismatch;
mod notices;
mod offload_line;
mod overrides;
mod pins;
mod project;
mod readings;
mod resolve;
mod session_pot;
mod stand_ins;
mod sweep;
mod unprofiled;
mod unusable_state;
