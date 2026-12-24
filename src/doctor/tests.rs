use std::fs;
use std::path::PathBuf;

use super::accounts::{dir_check, expects_on};
use super::hooks::hook_check;
use super::*;
use crate::clients::FilePlan;
use crate::dealer::fixtures::{
    CLAUDE_ACCOUNT_ENV, CLAUDE_DIR_ENV, KIRO_ACCOUNT_ENV, Machine, NOW, reading, window,
};

/// A flat Kiro pot for work and a metered Claude Code pot for work.
const POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
cost = "metered"
"#;

/// A machine with the [`POTS`] and default settings.
fn machine() -> Machine {
    Machine::new("", POTS)
}

/// A machine whose home directory is written as the disk spells it. The
/// temporary directory a machine lives in may be reached through a link, as
/// macOS hands it out, and a rule below such a home is matched as another
/// path than it is written, which `doctor` says in a line of its own.
fn machine_spelled_as_on_disk() -> Machine {
    let mut machine = machine();
    machine.dirs.home = dealer::resolved_dir(&machine.dirs.home);
    machine
}

/// A machine with one Kiro pot that has these lines of its own.
fn machine_with_pot(lines: &str) -> Machine {
    let pot =
        format!("[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n{lines}");
    Machine::new("", &pot)
}

/// The lines of the report of a machine.
fn report_lines(machine: &Machine) -> Vec<String> {
    let text = machine.with(|world| render(&report(world, &world.dirs.home)));
    text.lines().map(str::to_string).collect()
}

/// A flat Copilot pot for work. The stand-in for Copilot is the one with
/// a command that prints usage. The `require` entry is what a
/// configuration with two profiles asks of a Copilot pot.
const COPILOT_POT: &str = r#"
[[pot]]
id = "copilot-work"
client = "copilot"
profiles = ["work"]
require = [{ file = "~/.example/config.json", contains = "example-user" }]
"#;

/// The check of the reading of the pot `id`.
fn reading_check_of(machine: &Machine, id: &str) -> Check {
    machine.with(|world| reading_check(world, world.config.pot(id).unwrap()))
}

/// The check of the reading of the pot `kiro-work`.
fn kiro_reading_check(machine: &Machine) -> Check {
    reading_check_of(machine, "kiro-work")
}

/// Store a reading for the pot `id` that was taken a minute ago and
/// knows no limit: it has no window.
fn store_reading_without_limit(machine: &Machine, id: &str) {
    let stored = reading(id, 60, Vec::new());
    machine.store.put_reading(&stored).unwrap();
}

#[test]
fn a_line_of_the_report_starts_with_ok_when_its_check_passed() {
    let check = Check::passed("state directory can be written".to_string());
    assert_eq!(render(&[check]), "ok state directory can be written\n");
}

#[test]
fn a_line_of_the_report_starts_with_two_exclamation_marks_when_its_check_failed() {
    let check = Check::failed("kiro: kiro-cli is not on PATH".to_string());
    assert_eq!(render(&[check]), "!! kiro: kiro-cli is not on PATH\n");
}

#[test]
fn a_line_of_the_report_starts_with_two_dashes_when_it_is_a_note() {
    let check = Check::note("pot kiro-work: no reading yet".to_string());
    assert_eq!(render(&[check]), "-- pot kiro-work: no reading yet\n");
}

#[test]
fn a_check_stays_on_one_line_whatever_its_text_holds() {
    let check = Check::failed("first\nsecond\u{1b}[2J".to_string());
    assert_eq!(render(&[check]), "!! first second [2J\n");
}

#[test]
fn one_failed_check_makes_the_installation_unhealthy() {
    let passed = Check::passed(String::new());
    let failed = Check::failed(String::new());
    assert!(healthy(&[passed.clone(), passed.clone()]));
    assert!(!healthy(&[passed, failed]));
    assert!(healthy(&[]));
}

#[test]
fn a_note_does_not_make_the_installation_unhealthy() {
    let passed = Check::passed(String::new());
    let note = Check::note(String::new());
    assert!(healthy(&[passed, note]));
}

#[test]
fn the_report_starts_with_the_state_directory() {
    let machine = machine();
    let root = machine.store.root().display().to_string();
    let expected = format!("ok state directory {root} can be written");
    assert_eq!(report_lines(&machine)[0], expected);
}

#[test]
fn the_probe_of_the_state_directory_is_removed_again() {
    let machine = machine();
    report_lines(&machine);
    assert!(!machine.store.root().join(PROBE_KEY).exists());
}

#[test]
fn a_state_directory_that_takes_no_write_fails_its_check() {
    let machine = machine();
    // A directory where the probe file would go: the write must fail.
    fs::create_dir_all(machine.store.root().join(PROBE_KEY)).unwrap();
    let check = machine.with(state_check);
    assert_eq!(check.verdict, Verdict::Failed);
    assert!(
        check
            .text
            .starts_with("state directory cannot be written: "),
        "{check:?}"
    );
}

#[test]
fn pins_that_can_be_read_pass_their_check() {
    let machine = machine();
    let key = "/home/example-user/src".to_string();
    machine
        .store
        .update_pins(|pins| pins.dirs.insert(key, "work".to_string()))
        .unwrap();
    let expected = Check::passed("directory pins can be read".to_string());
    assert_eq!(machine.with(pins_check), expected);
}

#[test]
fn a_machine_without_a_pins_file_passes_the_check_of_its_pins() {
    assert_eq!(machine().with(pins_check).verdict, Verdict::Passed);
}

#[test]
fn a_pins_file_that_cannot_be_read_fails_its_check_and_says_what_refuses_on_it() {
    let machine = machine();
    fs::create_dir_all(machine.store.root()).unwrap();
    let file = machine.store.root().join(crate::store::PINS);
    fs::write(&file, "{garbage").unwrap();
    let check = machine.with(pins_check);
    assert_eq!(check.verdict, Verdict::Failed, "{check:?}");
    let start = format!(
        "directory pins cannot be read, so status and run refuse: {}: ",
        file.display()
    );
    assert!(check.text.starts_with(&start), "{check:?}");
}

#[test]
fn the_check_of_the_pins_never_quotes_the_pins_file() {
    let machine = machine();
    fs::create_dir_all(machine.store.root()).unwrap();
    let file = machine.store.root().join(crate::store::PINS);
    fs::write(&file, "{\"dirs\": {\"/home/example-user/Zebrafinch\": 1}}").unwrap();
    let check = machine.with(pins_check);
    assert!(!check.text.contains("Zebrafinch"), "{check:?}");
}

#[test]
fn rules_that_are_spelled_on_disk_as_written_get_no_line() {
    assert_eq!(machine_spelled_as_on_disk().with(rule_checks), Vec::new());
}

#[cfg(unix)]
#[test]
fn a_rule_that_leads_through_a_link_is_said_to_be_matched_as_where_it_leads() {
    let mut machine = machine();
    let real = machine.dir("volume");
    machine.dir("volume/work");
    let link = machine.dirs.home.with_file_name("linked-home");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    machine.dirs.home = link;
    let checks = machine.with(rule_checks);
    let line = |profile: &str, rule: &str, below: &str| {
        let matched = dealer::resolved_dir(&real.join(below));
        Check::passed(format!(
            "profile {profile}: the paths rule {rule} is matched as {}/*, which is where its \
             literal part leads",
            crate::paths::normalize(&matched)
        ))
    };
    // `volume/src` is not there. Its rule is matched below what the link
    // leads to all the same, which is where a directory made later arrives.
    let expected = [
        line("work", "~/work/*", "work"),
        line("private", "~/src/*", "src"),
    ];
    assert_eq!(checks, expected);
}

#[test]
fn a_client_without_a_pot_is_not_looked_at() {
    let lines = report_lines(&machine());
    assert!(lines.iter().any(|line| line.contains(" kiro: ")));
    assert!(
        !lines.iter().any(|line| line.contains(" copilot: ")),
        "{lines:?}"
    );
}

#[test]
fn the_checks_come_in_the_order_state_then_pins_then_clients_then_pots_then_accounts() {
    let lines = report_lines(&machine_spelled_as_on_disk());
    let subjects: Vec<&str> = lines
        .iter()
        .map(|line| line.split([' ', ':']).nth(1).unwrap())
        .collect();
    let expected = [
        "state",
        "directory",
        "claude-code",
        "kiro",
        "pot",
        "pot",
        "claude-code",
        "kiro",
    ];
    assert_eq!(subjects, expected);
}

#[test]
fn a_client_whose_program_is_not_on_path_fails_its_check() {
    let check = machine().with(|world| program_check(world, ClientKind::Kiro));
    let expected = Check::failed("kiro: example-kiro is not on PATH".to_string());
    assert_eq!(check, expected);
}

#[cfg(unix)]
#[test]
fn a_client_whose_program_is_on_path_passes_with_the_place_it_was_found_in() {
    use std::os::unix::fs::PermissionsExt;
    let mut machine = machine();
    let bin = machine.dir("bin");
    let program = bin.join("example-kiro");
    fs::write(&program, "").unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    machine.set("PATH", &bin.to_string_lossy());
    let check = machine.with(|world| program_check(world, ClientKind::Kiro));
    let expected = format!("kiro: example-kiro is at {}", program.display());
    assert_eq!(check, Check::passed(expected));
}

/// The check of a hook file that holds `before` where `install` would
/// write `content`.
fn hook_check_of(before: Option<&str>, content: &str) -> Check {
    let plan = FilePlan {
        path: PathBuf::from("/home/example-user/.example/hooks.json"),
        content: content.to_string(),
        what: "example hooks".to_string(),
        before: before.map(str::to_string),
        backup: false,
    };
    machine().with(|world| hook_check(world, ClientKind::Kiro, &plan))
}

#[test]
fn a_hook_file_that_install_would_leave_alone_is_in_place() {
    let expected = "kiro: hooks are in place in /home/example-user/.example/hooks.json";
    assert_eq!(
        hook_check_of(Some("{}\n"), "{}\n"),
        Check::passed(expected.to_string())
    );
}

#[test]
fn a_hook_file_that_install_would_change_is_not_in_place() {
    let expected = "kiro: /home/example-user/.example/hooks.json is not what install would \
                        write; run: tokendealer install kiro --apply";
    assert_eq!(
        hook_check_of(Some("{}\n"), "{\"hooks\":[]}\n"),
        Check::failed(expected.to_string())
    );
}

#[test]
fn a_hook_file_that_is_not_there_is_missing() {
    let check = hook_check_of(None, "{}\n");
    assert_eq!(check.verdict, Verdict::Failed);
    assert!(
        check.text.contains("hooks.json is missing; run: "),
        "{check:?}"
    );
}

#[test]
fn a_pot_that_requires_nothing_gets_no_check_of_its_files() {
    let machine = machine();
    let check = machine.with(|world| require_check(world, world.config.pot("kiro-work").unwrap()));
    assert_eq!(check, None);
}

/// The check of the `require` file `~/.example/account.json` of a pot.
fn require_check_of(machine: &Machine) -> Check {
    let check = machine.with(|world| require_check(world, world.config.pot("kiro-work").unwrap()));
    check.unwrap()
}

#[test]
fn a_pot_whose_required_file_is_missing_fails_with_the_refusal_run_would_give() {
    let machine = machine_with_pot("require = [{ file = \"~/.example/account.json\" }]");
    let check = require_check_of(&machine);
    assert_eq!(check.verdict, Verdict::Failed);
    let start = "pot kiro-work: refused: the pot kiro-work requires the file \
                     ~/.example/account.json, which is not there as a regular file";
    assert!(check.text.starts_with(start), "{check:?}");
}

#[test]
fn a_pot_whose_required_file_holds_passes() {
    let machine = machine_with_pot("require = [{ file = \"~/.example/account.json\" }]");
    fs::write(machine.dir(".example").join("account.json"), "{}").unwrap();
    let expected = Check::passed("pot kiro-work: its require files hold".to_string());
    assert_eq!(require_check_of(&machine), expected);
}

#[test]
fn a_flat_pot_without_a_reading_is_a_note_and_no_failure() {
    let check = kiro_reading_check(&machine());
    assert_eq!(check.verdict, Verdict::Note, "{check:?}");
}

#[test]
fn a_missing_reading_of_a_pot_without_a_limit_of_its_own_says_that_the_limit_is_not_known() {
    let expected = "pot kiro-work: no reading yet, so its limit is not known; use the client \
                        once, then run: tokendealer status";
    assert_eq!(kiro_reading_check(&machine()).text, expected);
}

#[test]
fn a_missing_reading_of_a_pot_with_a_limit_of_its_own_says_nothing_about_the_limit() {
    let machine = machine_with_pot("limit = { amount = 1000, unit = \"credits\" }");
    let expected = "pot kiro-work: no reading yet; use the client once, then run: \
                        tokendealer status";
    assert_eq!(kiro_reading_check(&machine).text, expected);
}

#[test]
fn a_metered_pot_without_a_reading_is_in_order() {
    let machine = machine();
    let check =
        machine.with(|world| reading_check(world, world.config.pot("claude-work").unwrap()));
    let expected = Check::passed("pot claude-work: metered, no quota to read".to_string());
    assert_eq!(check, expected);
}

#[test]
fn a_reading_with_a_window_passes_and_says_where_it_is_from_and_how_old_it_is() {
    let machine = machine();
    let stored = reading("kiro-work", 2 * 3_600, vec![window("month", 0.25, 86_400)]);
    machine.store.put_reading(&stored).unwrap();
    let expected = "pot kiro-work: reading from example-logs, taken 2h ago; its limit is known";
    assert_eq!(
        kiro_reading_check(&machine),
        Check::passed(expected.to_string())
    );
}

#[test]
fn a_missing_reading_does_not_send_to_refresh_where_the_client_prints_no_usage() {
    let check = kiro_reading_check(&machine());
    assert!(!check.text.contains("refresh"), "{check:?}");
}

#[test]
fn a_flat_pot_whose_reading_knows_no_limit_is_a_note_and_no_failure() {
    let machine = machine();
    store_reading_without_limit(&machine, "kiro-work");
    let check = kiro_reading_check(&machine);
    assert_eq!(check.verdict, Verdict::Note, "{check:?}");
}

#[test]
fn a_limit_that_is_not_known_is_to_be_set_where_the_client_prints_no_usage() {
    let machine = machine();
    store_reading_without_limit(&machine, "kiro-work");
    let expected = "pot kiro-work: reading from example-logs, taken 1m ago; its limit is not \
                        known: set `limit` for the pot";
    assert_eq!(kiro_reading_check(&machine).text, expected);
}

#[test]
fn a_limit_that_is_not_known_sends_to_refresh_where_the_client_prints_its_usage() {
    let machine = Machine::new("", COPILOT_POT);
    store_reading_without_limit(&machine, "copilot-work");
    let expected = "pot copilot-work: reading from example-logs, taken 1m ago; its limit is \
                        not known: run: tokendealer refresh";
    let check = reading_check_of(&machine, "copilot-work");
    assert!(check.text.starts_with(expected), "{check:?}");
}

#[test]
fn where_refresh_can_tell_the_limit_a_limit_of_the_pot_is_named_as_the_other_way() {
    let machine = Machine::new("", COPILOT_POT);
    store_reading_without_limit(&machine, "copilot-work");
    let check = reading_check_of(&machine, "copilot-work");
    let end = ": run: tokendealer refresh (or set `limit` for the pot)";
    assert!(check.text.ends_with(end), "{check:?}");
    assert_eq!(check.verdict, Verdict::Note);
}

#[test]
fn a_reading_that_misses_the_limit_the_pot_has_by_now_sends_to_status() {
    let machine = machine_with_pot("limit = { amount = 1000, unit = \"credits\" }");
    store_reading_without_limit(&machine, "kiro-work");
    let expected = "pot kiro-work: reading from example-logs, taken 1m ago; it does not know \
                        the `limit` of the pot yet: run: tokendealer status";
    assert_eq!(
        kiro_reading_check(&machine),
        Check::note(expected.to_string())
    );
}

#[test]
fn a_metered_pot_whose_reading_knows_no_limit_is_in_order() {
    let machine = machine();
    store_reading_without_limit(&machine, "claude-work");
    let expected = "pot claude-work: reading from example-logs, taken 1m ago; metered, no \
                        quota to read";
    assert_eq!(
        reading_check_of(&machine, "claude-work"),
        Check::passed(expected.to_string())
    );
}

#[test]
fn the_check_of_a_reading_asks_no_client() {
    let machine = machine();
    kiro_reading_check(&machine);
    assert_eq!(machine.asked("kiro-work"), None);
}

/// The check of the account variables of a client on a machine that has
/// one finding about them at most, and so one line.
fn account_check(machine: &Machine, kind: ClientKind) -> Check {
    let mut checks = machine.with(|world| account_checks(world, kind));
    assert_eq!(checks.len(), 1, "{checks:?}");
    checks.remove(0)
}

/// The check of the account variables of Kiro on a machine whose one pot
/// has these lines and whose environment sets the account variable.
fn account_check_with(lines: &str) -> Check {
    let mut machine = machine_with_pot(lines);
    machine.set(KIRO_ACCOUNT_ENV, "example-secret-value");
    account_check(&machine, ClientKind::Kiro)
}

#[test]
fn an_account_variable_that_no_pot_expects_fails_and_is_named_without_its_value() {
    let check = account_check_with("");
    assert_eq!(check.verdict, Verdict::Failed);
    assert!(
        check
            .text
            .starts_with("kiro: EXAMPLE_KIRO_ACCOUNT set in this"),
        "{check:?}"
    );
    assert!(!check.text.contains("example-secret-value"));
}

#[test]
fn an_account_variable_that_is_not_set_is_no_finding() {
    let check = account_check(&machine(), ClientKind::Kiro);
    let expected = "kiro: no account variable is set that no pot expects";
    assert_eq!(check, Check::passed(expected.to_string()));
}

#[test]
fn an_account_variable_that_is_set_to_nothing_is_no_finding() {
    let mut machine = machine();
    machine.set(KIRO_ACCOUNT_ENV, "");
    let check = account_check(&machine, ClientKind::Kiro);
    assert_eq!(check.verdict, Verdict::Passed);
}

#[test]
fn a_pot_expects_a_variable_that_its_env_pass_covers() {
    let verdict = |lines: &str| account_check_with(lines).verdict;
    assert_eq!(verdict("env_pass = [\"EXAMPLE_KIRO_A*\"]"), Verdict::Passed);
    // This prefix would spare the session variable too, which a task never
    // has, so a task keeps none of it.
    assert_eq!(verdict("env_pass = [\"EXAMPLE_KIRO_*\"]"), Verdict::Failed);
    assert_eq!(
        verdict("env_pass = [\"EXAMPLE_KIRO_ACCOUNT\"]"),
        Verdict::Passed
    );
    assert_eq!(
        verdict("env_pass = [\"EXAMPLE_KIRO_ACCOUNT_*\"]"),
        Verdict::Failed
    );
}

#[test]
fn a_pot_expects_a_variable_that_its_when_env_gives_a_value() {
    let check = account_check_with("when_env = { EXAMPLE_KIRO_ACCOUNT = \"work\" }");
    assert_eq!(check.verdict, Verdict::Passed);
}

#[test]
fn a_pot_that_wants_a_variable_unset_does_not_expect_it() {
    let check = account_check_with("when_env = { EXAMPLE_KIRO_ACCOUNT = \"\" }");
    assert_eq!(check.verdict, Verdict::Failed);
}

#[test]
fn an_env_pass_entry_that_a_task_would_not_keep_does_not_excuse_a_variable() {
    // The pot wants the variable unset, so a task never keeps an `env_pass`
    // entry for it, and a prefix that also covers it is left out whole.
    for pass in ["EXAMPLE_KIRO_ACCOUNT", "EXAMPLE_KIRO_*"] {
        let lines =
            format!("when_env = {{ EXAMPLE_KIRO_ACCOUNT = \"\" }}\nenv_pass = [\"{pass}\"]");
        assert_eq!(
            account_check_with(&lines).verdict,
            Verdict::Failed,
            "{pass}"
        );
    }
}

#[test]
fn a_when_env_name_is_compared_without_regard_to_case_on_windows_only() {
    let machine = machine_with_pot("when_env = { example_kiro_account = \"work\" }");
    let expects = |windows| {
        machine.with(|world| {
            let pot = &world.config.pots[0];
            expects_on(world, pot, KIRO_ACCOUNT_ENV, windows)
        })
    };
    assert!(expects(true));
    assert!(!expects(false));
}

#[test]
fn the_pot_of_another_client_does_not_account_for_a_variable() {
    let pots = format!(
        "{POTS}\n[[pot]]\nid = \"claude-pass\"\nclient = \"claude-code\"\n\
             profiles = [\"private\"]\nhome = \"~/.example-pass\"\n\
             env_pass = [\"EXAMPLE_KIRO_ACCOUNT\"]\n"
    );
    let mut machine = Machine::new("", &pots);
    machine.set(KIRO_ACCOUNT_ENV, "example-secret-value");
    let check = account_check(&machine, ClientKind::Kiro);
    assert_eq!(check.verdict, Verdict::Failed);
}

/// A Claude Code pot for work in a directory of its own. The stand-in
/// for Claude Code is the one with a directory variable.
const HOME_POT: &str = "[[pot]]\nid = \"claude-work\"\nclient = \"claude-code\"\n\
                            profiles = [\"work\"]\nhome = \"~/.example-work\"\n";

/// A Claude Code pot for private in the default directory of its client.
const DEFAULT_POT: &str = "[[pot]]\nid = \"claude-private\"\nclient = \"claude-code\"\n\
                               profiles = [\"private\"]\n";

/// A machine with these pots on which the directory variable of the
/// stand-in for Claude Code names `dir` below the home directory.
fn machine_in_dir(pots: &str, dir: &str) -> Machine {
    let mut machine = Machine::new("", pots);
    let dir = machine.dirs.home.join(dir);
    machine.set(CLAUDE_DIR_ENV, &dir.to_string_lossy());
    machine
}

/// What is said about the account variables of Claude Code on a machine
/// with these pots whose directory variable names `dir` below the home
/// directory.
fn checks_in_dir(pots: &str, dir: &str) -> Vec<Check> {
    machine_in_dir(pots, dir).with(|world| account_checks(world, ClientKind::ClaudeCode))
}

/// The line that says that no account variable of Claude Code is astray.
fn nothing_astray() -> Check {
    Check::passed("claude-code: no account variable is set that no pot expects".to_string())
}

#[test]
fn the_directory_variable_is_expected_where_it_names_the_home_of_a_pot() {
    assert_eq!(checks_in_dir(HOME_POT, ".example-work"), [nothing_astray()]);
}

#[test]
fn the_directory_variable_is_expected_where_it_names_the_default_directory_of_a_pot() {
    let checks = checks_in_dir(DEFAULT_POT, ".example-claude");
    assert_eq!(checks, [nothing_astray()]);
}

#[test]
fn the_directory_variable_fails_where_it_names_a_directory_no_pot_has() {
    let checks = checks_in_dir(HOME_POT, ".example-other");
    let verdicts: Vec<Verdict> = checks.iter().map(|check| check.verdict).collect();
    assert_eq!(verdicts, [Verdict::Failed]);
}

#[test]
fn a_directory_no_pot_has_is_answered_with_the_directories_the_pots_have() {
    let checks = checks_in_dir(HOME_POT, ".example-other");
    let expected = "claude-code: EXAMPLE_CLAUDE_DIR set in this environment names a \
                        directory that no claude-code pot has; the configured pots have: \
                        ~/.example-work";
    assert_eq!(checks, [Check::failed(expected.to_string())]);
}

#[test]
fn the_value_of_the_directory_variable_is_never_part_of_the_line() {
    let machine = machine_in_dir(HOME_POT, ".example-other");
    let check = account_check(&machine, ClientKind::ClaudeCode);
    let home = machine.dirs.home.to_string_lossy().into_owned();
    assert!(!check.text.contains(".example-other"), "{check:?}");
    assert!(!check.text.contains(&home), "{check:?}");
}

#[test]
fn a_pot_without_a_home_is_listed_as_the_default_directory_of_its_client() {
    let pots = format!("{HOME_POT}\n{DEFAULT_POT}");
    let machine = machine_in_dir(&pots, ".example-other");
    let check = account_check(&machine, ClientKind::ClaudeCode);
    let end = "; the configured pots have: ~/.example-work, the client's default directory";
    assert!(check.text.ends_with(end), "{check:?}");
}

#[test]
fn a_directory_that_several_pots_have_is_listed_once() {
    let second = HOME_POT
        .replace("claude-work", "claude-backend")
        .replace("home =", "when_env = { EXAMPLE_BACKEND = \"1\" }\nhome =");
    let pots = format!("{HOME_POT}\n{second}");
    let machine = machine_in_dir(&pots, ".example-other");
    let check = account_check(&machine, ClientKind::ClaudeCode);
    let end = "; the configured pots have: ~/.example-work";
    assert!(check.text.ends_with(end), "{check:?}");
}

#[test]
fn a_directory_variable_that_is_set_to_nothing_is_no_finding() {
    let mut machine = Machine::new("", HOME_POT);
    machine.set(CLAUDE_DIR_ENV, "");
    assert_eq!(
        account_check(&machine, ClientKind::ClaudeCode),
        nothing_astray()
    );
}

#[test]
fn a_directory_variable_that_is_not_set_is_no_finding() {
    let machine = Machine::new("", HOME_POT);
    assert_eq!(
        account_check(&machine, ClientKind::ClaudeCode),
        nothing_astray()
    );
}

#[test]
fn a_client_without_a_directory_variable_gets_no_finding_about_one() {
    let machine = machine();
    let finding = machine.with(|world| {
        let pot = world.config.pot("kiro-work").unwrap();
        dir_check(world, ClientKind::Kiro, &[pot])
    });
    assert_eq!(finding, None);
}

#[test]
fn env_pass_does_not_excuse_a_directory_variable_that_names_no_pot() {
    let pots = format!("{HOME_POT}env_pass = [\"{CLAUDE_DIR_ENV}\"]\n");
    let checks = checks_in_dir(&pots, ".example-other");
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert!(checks[0].text.contains(" names a directory that no "));
}

#[test]
fn the_pot_of_another_client_does_not_lend_its_directory() {
    let other = "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n\
                     home = \"~/.example-other\"\n";
    let pots = format!("{HOME_POT}\n{other}");
    let machine = machine_in_dir(&pots, ".example-other");
    let check = account_check(&machine, ClientKind::ClaudeCode);
    let end = "; the configured pots have: ~/.example-work";
    assert!(check.text.ends_with(end), "{check:?}");
}

#[test]
fn beside_an_expected_directory_variable_another_account_variable_keeps_its_rule() {
    let mut machine = machine_in_dir(HOME_POT, ".example-work");
    machine.set(CLAUDE_ACCOUNT_ENV, "example-secret-value");
    let expected = "claude-code: EXAMPLE_CLAUDE_ACCOUNT set in this environment, and no pot \
                        expects it through when_env or env_pass";
    assert_eq!(
        account_check(&machine, ClientKind::ClaudeCode),
        Check::failed(expected.to_string())
    );
}

#[test]
fn a_stray_account_variable_and_a_directory_no_pot_has_are_two_findings() {
    let mut machine = machine_in_dir(HOME_POT, ".example-other");
    machine.set(CLAUDE_ACCOUNT_ENV, "example-secret-value");
    let checks = machine.with(|world| account_checks(world, ClientKind::ClaudeCode));
    let starts: Vec<&str> = checks
        .iter()
        .map(|check| check.text.split(" set in ").next().unwrap())
        .collect();
    let expected = [
        "claude-code: EXAMPLE_CLAUDE_ACCOUNT",
        "claude-code: EXAMPLE_CLAUDE_DIR",
    ];
    assert_eq!(starts, expected);
    assert!(checks.iter().all(|check| check.verdict == Verdict::Failed));
}

#[test]
fn a_reading_of_this_second_or_from_a_clock_that_ran_ahead_was_taken_just_now() {
    for ahead in [0, 30] {
        let machine = machine();
        let stored = reading("kiro-work", -ahead, vec![window("month", 0.25, 86_400)]);
        machine.store.put_reading(&stored).unwrap();
        assert_eq!(stored.observed_at, NOW + ahead);
        let check = kiro_reading_check(&machine);
        assert!(check.text.contains(", taken just now; "), "{check:?}");
    }
}

#[test]
fn a_repository_that_includes_config_files_is_a_note() {
    let machine = machine();
    let repo = machine.dir("code/repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let config = "[remote \"origin\"]\n\turl = git@git.example.com:team/repo.git\n\
                      [includeIf \"gitdir:~/code/\"]\n\tpath = ~/example.inc\n";
    fs::write(repo.join(".git").join("config"), config).unwrap();
    let check = machine.with(|world| include_check(world, &repo)).unwrap();
    assert_eq!(check.verdict, Verdict::Note);
    assert!(
        check.text.contains("includes other config files"),
        "{check:?}"
    );
    let plain = machine.dir("notes");
    assert_eq!(machine.with(|world| include_check(world, &plain)), None);
}

#[cfg(unix)]
#[test]
fn a_repository_passed_over_for_its_owner_is_a_note_that_names_the_reason() {
    let mut machine = machine();
    let repo = machine.dir("code/repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(repo.join(".git").join("config"), "[core]\n").unwrap();
    assert_eq!(machine.with(|world| owner_check(world, &repo)), None);
    machine.dirs.home = machine.dirs.home.with_file_name("no-such-home");
    let check = machine.with(|world| owner_check(world, &repo)).unwrap();
    assert_eq!(check.verdict, Verdict::Note);
    assert!(
        check
            .text
            .contains("because the owner of the home directory cannot be read"),
        "{check:?}"
    );
}

mod project;
