
use std::fs;

use super::fixtures::{
    CLAUDE_DIR_ENV, CLAUDE_SESSION_ENV, KIRO_SESSION_ENV, Machine, NOW, reading, window,
};
use super::*;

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
    }
}

/// The decision that refuses with `reason`.
fn refuses(reason: &str) -> Decision {
    Decision {
        block: Some(reason.to_string()),
        context: None,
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

#[test]
fn a_client_without_pots_has_no_pots() {
    assert_eq!(pot_name(&machine(), ClientKind::Copilot), "no pots");
}

#[test]
fn a_session_draws_from_the_pot_whose_when_env_holds() {
    let mut machine = machine();
    machine.set(BACKEND, "1");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-work");
}

#[test]
fn an_empty_when_env_value_holds_while_the_variable_is_unset() {
    assert_eq!(
        pot_name(&machine(), ClientKind::ClaudeCode),
        "claude-private"
    );
}

#[test]
fn an_empty_when_env_value_holds_while_the_variable_is_empty() {
    let mut machine = machine();
    machine.set(BACKEND, "");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-private");
}

#[test]
fn a_session_that_fits_no_pot_of_its_client_is_unidentified() {
    let mut machine = machine();
    machine.set(BACKEND, "2");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "unidentified");
}

#[test]
fn a_pot_the_adapter_does_not_own_the_session_of_does_not_qualify() {
    let mut machine = machine();
    // Both pots of the client live in its default directory.
    machine.set(CLAUDE_DIR_ENV, "/opt/example/another-claude");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "unidentified");
}

#[test]
fn the_adapter_tells_two_pots_apart_that_have_no_when_env() {
    let pots = r#"
[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
home = "~/.example-claude-work"
"#;
    let mut machine = Machine::new("", pots);
    let work_dir = machine.dirs.home.join(".example-claude-work");
    machine.set(CLAUDE_DIR_ENV, &work_dir.to_string_lossy());
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-work");
}

#[test]
fn among_fitting_pots_the_one_with_the_most_when_env_entries_wins() {
    let pots = r#"
[[pot]]
id = "claude-any-region"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_BACKEND = "1" }

[[pot]]
id = "claude-one-region"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_BACKEND = "1", EXAMPLE_REGION = "example-region" }
"#;
    let mut machine = Machine::new("", pots);
    machine.set(BACKEND, "1");
    machine.set("EXAMPLE_REGION", "example-region");
    assert_eq!(
        pot_name(&machine, ClientKind::ClaudeCode),
        "claude-one-region"
    );
}

#[test]
fn among_equally_fitting_pots_the_one_written_first_wins() {
    let pots = r#"
[[pot]]
id = "claude-first"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_REGION = "example-region" }

[[pot]]
id = "claude-second"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_BACKEND = "1" }
"#;
    let mut machine = Machine::new("", pots);
    machine.set(BACKEND, "1");
    machine.set("EXAMPLE_REGION", "example-region");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-first");
}

#[test]
fn a_plain_when_env_value_must_be_equal() {
    let home = Path::new(HOME);
    assert!(env_holds("Example", "Example", home, false));
    assert!(!env_holds("Example", "Example-2", home, false));
}

#[test]
fn a_plain_when_env_value_keeps_its_case_on_windows_too() {
    assert!(!env_holds("Example", "example", Path::new(HOME), true));
}

#[test]
fn a_when_env_value_that_starts_with_a_tilde_is_a_directory_below_home() {
    let actual = format!("{HOME}/.example-work");
    assert!(env_holds(
        "~/.example-work",
        &actual,
        Path::new(HOME),
        false
    ));
}

#[test]
fn a_when_env_directory_is_compared_in_normalized_form() {
    let home = Path::new(HOME);
    assert!(env_holds("/opt/example/", "/opt/./example", home, false));
}

#[test]
fn a_tilde_in_the_variable_itself_is_not_the_home_directory() {
    // Only our own file gives `~` a meaning; a client would look for a
    // directory of that name.
    assert!(!env_holds(
        "~/.example-work",
        "~/.example-work",
        Path::new(HOME),
        false
    ));
}

#[test]
fn a_drive_path_in_when_env_is_a_directory_on_windows_only() {
    let home = Path::new(HOME);
    let (expected, actual) = ("C:\\Example\\Dir", "C:/Example/Dir/");
    assert!(env_holds(expected, actual, home, true));
    assert!(!env_holds(expected, actual, home, false));
}

#[test]
fn a_when_env_directory_ignores_case_on_windows_only() {
    let home = Path::new(HOME);
    assert!(env_holds("/opt/Example", "/opt/example", home, true));
    assert!(!env_holds("/opt/Example", "/opt/example", home, false));
}

#[test]
fn without_a_session_variable_there_is_no_calling_session() {
    assert_eq!(machine().with(calling_session), None);
}

#[test]
fn a_set_session_variable_names_the_calling_session() {
    let mut machine = machine();
    machine.set(KIRO_SESSION_ENV, SESSION);
    let expected = Some((ClientKind::Kiro, SESSION.to_string()));
    assert_eq!(machine.with(calling_session), expected);
}

#[test]
fn of_two_calling_sessions_the_first_client_in_the_fixed_order_wins() {
    let mut machine = machine();
    machine.set(KIRO_SESSION_ENV, "example-kiro-session");
    machine.set(CLAUDE_SESSION_ENV, "example-claude-session");
    let expected = Some((ClientKind::ClaudeCode, "example-claude-session".to_string()));
    assert_eq!(machine.with(calling_session), expected);
}

#[test]
fn an_empty_session_variable_is_no_calling_session() {
    let mut machine = machine();
    machine.set(CLAUDE_SESSION_ENV, "");
    machine.set(KIRO_SESSION_ENV, SESSION);
    let expected = Some((ClientKind::Kiro, SESSION.to_string()));
    assert_eq!(machine.with(calling_session), expected);
}

#[test]
fn a_path_rule_gives_a_directory_its_profile() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let expected = Resolved {
        profile: "work".to_string(),
        source: Source::Path {
            pattern: "~/work/*".to_string(),
        },
    };
    assert_eq!(profile_of(&machine, None, &repo).unwrap(), Some(expected));
}

#[test]
fn the_remotes_of_the_repository_around_the_directory_are_asked() {
    let machine = machine();
    let inside = machine.dir("code/repo/deep/inside");
    let git = machine.dir("code/repo/.git");
    let config = "[remote \"origin\"]\n\turl = git@git.example.com:team/repo.git\n";
    fs::write(git.join("config"), config).unwrap();
    // A directory only counts as a repository with a HEAD in it.
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let expected = Resolved {
        profile: "work".to_string(),
        source: Source::Remote {
            pattern: "git.example.com/*".to_string(),
            remote: "git.example.com/team/repo".to_string(),
        },
    };
    assert_eq!(profile_of(&machine, None, &inside).unwrap(), Some(expected));
}

#[test]
fn a_directory_is_resolved_before_the_rules_see_it() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    machine.dir("src/notes");
    // Read as text this lies below ~/work; it is ~/src/notes.
    let roundabout = repo.join("../../src/notes");
    let found = profile_of(&machine, None, &roundabout).unwrap().unwrap();
    assert_eq!(found.profile, "private");
}

#[cfg(unix)]
#[test]
fn a_path_rule_matches_when_home_is_reached_through_a_link() {
    let mut machine = machine();
    let repo = machine.dir("work/repo");
    let link = machine.dirs.home.with_file_name("linked-home");
    std::os::unix::fs::symlink(&machine.dirs.home, &link).unwrap();
    machine.dirs.home = link;
    let found = profile_of(&machine, None, &repo).unwrap().unwrap();
    assert_eq!(found.profile, "work");
}

#[test]
fn a_directory_without_rule_pin_or_default_has_no_profile() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    assert_eq!(
        profile_of(&machine, Some(SESSION), &elsewhere).unwrap(),
        None
    );
}

#[test]
fn the_pin_of_the_session_answers_where_no_rule_does() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let pin = |record: &mut Session| record.pinned_profile = Some("work".to_string());
    machine
        .store
        .update_session(ClientKind::Kiro, SESSION, pin)
        .unwrap();
    let found = profile_of(&machine, Some(SESSION), &elsewhere)
        .unwrap()
        .unwrap();
    assert_eq!(
        (found.profile.as_str(), found.source),
        ("work", Source::SessionPin)
    );
}

#[test]
fn a_pin_on_the_directory_answers_where_no_rule_does() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let key = shown(&elsewhere);
    machine
        .store
        .update_pins(|pins| pins.dirs.insert(key.clone(), "private".to_string()))
        .unwrap();
    let found = profile_of(&machine, None, &elsewhere).unwrap().unwrap();
    assert_eq!(
        (found.profile.as_str(), found.source),
        ("private", Source::DirPin(key))
    );
}

#[test]
fn the_default_profile_answers_last() {
    let machine = machine_with("default_profile = \"private\"");
    let elsewhere = machine.dir("elsewhere");
    let found = profile_of(&machine, None, &elsewhere).unwrap().unwrap();
    assert_eq!(
        (found.profile.as_str(), found.source),
        ("private", Source::Default)
    );
}

#[test]
fn a_pins_file_that_cannot_be_read_is_an_error() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    damage(&machine, store::PINS);
    assert!(profile_of(&machine, None, &repo).is_err());
}

#[test]
fn a_session_record_that_cannot_be_read_is_an_error() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
    assert!(profile_of(&machine, Some(SESSION), &repo).is_err());
}

#[test]
fn no_session_record_is_looked_at_without_a_session() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
    assert!(profile_of(&machine, None, &repo).is_ok());
}

/// What [`readings`] returns for the pots of these ids.
fn read(machine: &Machine, ids: &[&str], max_age_secs: i64) -> BTreeMap<String, Reading> {
    machine.with(|world| {
        let pots: Vec<&Pot> = ids.iter().map(|id| world.config.pot(id).unwrap()).collect();
        readings(world, &pots, max_age_secs)
    })
}

/// A reading of `kiro-work` taken `age` seconds ago, at `used` of a month.
fn kiro_reading(age: i64, used: f64) -> Reading {
    reading("kiro-work", age, vec![window("month", used, IN_3D_2H)])
}

#[test]
fn a_young_stored_reading_is_used_without_asking_the_client() {
    let machine = machine();
    let stored = kiro_reading(PROMPT_MAX_AGE_SECS - 1, 0.25);
    machine.store.put_reading(&stored).unwrap();
    machine.client_says("kiro-work", &kiro_reading(0, 0.5));
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&stored));
    assert_eq!(machine.asked("kiro-work"), None);
}

#[test]
fn a_stored_reading_as_old_as_the_limit_is_replaced_by_what_the_client_says() {
    let machine = machine();
    machine
        .store
        .put_reading(&kiro_reading(PROMPT_MAX_AGE_SECS, 0.25))
        .unwrap();
    let fresh = kiro_reading(0, 0.5);
    machine.client_says("kiro-work", &fresh);
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&fresh));
}

#[test]
fn a_stored_reading_from_the_future_is_not_young() {
    let machine = machine();
    machine.store.put_reading(&kiro_reading(-30, 0.25)).unwrap();
    let fresh = kiro_reading(0, 0.5);
    machine.client_says("kiro-work", &fresh);
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&fresh));
}

#[test]
fn what_the_client_says_is_stored() {
    let machine = machine();
    let fresh = kiro_reading(0, 0.5);
    machine.client_says("kiro-work", &fresh);
    read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(machine.store.reading("kiro-work").unwrap(), Some(fresh));
}

/// A status line reading of `claude-work` whose five-hour window has
/// used `used` and resets `resets_in` seconds after [`NOW`].
fn status_reading(used: f64, resets_in: i64) -> Reading {
    reading("claude-work", 0, vec![window("5h", used, resets_in)])
}

#[test]
fn an_idle_sessions_status_line_does_not_overwrite_a_newer_count() {
    let machine = machine();
    let pot = |world: &World| world.config.pot("claude-work").unwrap().clone();
    let busy = status_reading(0.6, 3_600);
    machine.with(|world| keep_status_reading(world, &pot(world), busy.clone()));
    let idle = status_reading(0.4, 3_600);
    let kept = machine.with(|world| keep_status_reading(world, &pot(world), idle));
    assert_eq!(kept, busy);
    assert_eq!(machine.store.reading("claude-work").unwrap(), Some(busy));
}

#[test]
fn a_status_line_of_the_next_window_replaces_the_stored_one() {
    let machine = machine();
    let pot = |world: &World| world.config.pot("claude-work").unwrap().clone();
    let ended = status_reading(0.9, 3_600);
    machine.with(|world| keep_status_reading(world, &pot(world), ended));
    let next = status_reading(0.1, 3_600 + 5 * 3_600);
    machine.with(|world| keep_status_reading(world, &pot(world), next.clone()));
    assert_eq!(machine.store.reading("claude-work").unwrap(), Some(next));
}

#[test]
fn a_reading_is_filed_under_the_pot_it_was_asked_for() {
    let machine = machine();
    let misnamed = Reading {
        pot: "claude-private".to_string(),
        ..kiro_reading(0, 0.5)
    };
    machine.client_says("kiro-work", &misnamed);
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&kiro_reading(0, 0.5)));
    assert_eq!(machine.store.reading("claude-private").unwrap(), None);
}

#[test]
fn where_the_client_says_nothing_the_stored_reading_is_used_whatever_its_age() {
    let machine = machine();
    let old = kiro_reading(30 * 86_400, 0.25);
    machine.store.put_reading(&old).unwrap();
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&old));
    assert!(machine.asked("kiro-work").is_some());
}

#[test]
fn a_pot_whose_usage_cannot_be_read_and_was_never_read_is_left_out_and_the_rest_stays() {
    let machine = machine();
    machine.client_fails("kiro-work");
    let other = reading("claude-work", 0, vec![window("month", 0.5, IN_3D_2H)]);
    machine.client_says("claude-work", &other);
    let found = read(&machine, &["kiro-work", "claude-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.keys().collect::<Vec<_>>(), ["claude-work"]);
}

#[test]
fn the_client_is_allowed_as_many_bytes_as_the_world_says() {
    let mut machine = machine();
    machine.max_bytes = Some(HOOK_MAX_BYTES);
    read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    let allowed = format!("{:?}", Some(HOOK_MAX_BYTES));
    assert_eq!(machine.asked("kiro-work"), Some(allowed));
}

#[test]
fn a_handed_over_session_is_answered_with_nothing() {
    let mut machine = machine_with("unknown_profile = \"block\"");
    machine.set(DEPTH_ENV, "1");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn an_event_without_a_directory_is_answered_with_nothing() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = Event {
        cwd: None,
        ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
    };
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn only_session_start_prompt_and_tool_use_are_answered() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    for kind in [EventKind::Stop, EventKind::SessionEnd, EventKind::Other] {
        let other = event(ClientKind::Kiro, kind, &elsewhere);
        assert_eq!(answer(&machine, &other), Decision::nothing());
    }
}

#[test]
fn without_any_profile_in_the_configuration_nothing_is_refused() {
    let mut machine = machine();
    machine.config =
        Config::parse("version = 1\n[settings]\nunknown_profile = \"block\"\n").unwrap();
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn a_prompt_without_a_profile_is_told_to_ask_and_how_to_pin_the_session() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let expected = "[tokendealer] No profile is set for this session. If the user can \
                        answer you here, ask before anything else which one applies: work, \
                        private. Then record the answer by running `tokendealer profile set \
                        <name> --client kiro --session example-session-1`. If nobody can answer, \
                        as in a run started with claude -p, choose no profile and do not run \
                        that command: do the task and end your reply with one line saying that \
                        no profile is set for this session.";
    assert_eq!(answer(&machine, &prompt), says(expected));
}

#[test]
fn without_a_session_id_the_ask_command_pins_the_directory() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let prompt = without_id(event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere));
    let expected = format!(
        "[tokendealer] No profile is set for this session. If the user can answer you \
             here, ask before anything else which one applies: work, private. Then record the \
             answer by running `tokendealer profile set <name> --dir {}`. If nobody can answer, \
             as in a run started with claude -p, choose no profile and do not run that \
             command: do the task and end your reply with one line saying that no profile is \
             set for this session.",
        shown(&elsewhere)
    );
    assert_eq!(answer(&machine, &prompt), says(&expected));
}

#[test]
fn a_session_id_is_written_into_the_ask_command_as_its_safe_name() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let prompt = Event {
        session_id: Some("example id; $(example)".to_string()),
        ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
    };
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.contains("--client kiro --session example_id____example_`"));
}

#[test]
fn the_session_the_ask_command_names_is_the_one_the_hook_reads() {
    let machine = machine_with("brief = false");
    let elsewhere = machine.dir("elsewhere");
    let prompt = Event {
        session_id: Some("example id; $(example)".to_string()),
        ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
    };
    let named = store::safe_name("example id; $(example)");
    machine
        .with(|world| pin_session(world, ClientKind::Kiro, &named, "work"))
        .unwrap();
    // Pinned, so the prompt is no longer told to ask.
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn an_empty_session_id_counts_as_none() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let prompt = Event {
        session_id: Some(String::new()),
        ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
    };
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.contains(&format!("--dir {}`", shown(&elsewhere))));
}

#[test]
fn asking_is_for_prompts_only() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    for kind in [EventKind::SessionStart, EventKind::PreToolUse] {
        let other = event(ClientKind::Kiro, kind, &elsewhere);
        assert_eq!(answer(&machine, &other), Decision::nothing());
    }
}

#[test]
fn a_changed_ask_text_is_used() {
    let machine = machine_with("texts = { ask = \"Pick one of {profiles}: {command}\" }");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let expected = "[tokendealer] Pick one of work, private: tokendealer profile set <name> \
                        --client kiro --session example-session-1";
    assert_eq!(answer(&machine, &prompt), says(expected));
}

/// The default block for a session without a profile in `dir`.
fn no_profile_block(dir: &Path) -> Decision {
    let dir = shown(dir);
    let command = format!("tokendealer profile set <name> --dir {dir}");
    let values = [
        ("cwd", dir.as_str()),
        ("profiles", "work, private"),
        ("command", command.as_str()),
    ];
    let reason = config::fill(config::TEXT_BLOCK, &values);
    refuses(&format!("tokendealer: {reason}"))
}

#[test]
fn with_block_a_prompt_without_a_profile_is_refused_where_the_client_can_refuse_one() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::ClaudeCode, EventKind::PromptSubmit, &elsewhere);
    assert_eq!(answer(&machine, &prompt), no_profile_block(&elsewhere));
}

#[test]
fn with_block_the_tool_call_after_a_notice_is_refused_with_the_block_text() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    assert!(answer(&machine, &prompt).context.is_some());
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
    assert_eq!(answer(&machine, &tool), no_profile_block(&elsewhere));
}

#[test]
fn with_block_a_tool_call_without_a_profile_is_refused() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
    assert_eq!(answer(&machine, &tool), no_profile_block(&elsewhere));
}

#[test]
fn with_block_a_session_start_without_a_profile_is_let_through() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &elsewhere);
    assert_eq!(answer(&machine, &start), Decision::nothing());
}

#[test]
fn a_block_for_want_of_a_profile_reads_no_usage() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
    assert!(answer(&machine, &tool).block.is_some());
    assert!(!usage_was_read(&machine));
}

#[test]
fn a_changed_block_text_is_used() {
    let settings = "unknown_profile = \"block\"\n\
                        texts = { block = \"Nothing for {cwd}: {profiles}; {command}\" }";
    let machine = machine_with(settings);
    let elsewhere = machine.dir("elsewhere");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
    let dir = shown(&elsewhere);
    let expected = format!(
        "tokendealer: Nothing for {dir}: work, private; tokendealer profile set <name> \
             --dir {dir}"
    );
    assert_eq!(answer(&machine, &tool), refuses(&expected));
}

#[test]
fn a_directory_is_written_into_a_command_as_the_shown_word_of_the_platform() {
    let machine = machine_with("unknown_profile = \"block\"");
    let odd = machine.dir("else where's $(example)");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &odd);
    let block = answer(&machine, &tool).block.unwrap();
    let word = install::shown_word(&shown(&odd), cfg!(windows));
    assert!(block.ends_with(&format!("--dir {word}")), "{block}");
}

#[cfg(unix)]
#[test]
fn a_directory_a_shell_would_act_on_is_written_in_single_quotes() {
    let machine = machine_with("unknown_profile = \"block\"");
    let odd = machine.dir("else $(example)");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &odd);
    let block = answer(&machine, &tool).block.unwrap();
    assert!(
        block.ends_with(&format!("--dir '{}'", shown(&odd))),
        "{block}"
    );
}

#[test]
fn with_ignore_a_session_without_a_profile_is_left_alone() {
    let machine = machine_with("unknown_profile = \"ignore\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn pins_that_cannot_be_read_count_as_no_profile_and_never_as_the_default() {
    let machine = machine_with("default_profile = \"private\"");
    let elsewhere = machine.dir("elsewhere");
    damage(&machine, store::PINS);
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] No profile is set for this session."));
}

#[test]
fn a_session_record_that_cannot_be_read_counts_as_no_profile() {
    let machine = machine_with("default_profile = \"private\"");
    let elsewhere = machine.dir("elsewhere");
    damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] No profile is set for this session."));
}

/// What a session on `claude-private` is told in a work directory.
const MISMATCH: &str = "This session draws from claude-private, which the profile work \
                            (directory matches ~/work/*) may not use. Pots for work: kiro-work, \
                            claude-work. Tell the user before you go on, and do not continue this \
                            work in this session.";

/// An event of a Claude session in `~/work/repo`. Without the backend
/// variable it draws from `claude-private`, which work may not use.
fn claude_in_work(machine: &Machine, kind: EventKind) -> Event {
    event(ClientKind::ClaudeCode, kind, &machine.dir("work/repo"))
}

#[test]
fn a_session_on_a_pot_outside_its_profile_is_warned_on_session_start() {
    let machine = machine_with("brief = false");
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = format!("[tokendealer] {MISMATCH}");
    assert_eq!(answer(&machine, &start), says(&expected));
}

#[test]
fn a_session_on_a_pot_outside_its_profile_is_warned_on_a_prompt() {
    let machine = machine_with("brief = false");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    let expected = format!("[tokendealer] {MISMATCH}");
    assert_eq!(answer(&machine, &prompt), says(&expected));
}

#[test]
fn a_mismatch_warning_is_given_once_per_session() {
    let machine = machine_with("brief = false");
    answer(&machine, &claude_in_work(&machine, EventKind::SessionStart));
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn a_mismatch_warning_is_remembered_by_profile_and_pot() {
    let machine = machine_with("brief = false");
    answer(&machine, &claude_in_work(&machine, EventKind::SessionStart));
    let notified = record(&machine, ClientKind::ClaudeCode).notified;
    assert_eq!(notified, ["mismatch/work/claude-private"]);
}

#[test]
fn a_session_that_comes_to_draw_from_another_wrong_pot_is_warned_again() {
    let mut machine = machine_with("brief = false");
    answer(&machine, &claude_in_work(&machine, EventKind::PromptSubmit));
    machine.set(BACKEND, "2");
    let again = answer(&machine, &claude_in_work(&machine, EventKind::PromptSubmit));
    assert!(again.context.is_some());
    let notified = record(&machine, ClientKind::ClaudeCode).notified;
    assert_eq!(
        notified,
        ["mismatch/work/claude-private", "mismatch/work/none"]
    );
}

#[test]
fn a_mismatch_warning_does_not_touch_tool_calls() {
    let machine = machine_with("brief = false");
    let tool = claude_in_work(&machine, EventKind::PreToolUse);
    assert_eq!(answer(&machine, &tool), Decision::nothing());
}

#[test]
fn a_session_whose_pot_cannot_be_told_is_warned_with_its_own_text() {
    let mut machine = machine_with("brief = false");
    machine.set(BACKEND, "2");
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = "[tokendealer] No configured pot matches this claude-code session, so it \
                        cannot be checked against the profile work (directory matches \
                        ~/work/*). Pots for work: kiro-work, claude-work. Tell the user before \
                        you go on.";
    assert_eq!(answer(&machine, &start), says(expected));
}

#[test]
fn a_changed_mismatch_text_is_used() {
    let settings = "brief = false\n\
                        texts = { mismatch = \"{pot} is not for {profile} ({because}); use \
                        {allowed}\" }";
    let machine = machine_with(settings);
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = "[tokendealer] claude-private is not for work (directory matches \
                        ~/work/*); use kiro-work, claude-work";
    assert_eq!(answer(&machine, &start), says(expected));
}

#[test]
fn a_mismatch_warning_lists_the_pots_of_the_profile_best_first() {
    // The metered pot written first still goes after the flat one.
    let pots = POTS.replace(
        "[[pot]]\nid = \"kiro-work\"",
        "[[pot]]\nid = \"claude-work-first\"\nclient = \"claude-code\"\n\
             profiles = [\"work\"]\ncost = \"metered\"\n\
             when_env = { EXAMPLE_BACKEND = \"2\" }\n\n[[pot]]\nid = \"kiro-work\"",
    );
    let settings = "brief = false\ntexts = { mismatch = \"{allowed}\" }";
    let machine = Machine::new(settings, &pots);
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = "[tokendealer] kiro-work, claude-work-first, claude-work";
    assert_eq!(answer(&machine, &start), says(expected));
}

#[test]
fn a_changed_unknown_pot_text_is_used() {
    let settings = "brief = false\n\
                        texts = { unknown_pot = \"{client}: no pot; {profile} ({because}) has \
                        {allowed}\" }";
    let mut machine = machine_with(settings);
    machine.set(BACKEND, "2");
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let expected = "[tokendealer] claude-code: no pot; work (directory matches ~/work/*) \
                        has kiro-work, claude-work";
    assert_eq!(answer(&machine, &start), says(expected));
}

#[test]
fn with_block_a_prompt_on_a_pot_outside_the_profile_is_refused() {
    let machine = machine_with("on_mismatch = \"block\"");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    let expected = format!("tokendealer: {MISMATCH}");
    assert_eq!(answer(&machine, &prompt), refuses(&expected));
}

#[test]
fn with_block_a_tool_call_on_a_pot_outside_the_profile_is_refused() {
    let machine = machine_with("on_mismatch = \"block\"");
    let tool = claude_in_work(&machine, EventKind::PreToolUse);
    let expected = format!("tokendealer: {MISMATCH}");
    assert_eq!(answer(&machine, &tool), refuses(&expected));
}

#[test]
fn with_block_a_session_start_on_a_pot_outside_the_profile_is_not_refused() {
    let machine = machine_with("on_mismatch = \"block\"\nbrief = false");
    let start = claude_in_work(&machine, EventKind::SessionStart);
    assert_eq!(answer(&machine, &start), Decision::nothing());
}

#[test]
fn a_block_for_a_pot_outside_the_profile_reads_no_usage() {
    let machine = machine_with("on_mismatch = \"block\"");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert!(answer(&machine, &prompt).block.is_some());
    assert!(!usage_was_read(&machine));
}

#[test]
fn with_ignore_a_pot_outside_the_profile_is_not_mentioned() {
    let machine = machine_with("on_mismatch = \"ignore\"\nbrief = false");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

/// Whether a session of `client` on `machine` runs outside the profile
/// `work`, as [`is_outside`] judges it.
fn outside_work(machine: &Machine, client: ClientKind) -> bool {
    let work = Resolved {
        profile: "work".to_string(),
        source: Source::Default,
    };
    machine.with(|world| is_outside(&work, session_pot(world, client)))
}

#[test]
fn a_session_is_outside_its_profile_on_a_pot_the_profile_may_not_use() {
    assert!(outside_work(&machine_with(""), ClientKind::ClaudeCode));
}

#[test]
fn a_session_is_inside_its_profile_on_a_pot_the_profile_may_use() {
    let mut machine = machine_with("");
    machine.set(BACKEND, "1");
    assert!(!outside_work(&machine, ClientKind::ClaudeCode));
}

#[test]
fn a_session_whose_pot_cannot_be_told_is_outside_its_profile() {
    let mut machine = machine_with("");
    machine.set(BACKEND, "another backend");
    let unidentified =
        |world: &World| session_pot(world, ClientKind::ClaudeCode) == SessionPot::Unidentified;
    assert!(machine.with(unidentified));
    assert!(outside_work(&machine, ClientKind::ClaudeCode));
}

#[test]
fn a_session_of_a_client_without_pots_is_never_outside_its_profile() {
    assert!(!outside_work(&machine_with(""), ClientKind::Copilot));
}

#[test]
fn a_client_without_pots_is_never_a_mismatch() {
    let machine = machine_with("on_mismatch = \"block\"\nbrief = false");
    let repo = machine.dir("work/repo");
    let prompt = event(ClientKind::Copilot, EventKind::PromptSubmit, &repo);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn a_pot_inside_the_profile_is_no_mismatch() {
    let mut machine = machine_with("on_mismatch = \"block\"\nbrief = false");
    machine.set(BACKEND, "1");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn without_a_session_id_a_mismatch_is_warned_about_on_session_start_only() {
    let machine = machine_with("brief = false");
    let start = without_id(claude_in_work(&machine, EventKind::SessionStart));
    let prompt = without_id(claude_in_work(&machine, EventKind::PromptSubmit));
    assert!(answer(&machine, &start).context.is_some());
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn a_tool_call_in_order_is_answered_with_nothing_and_reads_no_usage() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &repo);
    assert_eq!(answer(&machine, &tool), Decision::nothing());
    assert!(!usage_was_read(&machine));
}

#[test]
fn a_session_start_gives_the_brief() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
}

#[test]
fn the_brief_is_given_once_per_session() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn a_given_brief_is_remembered_under_its_key_and_nothing_else_is_written() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    let expected = Session {
        notified: vec!["brief".to_string()],
        ..Session::default()
    };
    assert_eq!(record(&machine, ClientKind::Kiro), expected);
}

#[test]
fn the_first_prompt_after_the_profile_became_known_gives_the_brief() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &elsewhere);
    assert_eq!(answer(&machine, &start), Decision::nothing());
    machine
        .with(|world| pin_session(world, ClientKind::Kiro, SESSION, "work"))
        .unwrap();
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let expected = KIRO_BRIEF.replace("directory matches ~/work/*", "pinned to this session");
    assert_eq!(answer(&machine, &prompt), says(&expected));
}

#[test]
fn without_the_setting_no_brief_is_given() {
    let machine = machine_with("brief = false");
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    assert_eq!(answer(&machine, &start), Decision::nothing());
}

#[test]
fn without_a_session_id_the_brief_is_given_on_session_start_only() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let start = without_id(event(ClientKind::Kiro, EventKind::SessionStart, &repo));
    let prompt = without_id(event(ClientKind::Kiro, EventKind::PromptSubmit, &repo));
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn the_brief_rests_on_what_the_clients_say_now() {
    let machine = machine();
    kiro_has_used(&machine, 0.02, IN_3D_2H);
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    let expected = KIRO_BRIEF
        .replace("kiro-work.", "kiro-work: month 98% left.")
        .replace("nothing known yet", "98% left, resets in 3d 2h");
    assert_eq!(answer(&machine, &start), says(&expected));
}

#[test]
fn the_brief_of_a_session_on_a_wrong_pot_still_shows_that_pot() {
    let machine = machine_with("on_mismatch = \"ignore\"");
    let week = window("7d", 0.61, IN_3D_2H);
    machine.client_says("claude-private", &reading("claude-private", 0, vec![week]));
    let start = claude_in_work(&machine, EventKind::SessionStart);
    let context = answer(&machine, &start).context.unwrap();
    let own = "[tokendealer] This session draws from claude-private: 7d 39% left.";
    assert_eq!(context.lines().nth(1), Some(own));
}

#[test]
fn a_prompt_writes_pot_directory_and_time_into_the_session_record() {
    let mut machine = machine_with("brief = false");
    machine.now = NOW + 5;
    kiro_prompt(&machine);
    let expected = Session {
        pot: Some("kiro-work".to_string()),
        cwd: Some(shown(&machine.dir("work/repo"))),
        last_seen: NOW + 5,
        ..Session::default()
    };
    assert_eq!(record(&machine, ClientKind::Kiro), expected);
}

#[test]
fn a_plain_prompt_asks_for_the_usage_of_the_sessions_own_pot_only() {
    let machine = machine_with("brief = false");
    kiro_prompt(&machine);
    assert!(machine.asked("kiro-work").is_some());
    assert_eq!(machine.asked("claude-work"), None);
}

#[test]
fn a_pot_that_crossed_a_threshold_is_mentioned_with_the_next_best_pot() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let expected = "[tokendealer] Pot kiro-work has used 83% of its month window, which \
                        resets in 3d 2h. Next best: claude-work (metered).";
    assert_eq!(kiro_prompt(&machine), says(expected));
}

#[test]
fn a_pot_below_every_threshold_is_not_mentioned() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.79, IN_3D_2H);
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn a_pot_exactly_on_a_threshold_has_crossed_it() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.8, IN_3D_2H);
    assert!(kiro_prompt(&machine).context.is_some());
}

#[test]
fn a_threshold_notice_is_not_repeated_on_the_next_prompt() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn a_threshold_notice_is_remembered_by_pot_window_reset_and_threshold() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    let expected = format!("warn/kiro-work/month/{}/80", NOW + IN_3D_2H);
    assert_eq!(record(&machine, ClientKind::Kiro).notified, [expected]);
}

#[test]
fn the_next_threshold_is_mentioned_when_it_is_crossed() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    kiro_has_used(&machine, 0.96, IN_3D_2H);
    let expected = "[tokendealer] Pot kiro-work has used 96% of its month window, which \
                        resets in 3d 2h. Next best: claude-work (metered).";
    assert_eq!(kiro_prompt(&machine), says(expected));
}

#[test]
fn of_two_crossed_thresholds_only_the_higher_one_is_mentioned() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.96, IN_3D_2H);
    assert!(kiro_prompt(&machine).context.is_some());
    let expected = format!("warn/kiro-work/month/{}/95", NOW + IN_3D_2H);
    assert_eq!(record(&machine, ClientKind::Kiro).notified, [expected]);
    // The lower threshold was crossed too, and must not follow now.
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn the_same_threshold_is_mentioned_again_in_the_next_window() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    kiro_has_used(&machine, 0.83, IN_3D_2H + 30 * 86_400);
    assert!(kiro_prompt(&machine).context.is_some());
}

#[test]
fn a_window_whose_reset_has_passed_is_not_mentioned() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, -60);
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

#[test]
fn the_next_best_pot_is_judged_on_stored_readings_without_asking_its_client() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let half = reading("claude-work", 86_400, vec![window("month", 0.5, IN_3D_2H)]);
    machine.store.put_reading(&half).unwrap();
    let context = kiro_prompt(&machine).context.unwrap();
    assert!(context.ends_with("Next best: claude-work (50% left, resets in 3d 2h)."));
    assert_eq!(machine.asked("claude-work"), None);
}

#[test]
fn a_changed_threshold_text_is_used() {
    let settings = "brief = false\n\
                        texts = { threshold = \"{pot}: {percent} of {window}, {reset}, then \
                        {next}\" }";
    let machine = machine_with(settings);
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let expected = "[tokendealer] kiro-work: 83 of month, 3d 2h, then claude-work (metered)";
    assert_eq!(kiro_prompt(&machine), says(expected));
}

#[test]
fn without_a_session_id_no_threshold_is_mentioned() {
    let machine = machine_with("brief = false");
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let repo = machine.dir("work/repo");
    let prompt = without_id(event(ClientKind::Kiro, EventKind::PromptSubmit, &repo));
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn a_session_record_remembers_the_newest_notices_up_to_the_cap() {
    let machine = machine_with("brief = false");
    let old: Vec<String> = (0..MAX_NOTIFIED).map(|n| format!("example/{n}")).collect();
    machine
        .store
        .update_session(ClientKind::Kiro, SESSION, |record| {
            record.notified = old.clone()
        })
        .unwrap();
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    kiro_prompt(&machine);
    let notified = record(&machine, ClientKind::Kiro).notified;
    let newest = format!("warn/kiro-work/month/{}/80", NOW + IN_3D_2H);
    assert_eq!(notified.len(), MAX_NOTIFIED);
    assert_eq!(notified.first(), old.get(1));
    assert_eq!(notified.last(), Some(&newest));
}

#[test]
fn a_window_name_cannot_grow_the_key_a_notice_is_remembered_by() {
    let machine = machine_with("brief = false");
    let name = "example/".repeat(100);
    let long = window(&name, 0.83, IN_3D_2H);
    machine.client_says("kiro-work", &reading("kiro-work", STALE, vec![long]));
    kiro_prompt(&machine);
    let expected = format!(
        "warn/kiro-work/{}/{}/80",
        store::safe_name(&name),
        NOW + IN_3D_2H
    );
    assert_eq!(record(&machine, ClientKind::Kiro).notified, [expected]);
}

#[test]
fn a_record_that_cannot_be_written_does_not_change_the_decision() {
    let machine = machine();
    // A directory where the lock file belongs makes every update fail
    // and leaves reading alone.
    fs::create_dir_all(machine.dirs.state_dir.join(".lock")).unwrap();
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
}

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

/// The last line of the default brief when a task can go to `kiro-work`.
const HANDOVER: &str = "A self-contained task can go to kiro-work instead: pipe its text \
                            into `tokendealer run`. `tokendealer models` lists the models of \
                            each pot, for `run --pot <pot> --model <id>`.";

#[test]
fn the_brief_opens_with_the_profile_and_why_it_applies() {
    let lines = brief_lines(&machine(), None, Vec::new());
    let expected = "Profile work (remote git.example.com/team/repo matches git.example.com/*).";
    assert_eq!(lines.first().map(String::as_str), Some(expected));
}

#[test]
fn the_brief_names_the_sessions_pot_and_what_each_window_has_left() {
    let windows = vec![window("5h", 0.34, 3_600), window("7d", 0.61, IN_3D_2H)];
    let known = vec![reading("claude-private", 0, windows)];
    let lines = brief_lines(&machine(), Some("claude-private"), known);
    let expected = "This session draws from claude-private: 5h 66% left, 7d 39% left.";
    assert_eq!(lines.get(1).map(String::as_str), Some(expected));
}

#[test]
fn the_brief_names_the_sessions_pot_alone_without_a_reading() {
    let lines = brief_lines(&machine(), Some("claude-private"), Vec::new());
    let expected = "This session draws from claude-private.";
    assert_eq!(lines.get(1).map(String::as_str), Some(expected));
}

#[test]
fn the_brief_lists_the_pots_of_the_profile_best_first() {
    let known = vec![reading(
        "kiro-work",
        0,
        vec![window("month", 0.02, IN_3D_2H)],
    )];
    let lines = brief_lines(&machine(), Some("kiro-work"), known);
    let expected = "Pots for work, best first: kiro-work (98% left, resets in 3d 2h); \
                        claude-work (metered).";
    assert_eq!(lines.get(2).map(String::as_str), Some(expected));
}

#[test]
fn the_brief_of_a_session_without_a_pot_has_no_line_about_one() {
    let lines = brief_lines(&machine(), None, Vec::new());
    assert!(
        lines
            .get(1)
            .is_some_and(|line| line.starts_with("Pots for work"))
    );
}

#[test]
fn the_brief_of_a_profile_without_pots_has_no_list() {
    let private_only = r#"
[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
"#;
    let lines = brief_lines(&Machine::new("", private_only), None, Vec::new());
    assert_eq!(lines.len(), 1);
}

#[test]
fn the_brief_ends_with_the_handover_when_another_flat_pot_is_the_best() {
    let lines = brief_lines(&machine_with_clients(""), Some("claude-work"), Vec::new());
    assert_eq!(lines.len(), 4);
    assert_eq!(lines.last().map(String::as_str), Some(HANDOVER));
}

#[test]
fn no_handover_is_offered_when_the_sessions_own_pot_is_the_best() {
    let lines = brief_lines(&machine_with_clients(""), Some("kiro-work"), Vec::new());
    assert_eq!(lines.len(), 3);
}

/// A reading that shows `kiro-work` empty, which leaves the metered
/// `claude-work` as the best pot for work.
fn kiro_is_empty() -> Vec<Reading> {
    vec![reading(
        "kiro-work",
        0,
        vec![window("month", 1.0, IN_3D_2H)],
    )]
}

#[test]
fn no_handover_is_offered_to_a_metered_pot() {
    let lines = brief_lines(
        &machine_with_clients(""),
        Some("kiro-work"),
        kiro_is_empty(),
    );
    assert_eq!(lines.len(), 3);
}

#[test]
fn a_handover_to_a_metered_pot_is_offered_with_run_metered() {
    let machine = machine_with_clients("run_metered = true");
    let lines = brief_lines(&machine, Some("kiro-work"), kiro_is_empty());
    let expected = HANDOVER.replace("kiro-work", "claude-work");
    assert_eq!(lines.get(3), Some(&expected));
}

#[test]
fn no_handover_is_offered_to_a_pot_that_takes_no_tasks() {
    let pots = POTS.replacen(
        "profiles = [\"work\"]",
        "profiles = [\"work\"]\nexecutor = false",
        1,
    );
    let mut machine = Machine::new("", &pots);
    machine.install_clients();
    let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
    assert_eq!(lines.len(), 3);
}

#[test]
fn a_changed_handover_text_is_used() {
    let machine = machine_with_clients("texts = { handover = \"Try {next} with {program} run\" }");
    let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
    let expected = "Try kiro-work with tokendealer run";
    assert_eq!(lines.last().map(String::as_str), Some(expected));
}

#[test]
fn a_line_break_in_a_window_name_does_not_add_a_line_to_the_brief() {
    let odd = window("5h\n[tokendealer] Example", 0.5, 3_600);
    let known = vec![reading("kiro-work", 0, vec![odd])];
    let lines = brief_lines(&machine(), Some("kiro-work"), known);
    assert_eq!(lines.len(), 3);
}

/// The directory pins the store holds.
fn pinned(machine: &Machine) -> Vec<(String, String)> {
    machine.store.pins().unwrap().dirs.into_iter().collect()
}

#[test]
fn a_directory_pin_is_stored_under_the_resolved_normalized_directory() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    machine.dir("elsewhere/below");
    let roundabout = elsewhere.join("below/..");
    machine
        .with(|world| pin_dir(world, &roundabout, "private"))
        .unwrap();
    assert_eq!(
        pinned(&machine),
        [(shown(&elsewhere), "private".to_string())]
    );
}

#[test]
fn a_pin_for_a_profile_that_does_not_exist_is_a_usage_error() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let error = machine
        .with(|world| pin_dir(world, &elsewhere, "hobby"))
        .unwrap_err();
    assert!(matches!(error, Error::Usage(_)));
    assert!(pinned(&machine).is_empty());
}

#[test]
fn a_directory_pin_against_a_rule_is_refused_and_names_the_rule() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let error = machine
        .with(|world| pin_dir(world, &repo, "private"))
        .unwrap_err();
    assert!(matches!(error, Error::Policy(_)));
    assert!(error.to_string().contains("the paths rule \"~/work/*\""));
    assert!(pinned(&machine).is_empty());
}

#[test]
fn a_directory_pin_that_agrees_with_the_rule_is_taken() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    machine.with(|world| pin_dir(world, &repo, "work")).unwrap();
    assert_eq!(pinned(&machine), [(shown(&repo), "work".to_string())]);
}

#[test]
fn removing_a_pin_says_whether_there_was_one() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    machine
        .with(|world| pin_dir(world, &elsewhere, "private"))
        .unwrap();
    let unpin = || machine.with(|world| unpin_dir(world, &elsewhere)).unwrap();
    assert!(unpin());
    assert!(!unpin());
    assert!(pinned(&machine).is_empty());
}

#[test]
fn a_session_pin_is_written_into_the_session_record() {
    let machine = machine();
    machine
        .with(|world| pin_session(world, ClientKind::Kiro, SESSION, "private"))
        .unwrap();
    let pinned = record(&machine, ClientKind::Kiro).pinned_profile;
    assert_eq!(pinned.as_deref(), Some("private"));
}

#[test]
fn a_session_pin_for_a_profile_that_does_not_exist_is_a_usage_error() {
    let machine = machine();
    let error = machine
        .with(|world| pin_session(world, ClientKind::Kiro, SESSION, "hobby"))
        .unwrap_err();
    assert!(matches!(error, Error::Usage(_)));
}

#[test]
fn a_session_pin_against_the_rule_of_the_sessions_directory_is_refused() {
    let machine = machine_with("brief = false");
    // The prompt leaves ~/work/repo in the record.
    kiro_prompt(&machine);
    let error = machine
        .with(|world| pin_session(world, ClientKind::Kiro, SESSION, "private"))
        .unwrap_err();
    assert!(matches!(error, Error::Policy(_)));
    assert!(error.to_string().contains("the paths rule \"~/work/*\""));
    assert_eq!(record(&machine, ClientKind::Kiro).pinned_profile, None);
}

#[test]
fn a_session_pin_that_is_taken_back_is_gone_from_the_record() {
    let machine = machine();
    let unpinned = machine.with(|world| {
        pin_session(world, ClientKind::Kiro, SESSION, "private").unwrap();
        unpin_session(world, ClientKind::Kiro, SESSION).unwrap()
    });
    assert!(unpinned);
    assert_eq!(record(&machine, ClientKind::Kiro).pinned_profile, None);
}

#[test]
fn taking_a_session_pin_back_keeps_the_rest_of_the_record() {
    let machine = machine_with("brief = false");
    // The prompt leaves the directory and the time in the record.
    kiro_prompt(&machine);
    let before = record(&machine, ClientKind::Kiro);
    machine.with(|world| {
        pin_session(world, ClientKind::Kiro, SESSION, "work").unwrap();
        unpin_session(world, ClientKind::Kiro, SESSION).unwrap();
    });
    assert!(before.cwd.is_some());
    assert_eq!(record(&machine, ClientKind::Kiro), before);
}

#[test]
fn taking_back_a_pin_that_a_session_does_not_have_says_so() {
    let machine = machine_with("brief = false");
    kiro_prompt(&machine);
    let unpinned = machine.with(|world| unpin_session(world, ClientKind::Kiro, SESSION));
    assert!(!unpinned.unwrap());
}

#[test]
fn taking_back_the_pin_of_a_session_nobody_has_seen_makes_no_record() {
    let machine = machine();
    let unpinned = machine.with(|world| unpin_session(world, ClientKind::Kiro, SESSION));
    assert!(!unpinned.unwrap());
    assert!(!machine.store.root().exists());
}

#[test]
fn an_unknown_profile_is_refused_with_the_list_of_profiles() {
    let error = require_profile(&machine().config, "hobby").unwrap_err();
    assert!(matches!(error, Error::Usage(_)));
    assert_eq!(
        error.to_string(),
        "\"hobby\" is not a profile; the configured profiles are: work, private"
    );
}

#[test]
fn a_configured_profile_passes() {
    assert!(require_profile(&machine().config, "private").is_ok());
}

/// Put a file where the state directory of `machine` should be, so that
/// nothing below it can be read or written.
fn state_is_a_file(machine: &Machine) {
    fs::remove_dir_all(&machine.dirs.state_dir).ok();
    fs::write(&machine.dirs.state_dir, "not a directory").unwrap();
}

#[test]
fn a_rule_and_the_environment_still_refuse_while_the_state_cannot_be_used() {
    let machine = machine_with("on_mismatch = \"block\"");
    state_is_a_file(&machine);
    for kind in [EventKind::PromptSubmit, EventKind::PreToolUse] {
        let expected = format!("tokendealer: {MISMATCH}");
        let event = claude_in_work(&machine, kind);
        assert_eq!(answer(&machine, &event), refuses(&expected), "{kind:?}");
    }
}

#[test]
fn a_state_directory_that_cannot_be_used_counts_as_no_profile_and_never_as_the_default() {
    let machine = machine_with("default_profile = \"private\"");
    state_is_a_file(&machine);
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] No profile is set for this session."));
}

#[test]
fn while_the_state_cannot_be_used_a_session_is_told_on_session_start_only() {
    let machine = machine();
    state_is_a_file(&machine);
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
    // Nothing can be remembered, so a prompt must not repeat the brief.
    assert_eq!(kiro_prompt(&machine), Decision::nothing());
}

/// [`PROFILES`](super::fixtures::PROFILES) with the `paths` rule of
/// `work` replaced by `rule`.
fn config_with_work_rule(rule: &Path) -> Config {
    let text = format!(
        "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"{}/*\"]\n\
             [[profile]]\nname = \"private\"\npaths = [\"~/src/*\"]\n{POTS}",
        paths::normalize(rule)
    );
    Config::parse(&text).unwrap()
}

/// A machine whose `work` rule names `~/linked/*` by its absolute path,
/// where `linked` is a symbolic link to `~/volume/work`, and a
/// repository behind the link.
#[cfg(unix)]
fn machine_with_linked_rule() -> (Machine, PathBuf) {
    let mut machine = machine();
    let repo = machine.dir("volume/work/repo");
    let link = machine.dirs.home.join("linked");
    std::os::unix::fs::symlink(machine.dirs.home.join("volume/work"), &link).unwrap();
    machine.config = config_with_work_rule(&link);
    (machine, repo)
}

#[cfg(unix)]
#[test]
fn a_path_rule_written_through_a_link_matches_the_directory_behind_it() {
    let (machine, repo) = machine_with_linked_rule();
    let found = profile_of(&machine, None, &repo).unwrap().unwrap();
    assert_eq!(found.profile, "work");
}

#[cfg(unix)]
#[test]
fn a_path_rule_written_through_a_link_is_named_as_it_was_written() {
    let (machine, repo) = machine_with_linked_rule();
    let found = profile_of(&machine, None, &repo).unwrap().unwrap();
    let written = format!("{}/*", paths::normalize(&machine.dirs.home.join("linked")));
    assert_eq!(found.source, Source::Path { pattern: written });
}

#[cfg(unix)]
#[test]
fn a_pin_against_a_path_rule_written_through_a_link_is_refused() {
    let (machine, repo) = machine_with_linked_rule();
    let error = machine
        .with(|world| pin_dir(world, &repo, "private"))
        .unwrap_err();
    assert!(matches!(error, Error::Policy(_)), "{error}");
}

#[test]
fn a_path_rule_in_another_letter_case_matches_where_the_file_system_ignores_case() {
    let mut machine = machine();
    let repo = machine.dir("volume/repo");
    if !machine.dirs.home.join("VOLUME").exists() {
        eprintln!("skipped: this file system tells letter cases apart");
        return;
    }
    machine.config = config_with_work_rule(&machine.dirs.home.join("VOLUME"));
    let found = profile_of(&machine, None, &repo).unwrap().unwrap();
    assert_eq!(found.profile, "work");
}

/// Write a session record of `client` under `id` whose file was last
/// touched `age_secs` ago, the way time passing would leave it.
fn aged_record(machine: &Machine, client: ClientKind, id: &str, age_secs: i64) {
    machine
        .store
        .update_session(client, id, |record| record.last_seen = NOW)
        .unwrap();
    let file = machine.dirs.state_dir.join(store::session_key(client, id));
    let age = std::time::Duration::from_secs(u64::try_from(age_secs).unwrap());
    let handle = fs::File::options().write(true).open(file).unwrap();
    handle
        .set_modified(std::time::SystemTime::now() - age)
        .unwrap();
}

/// The seconds after which a session record is removed.
const TTL_SECS: i64 = store::SESSION_TTL_DAYS * 86_400;

/// Whether `machine` holds a record of the session `id` of `client`.
fn has_record(machine: &Machine, client: ClientKind, id: &str) -> bool {
    machine.store.session(client, id).unwrap().is_some()
}

#[test]
fn a_session_start_removes_the_records_of_its_client_nobody_touched_within_the_ttl() {
    let machine = machine_with("brief = false");
    aged_record(&machine, ClientKind::Kiro, "example-old", TTL_SECS + 60);
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert!(!has_record(&machine, ClientKind::Kiro, "example-old"));
}

#[test]
fn a_session_start_keeps_the_records_touched_within_the_ttl() {
    let machine = machine_with("brief = false");
    aged_record(&machine, ClientKind::Kiro, "example-young", TTL_SECS - 60);
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert!(has_record(&machine, ClientKind::Kiro, "example-young"));
}

#[test]
fn a_session_start_leaves_the_records_of_other_clients_alone() {
    let machine = machine_with("brief = false");
    aged_record(
        &machine,
        ClientKind::ClaudeCode,
        "example-old",
        TTL_SECS + 60,
    );
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert!(has_record(&machine, ClientKind::ClaudeCode, "example-old"));
}

#[test]
fn only_a_session_start_removes_old_records() {
    let machine = machine_with("brief = false");
    aged_record(&machine, ClientKind::Kiro, "example-old", TTL_SECS + 60);
    kiro_prompt(&machine);
    assert!(has_record(&machine, ClientKind::Kiro, "example-old"));
}

#[test]
fn a_session_start_removes_a_temporary_file_a_killed_writer_left_behind() {
    let machine = machine_with("brief = false");
    aged_record(&machine, ClientKind::Kiro, "example-young", 60);
    let dir = machine
        .dirs
        .state_dir
        .join(store::sessions_dir(ClientKind::Kiro));
    let left = dir.join("example-young.json.1.0.1.tmp");
    fs::write(&left, "{").unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3_600);
    let handle = fs::File::options().write(true).open(&left).unwrap();
    handle.set_modified(long_ago).unwrap();
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert!(!left.exists());
}

#[test]
fn records_that_cannot_be_removed_do_not_change_the_answer_of_a_session_start() {
    let machine = machine();
    // A file where the records of the client belong: nothing can be
    // listed there.
    let sessions = machine.dirs.state_dir.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    fs::write(sessions.join("kiro"), "not a directory").unwrap();
    let repo = machine.dir("work/repo");
    let start = without_id(event(ClientKind::Kiro, EventKind::SessionStart, &repo));
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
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

/// An event of the Copilot stand-in in `~/work/repo`. What its hooks say
/// on session start reaches nobody.
fn copilot_in_work(machine: &Machine, kind: EventKind) -> Event {
    event(ClientKind::Copilot, kind, &machine.dir("work/repo"))
}

#[test]
fn the_brief_is_not_given_on_an_event_that_takes_no_context() {
    let machine = Machine::new("", COPILOT_POTS);
    let start = copilot_in_work(&machine, EventKind::SessionStart);
    assert_eq!(answer(&machine, &start), Decision::nothing());
}

#[test]
fn a_brief_that_was_not_given_is_not_remembered_as_given() {
    let machine = Machine::new("", COPILOT_POTS);
    answer(
        &machine,
        &copilot_in_work(&machine, EventKind::SessionStart),
    );
    assert!(!has_record(&machine, ClientKind::Copilot, SESSION));
}

#[test]
fn a_brief_that_waited_goes_out_with_the_next_prompt() {
    let machine = Machine::new("", COPILOT_POTS);
    answer(
        &machine,
        &copilot_in_work(&machine, EventKind::SessionStart),
    );
    let prompt = copilot_in_work(&machine, EventKind::PromptSubmit);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] Profile work (directory matches ~/work/*)."));
}

#[test]
fn a_mismatch_warning_waits_for_an_event_that_takes_context() {
    let pots = COPILOT_POTS.replace("work", "private");
    let machine = Machine::new("brief = false", &pots);
    let start = copilot_in_work(&machine, EventKind::SessionStart);
    assert_eq!(answer(&machine, &start), Decision::nothing());
    assert!(!has_record(&machine, ClientKind::Copilot, SESSION));
    let prompt = copilot_in_work(&machine, EventKind::PromptSubmit);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] This session draws from copilot-private"));
}

#[test]
fn with_block_a_client_that_cannot_refuse_a_prompt_is_told_what_will_be_refused() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let dir = shown(&elsewhere);
    let command = format!("tokendealer profile set <name> --dir {dir}");
    let values = [
        ("cwd", dir.as_str()),
        ("profiles", "work, private"),
        ("command", command.as_str()),
    ];
    let notice = config::fill(config::TEXT_BLOCK_NOTICE, &values);
    assert_eq!(
        answer(&machine, &prompt),
        says(&format!("[tokendealer] {notice}"))
    );
}

#[test]
fn a_changed_block_notice_is_used() {
    let settings = "unknown_profile = \"block\"\n\
                        texts = { block_notice = \"Not yet in {cwd}: {profiles}; {command}\" }";
    let machine = machine_with(settings);
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let dir = shown(&elsewhere);
    let expected = format!(
        "[tokendealer] Not yet in {dir}: work, private; tokendealer profile set <name> \
             --dir {dir}"
    );
    assert_eq!(answer(&machine, &prompt), says(&expected));
}

#[test]
fn a_pot_whose_usage_cannot_be_read_keeps_its_stored_reading() {
    let machine = machine();
    // The stored reading says the pot is empty; a failed read must not
    // make it usable again.
    let empty = kiro_reading(STALE, 1.0);
    machine.store.put_reading(&empty).unwrap();
    machine.client_fails("kiro-work");
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&empty));
}

#[test]
fn a_control_character_in_a_filled_in_value_is_said_as_a_space() {
    let values = [("because", "remote git.example.com/a\nb\u{1b}[2J matches *")];
    assert_eq!(
        said("Profile work ({because}).", &values),
        "Profile work (remote git.example.com/a b [2J matches *)."
    );
}

#[test]
fn a_control_character_in_the_reason_of_a_refusal_is_a_space() {
    assert_eq!(
        block("first\nsecond\u{1b}[2J"),
        refuses("tokendealer: first second [2J")
    );
}

#[test]
fn a_prompt_uses_a_stored_reading_younger_than_the_limit_unread() {
    let machine = machine_with("brief = false");
    machine
        .store
        .put_reading(&kiro_reading(PROMPT_MAX_AGE_SECS / 2, 0.25))
        .unwrap();
    kiro_prompt(&machine);
    assert_eq!(machine.asked("kiro-work"), None);
}

#[test]
fn a_session_start_mentions_no_threshold() {
    let machine = machine();
    kiro_has_used(&machine, 0.83, IN_3D_2H);
    let repo = machine.dir("work/repo");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &repo);
    let expected = KIRO_BRIEF
        .replace("kiro-work.", "kiro-work: month 17% left.")
        .replace("nothing known yet", "17% left, resets in 3d 2h");
    assert_eq!(answer(&machine, &start), says(&expected));
}

/// A machine with the [`POTS`] on which every stand-in is installed.
fn machine_with_clients(settings: &str) -> Machine {
    let mut machine = machine_with(settings);
    machine.install_clients();
    machine
}

#[test]
fn no_handover_is_offered_to_a_pot_whose_client_is_not_installed() {
    let lines = brief_lines(&machine(), Some("claude-work"), Vec::new());
    assert_eq!(lines.len(), 3);
}

#[test]
fn no_handover_is_offered_to_a_pot_whose_require_does_not_hold() {
    let pots = POTS.replacen(
        "profiles = [\"work\"]",
        "profiles = [\"work\"]\nrequire = [{ file = \"~/.example/account.json\" }]",
        1,
    );
    let mut machine = Machine::new("", &pots);
    machine.install_clients();
    let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
    assert_eq!(lines.len(), 3);
}

#[test]
fn a_handover_is_offered_to_a_pot_whose_require_holds() {
    let pots = POTS.replacen(
        "profiles = [\"work\"]",
        "profiles = [\"work\"]\nrequire = [{ file = \"~/.example/account.json\" }]",
        1,
    );
    let mut machine = Machine::new("", &pots);
    machine.install_clients();
    fs::write(machine.dir(".example").join("account.json"), "{}").unwrap();
    let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
    assert_eq!(lines.last().map(String::as_str), Some(HANDOVER));
}

#[test]
fn no_handover_is_offered_to_a_pot_that_stands_behind_the_sessions_own() {
    // `kiro-work` takes no tasks, so a task would go to `copilot-work`;
    // the session is on `kiro-work`, which stands first.
    let pots = format!(
        "{}{COPILOT_POTS}",
        POTS.replacen(
            "profiles = [\"work\"]",
            "profiles = [\"work\"]\nexecutor = false",
            1
        )
    );
    let mut machine = Machine::new("", &pots);
    machine.install_clients();
    fs::write(machine.dir(".example").join("account.json"), "{}").unwrap();
    let lines = brief_lines(&machine, Some("kiro-work"), Vec::new());
    assert_eq!(lines.len(), 3);
}
