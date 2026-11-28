//! `tokendealer doctor`: what works on this machine and what does not.

use std::path::Path;

use crate::cli;
use crate::clients::{ClientKind, FilePlan};
use crate::config::{Cost, Pot};
use crate::dealer::{self, World};
use crate::error::Result;
use crate::exec;
use crate::install;
use crate::process;
use crate::profile::PathRule;
use crate::render;
use crate::time;

/// The key of the file that is written and removed again to see whether the
/// state directory takes a write.
const PROBE_KEY: &str = "doctor-probe.json";

/// How a check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Everything is in order.
    Passed,
    /// Something is worth saying and nothing is broken: a state that passes
    /// by itself, such as a pot nobody has used yet.
    Note,
    /// Something has to be repaired.
    Failed,
}

impl Verdict {
    /// The two characters a line of the report starts with.
    fn mark(self) -> &'static str {
        match self {
            Self::Passed => "ok",
            Self::Note => "--",
            Self::Failed => "!!",
        }
    }
}

/// One thing that was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// How it came out.
    pub verdict: Verdict,
    /// What was checked and what was found, in one line.
    pub text: String,
}

impl Check {
    /// A check that found everything in order.
    fn passed(text: String) -> Self {
        let verdict = Verdict::Passed;
        Self { verdict, text }
    }

    /// A finding that is said and is no fault: `doctor` right after a
    /// correct install must not read as a broken installation.
    fn note(text: String) -> Self {
        let verdict = Verdict::Note;
        Self { verdict, text }
    }

    /// A check that found something to repair.
    fn failed(text: String) -> Self {
        let verdict = Verdict::Failed;
        Self { verdict, text }
    }
}

/// Check the installation and return one line per finding.
///
/// Checked, in this order:
/// - the state directory can be written;
/// - the directory pins can be read: `status` and `run` refuse on a pins
///   file that cannot, so a report that passed over it would call a machine
///   healthy on which neither works;
/// - for every `paths` rule whose literal part is spelled otherwise on disk
///   than in the configuration, because it leads through a link or is
///   written in another letter case: what the rule is matched as. This is
///   said and is no fault, the rule works;
/// - for every client that has a pot: its program is on `PATH`
///   ([`crate::process::find_program`]), and the hook files `install` would write
///   are in place (a file that `install` would change counts as not in place,
///   which also catches a tool hook that is missing since the configuration
///   was changed to `block`);
/// - for every pot: its `require` files hold, a reading exists and how old it
///   is, and whether its limit is known. A flat pot without a reading is a
///   note and no failure: that is every pot right after an install;
/// - for every client that has a pot: none of its account variables is set in
///   this environment without a pot that expects it through `when_env` or
///   `env_pass`. Only the names of variables are ever reported, never values.
pub fn report(world: &World) -> Vec<Check> {
    let has_pot = |kind: &ClientKind| world.config.pots.iter().any(|pot| pot.client == *kind);
    let clients: Vec<ClientKind> = ClientKind::ALL.into_iter().filter(has_pot).collect();
    let exe = cli::this_program(world.env).path;
    let mut checks = vec![state_check(world), pins_check(world)];
    checks.extend(rule_checks(world));
    for kind in &clients {
        checks.push(program_check(world, *kind));
        checks.extend(hook_checks(world, *kind, &exe));
    }
    for pot in &world.config.pots {
        checks.extend(require_check(world, pot));
        checks.push(reading_check(world, pot));
    }
    checks.extend(clients.iter().map(|kind| account_check(world, *kind)));
    checks
}

/// The report as text, one line per check, each starting with `ok`, with
/// `--` for a note or with `!!` for a failure.
pub fn render(checks: &[Check]) -> String {
    let line = |check: &Check| {
        let mark = check.verdict.mark();
        format!("{mark} {}\n", render::printable(&check.text))
    };
    checks.iter().map(line).collect()
}

/// Whether no check failed. A note is no failure.
pub fn healthy(checks: &[Check]) -> bool {
    checks.iter().all(|check| check.verdict != Verdict::Failed)
}

/// Whether the state directory takes a write: a small file is written the
/// way every state file is, and removed again.
fn state_check(world: &World) -> Check {
    let root = world.store.root().display();
    match world.store.write(PROBE_KEY, &world.now) {
        Ok(()) => {
            // The probe is no state; one that stays behind is overwritten by
            // the next look.
            let _ = std::fs::remove_file(world.store.root().join(PROBE_KEY));
            Check::passed(format!("state directory {root} can be written"))
        }
        Err(error) => Check::failed(format!("state directory cannot be written: {error}")),
    }
}

/// Whether the directory pins can be read. A machine without a pins file
/// passes: nothing is pinned there. A file that is there and cannot be read
/// fails, with the error `status` and `run` end on; it names the file and
/// where it stops being readable, and never what stands in it.
fn pins_check(world: &World) -> Check {
    match world.store.pins() {
        Ok(_) => Check::passed("directory pins can be read".to_string()),
        Err(error) => Check::failed(format!(
            "directory pins cannot be read, so status and run refuse: {error}"
        )),
    }
}

/// One line for each `paths` rule that is matched as another path than the
/// configuration writes; see [`rule_check`]. None where every rule is
/// spelled on disk as it is written.
fn rule_checks(world: &World) -> Vec<Check> {
    let rules = dealer::path_rules(world.config, &world.dirs.home);
    let rerouted = rules.rerouted(world.config, cfg!(windows));
    rerouted
        .into_iter()
        .map(|(profile, rule)| rule_check(profile, rule))
        .collect()
}

/// What is said about a rule of `profile` whose literal part resolves to
/// another path than written: a directory arrives in the spelling of the
/// disk, so that is what the rule is matched as. Somebody who wonders why a
/// rule names one path and a pin or a refusal another finds the answer here.
fn rule_check(profile: &str, rule: &PathRule) -> Check {
    Check::passed(format!(
        "profile {profile}: the paths rule {} is matched as {}, which is where its literal \
         part leads",
        rule.pattern, rule.matched
    ))
}

/// Whether the program of a client is on `PATH`. It is only looked for,
/// never started.
fn program_check(world: &World, kind: ClientKind) -> Check {
    let program = (world.clients)(kind).program();
    match process::find_program(program, world.env) {
        Some(path) => Check::passed(format!("{kind}: {program} is at {}", path.display())),
        None => Check::failed(format!("{kind}: {program} is not on PATH")),
    }
}

/// Whether each hook file of a client is what `install` would write for
/// `exe` today. The plan is the judge: it is made from the file as it is, so
/// a plan that would change nothing means the file is in place.
fn hook_checks(world: &World, kind: ClientKind, exe: &Path) -> Vec<Check> {
    match install::plans(world, kind, exe, false) {
        Ok(plans) => plans
            .iter()
            .map(|plan| hook_check(world, kind, plan))
            .collect(),
        Err(error) => vec![Check::failed(format!(
            "{kind}: its hook files cannot be looked at: {error}"
        ))],
    }
}

/// Whether one planned hook file already holds what the plan would write.
fn hook_check(world: &World, kind: ClientKind, plan: &FilePlan) -> Check {
    let path = plan.path.display();
    if plan.before.as_deref() == Some(plan.content.as_str()) {
        return Check::passed(format!("{kind}: hooks are in place in {path}"));
    }
    let state = match plan.before {
        Some(_) => "is not what install would write",
        None => "is missing",
    };
    Check::failed(format!(
        "{kind}: {path} {state}; run: {} install {kind} --apply",
        world.program
    ))
}

/// Whether the `require` files of a pot hold; no check for a pot that
/// requires nothing. The refusal `run` would give is the finding: it names
/// the file and says what to do.
fn require_check(world: &World, pot: &Pot) -> Option<Check> {
    if pot.require.is_empty() {
        return None;
    }
    let held: Result<()> = exec::check_require(world, pot);
    Some(match held {
        Ok(()) => Check::passed(format!("pot {}: its require files hold", pot.id)),
        Err(error) => Check::failed(format!("pot {}: {error}", pot.id)),
    })
}

/// Whether a reading of the pot is stored, how old it is, and whether it
/// knows the pot's limit. The store is asked and no client: this says what
/// `status` has to go on. A pot without a reading is said by
/// [`no_reading`].
fn reading_check(world: &World, pot: &Pot) -> Check {
    let id = &pot.id;
    let Some(reading) = world.store.reading(id).ok().flatten() else {
        return no_reading(world, pot);
    };
    let age = age(world.now.saturating_sub(reading.observed_at));
    let known = format!("pot {id}: reading from {}, taken {age}", reading.source);
    if reading.windows.is_empty() {
        Check::failed(format!(
            "{known}; its limit is not known: set `limit` for the pot, or run: {} refresh",
            world.program
        ))
    } else {
        Check::passed(format!("{known}; its limit is known"))
    }
}

/// What is said about a pot no reading is stored for. A metered pot is in
/// order, because it has no quota anybody could read. A flat pot gets a
/// note that says how a reading comes about: the client has not been used
/// yet, which is no fault of the installation. That the limit is not known
/// is only said of a pot whose limit has to come from a reading; one with a
/// `limit` of its own in the configuration has it already.
fn no_reading(world: &World, pot: &Pot) -> Check {
    let id = &pot.id;
    if pot.cost == Cost::Metered {
        return Check::passed(format!("pot {id}: metered, no quota to read"));
    }
    let limit = match pot.limit {
        Some(_) => "",
        None => ", so its limit is not known",
    };
    Check::note(format!(
        "pot {id}: no reading yet{limit}; use the client once, then run: {} status",
        world.program
    ))
}

/// How long ago something was, for people: `2h 10m ago`, and `just now`
/// for a reading of this very second or one whose clock ran ahead.
fn age(seconds: i64) -> String {
    if seconds > 0 {
        format!("{} ago", time::human_duration(seconds))
    } else {
        "just now".to_string()
    }
}

/// Whether an account variable of a client is set here that no pot of the
/// client accounts for. Such a variable sends every session started from
/// this environment to an account the configuration does not know. Names
/// only: the value of such a variable is a token.
fn account_check(world: &World, kind: ClientKind) -> Check {
    let of_client = |pot: &&Pot| pot.client == kind;
    let pots: Vec<&Pot> = world.config.pots.iter().filter(of_client).collect();
    let stray: Vec<&str> = (world.clients)(kind)
        .account_env()
        .iter()
        .copied()
        .filter(|name| (world.env)(name).is_some_and(|value| !value.is_empty()))
        .filter(|name| !pots.iter().any(|pot| expects(pot, name)))
        .collect();
    if stray.is_empty() {
        Check::passed(format!(
            "{kind}: no account variable is set that no pot expects"
        ))
    } else {
        Check::failed(format!(
            "{kind}: {} set in this environment, and no pot expects it through when_env or \
             env_pass",
            stray.join(", ")
        ))
    }
}

/// Whether a pot expects the variable `name` to be set: `when_env` gives it
/// a value, or an `env_pass` entry covers it. A `when_env` entry with an
/// empty value expects the opposite.
fn expects(pot: &Pot, name: &str) -> bool {
    let selected = pot
        .when_env
        .get(name)
        .is_some_and(|value| !value.is_empty());
    selected
        || pot
            .env_pass
            .iter()
            .any(|entry| process::covers(entry, name))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::dealer::fixtures::{KIRO_ACCOUNT_ENV, Machine, NOW, reading, window};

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

    /// A machine with one Kiro pot that has these lines of its own.
    fn machine_with_pot(lines: &str) -> Machine {
        let pot = format!(
            "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n{lines}"
        );
        Machine::new("", &pot)
    }

    /// The lines of the report of a machine.
    fn report_lines(machine: &Machine) -> Vec<String> {
        let text = machine.with(|world| render(&report(world)));
        text.lines().map(str::to_string).collect()
    }

    /// The check of the reading of the pot `kiro-work`.
    fn kiro_reading_check(machine: &Machine) -> Check {
        machine.with(|world| reading_check(world, world.config.pot("kiro-work").unwrap()))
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
        assert_eq!(machine().with(rule_checks), Vec::new());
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
        let matched = dealer::resolved_dir(&real.join("work"));
        let expected = format!(
            "profile work: the paths rule ~/work/* is matched as {}/*, which is where its \
             literal part leads",
            crate::paths::normalize(&matched)
        );
        assert_eq!(checks, [Check::passed(expected)]);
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
        let lines = report_lines(&machine());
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
        let check =
            machine.with(|world| require_check(world, world.config.pot("kiro-work").unwrap()));
        assert_eq!(check, None);
    }

    /// The check of the `require` file `~/.example/account.json` of a pot.
    fn require_check_of(machine: &Machine) -> Check {
        let check =
            machine.with(|world| require_check(world, world.config.pot("kiro-work").unwrap()));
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
    fn a_reading_without_a_window_fails_because_the_limit_is_not_known() {
        let machine = machine();
        let stored = reading("kiro-work", 60, Vec::new());
        machine.store.put_reading(&stored).unwrap();
        let check = kiro_reading_check(&machine);
        assert_eq!(check.verdict, Verdict::Failed);
        assert!(
            check.text.contains("; its limit is not known: set `limit`"),
            "{check:?}"
        );
    }

    #[test]
    fn the_check_of_a_reading_asks_no_client() {
        let machine = machine();
        kiro_reading_check(&machine);
        assert_eq!(machine.asked("kiro-work"), None);
    }

    /// The check of the account variables of Kiro on a machine whose one pot
    /// has these lines and whose environment sets the account variable.
    fn account_check_with(lines: &str) -> Check {
        let mut machine = machine_with_pot(lines);
        machine.set(KIRO_ACCOUNT_ENV, "example-secret-value");
        machine.with(|world| account_check(world, ClientKind::Kiro))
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
        let check = machine().with(|world| account_check(world, ClientKind::Kiro));
        let expected = "kiro: no account variable is set that no pot expects";
        assert_eq!(check, Check::passed(expected.to_string()));
    }

    #[test]
    fn an_account_variable_that_is_set_to_nothing_is_no_finding() {
        let mut machine = machine();
        machine.set(KIRO_ACCOUNT_ENV, "");
        let check = machine.with(|world| account_check(world, ClientKind::Kiro));
        assert_eq!(check.verdict, Verdict::Passed);
    }

    #[test]
    fn a_pot_expects_a_variable_that_its_env_pass_covers() {
        let verdict = |lines: &str| account_check_with(lines).verdict;
        assert_eq!(verdict("env_pass = [\"EXAMPLE_KIRO_*\"]"), Verdict::Passed);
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
    fn the_pot_of_another_client_does_not_account_for_a_variable() {
        let pots = format!(
            "{POTS}\n[[pot]]\nid = \"claude-pass\"\nclient = \"claude-code\"\n\
             profiles = [\"private\"]\nhome = \"~/.example-pass\"\n\
             env_pass = [\"EXAMPLE_KIRO_ACCOUNT\"]\n"
        );
        let mut machine = Machine::new("", &pots);
        machine.set(KIRO_ACCOUNT_ENV, "example-secret-value");
        let check = machine.with(|world| account_check(world, ClientKind::Kiro));
        assert_eq!(check.verdict, Verdict::Failed);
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
}
