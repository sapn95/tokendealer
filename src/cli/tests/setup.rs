//! `setup`: the order of the steps, on an invented machine and with scripted
//! answers.

use std::fs;
use std::path::{Path, PathBuf};

use super::support::{CONFIG, Rig, installed};
use crate::cli::args::SetupArgs;
use crate::cli::output::Output;
use crate::cli::setup::{require_terminal, run_in, scan_dir};
use crate::config::Config;
use crate::error::Result;
use crate::setup::{Ask, Defaults, Scripted};

/// A machine with all three clients installed and a Copilot directory
/// that is signed in, and a repository below `home/src`.
fn machine() -> Rig {
    let mut rig = Rig::new(None);
    let bin = rig.dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    installed(&bin, "claude");
    installed(&bin, "kiro-cli");
    installed(&bin, "copilot");
    rig.env
        .insert("PATH".to_string(), bin.to_string_lossy().into_owned());
    rig.dir("src");
    let copilot = rig.dir(".copilot-work");
    fs::write(
        copilot.join("config.json"),
        r#"{"loggedInUsers":[{"login":"example-work-login"}]}"#,
    )
    .unwrap();
    let git = rig.dir("src/a/.git");
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        git.join("config"),
        "[remote \"origin\"]\n\turl = https://git.example.com/team/a.git\n",
    )
    .unwrap();
    rig
}

/// The arguments of `setup` that scan `src` below the home directory.
fn args(rig: &Rig) -> SetupArgs {
    SetupArgs {
        yes: false,
        dry_run: false,
        force: false,
        scan: Some(rig.dir.path().join("home").join("src")),
    }
}

/// Run setup on the rig with these answers; what was said, and the result.
fn run_with(rig: &Rig, answers: &[&str], args: &SetupArgs) -> (String, Result<Output>) {
    run_asked(rig, Scripted::new(answers), args)
}

/// Run setup on the rig with this script.
fn run_asked(rig: &Rig, mut ask: Scripted, args: &SetupArgs) -> (String, Result<Output>) {
    let cwd = rig.dir("work");
    let result = rig.scene(&cwd, |scene| run_in(scene, &mut ask, args));
    (ask.said, result)
}

/// Run setup on the rig with every default, as `--yes` does.
fn run_yes(rig: &Rig, args: &SetupArgs) -> (String, Result<Output>) {
    let mut said = Vec::new();
    let cwd = rig.dir("work");
    let result = rig.scene(&cwd, |scene| {
        run_in(scene, &mut Defaults::new(&mut said), args)
    });
    (String::from_utf8(said).unwrap(), result)
}

/// The configuration file of the rig.
fn config_file(rig: &Rig) -> PathBuf {
    rig.dir.path().join("config.toml")
}

/// The answers of a person who takes work for the repository group, then
/// accepts every default but the unit of Copilot.
fn answers_taking_the_group() -> Vec<&'static str> {
    // profiles, group for work, own patterns for work, own patterns for
    // private; pots follow by default.
    vec!["", "1", "", ""]
}

#[test]
fn a_person_answers_and_the_configuration_and_the_hooks_are_written() {
    let rig = machine();
    let (said, result) = run_with(&rig, &answers_taking_the_group(), &args(&rig));
    // The program the hooks name is a made-up path here, which `doctor`
    // does not take for this one; the end-to-end test has the real one.
    result.unwrap();
    let config = Config::load(&config_file(&rig)).unwrap();
    assert_eq!(config.profiles[0].remotes, ["git.example.com/team/*"]);
    let ids: Vec<&str> = config.pots.iter().map(|pot| pot.id.as_str()).collect();
    assert_eq!(ids, ["claude-code", "kiro", "copilot-work"]);
    let home = rig.dir.path().join("home");
    assert!(home.join(".claude/settings.json").is_file());
    assert!(home.join(".kiro/hooks/tokendealer.json").is_file());
    assert!(home.join(".copilot-work/hooks/tokendealer.json").is_file());
    assert!(said.contains("Checking what is in place:"), "{said}");
    assert!(said.contains("ok copilot: copilot is at"), "{said}");
    assert!(said.contains("Next: `tokendealer status`"));
}

#[cfg(unix)]
#[test]
fn the_configuration_is_for_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let rig = machine();
    run_with(&rig, &answers_taking_the_group(), &args(&rig))
        .1
        .unwrap();
    let mode = fs::metadata(config_file(&rig))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_dry_run_shows_the_file_and_writes_nothing_at_all() {
    let rig = machine();
    let mut given = args(&rig);
    given.dry_run = true;
    let (said, result) = run_yes(&rig, &given);
    assert_eq!(result.unwrap(), Output::default());
    assert!(said.contains("This is the configuration:"));
    assert!(said.contains("--dry-run: nothing was written"));
    assert!(said.contains("would offer the hooks of claude-code, kiro, copilot"));
    assert!(!config_file(&rig).exists());
    assert!(!rig.dir.path().join("home/.claude/settings.json").exists());
    assert!(!rig.dir.path().join("state").exists());
}

#[test]
fn a_dry_run_over_a_configuration_shows_what_would_change() {
    let rig = machine();
    fs::write(config_file(&rig), CONFIG).unwrap();
    let mut given = args(&rig);
    given.dry_run = true;
    given.yes = true;
    let (said, result) = run_yes(&rig, &given);
    assert!(result.is_ok());
    assert!(said.contains("the tokendealer configuration"));
    assert!(said.contains("- "));
    assert_eq!(fs::read_to_string(config_file(&rig)).unwrap(), CONFIG);
}

#[test]
fn a_configuration_that_is_there_is_shown_without_the_values_of_an_env() {
    let with_env = format!("{CONFIG}env = {{ EXAMPLE_API_TOKEN = \"s3cr3t\" }}\n");
    Config::parse(&with_env).unwrap();
    for (dry_run, force) in [(true, false), (false, false), (false, true)] {
        let rig = machine();
        fs::write(config_file(&rig), &with_env).unwrap();
        let mut given = args(&rig);
        (given.yes, given.dry_run, given.force) = (true, dry_run, force);
        let (said, _) = run_yes(&rig, &given);
        assert!(
            said.contains("- env = { EXAMPLE_API_TOKEN = \"…\" }\n"),
            "{said}"
        );
        assert!(!said.contains("s3cr3t"), "{said}");
    }
}

#[test]
fn a_configuration_the_loader_refuses_is_not_shown_at_all() {
    // The header is misspelt, so `config check` refuses the file for an
    // unknown key, and the table below it is where the token stands.
    let misspelt = format!("{CONFIG}\n[env]\nEXAMPLE_API_TOKEN = \"s3cr3t\"\n");
    assert!(Config::parse(&misspelt).is_err());
    for (dry_run, force) in [(true, false), (false, false), (false, true)] {
        let rig = machine();
        fs::write(config_file(&rig), &misspelt).unwrap();
        let mut given = args(&rig);
        (given.yes, given.dry_run, given.force) = (true, dry_run, force);
        let (said, _) = run_yes(&rig, &given);
        assert!(!said.contains("s3cr3t"), "{said}");
        assert!(!said.contains("EXAMPLE_API_TOKEN"), "{said}");
        assert!(said.contains("- …\n"), "{said}");
        assert!(said.contains("The file that is there is not a valid configuration"));
    }
}

#[test]
fn yes_takes_every_default_and_writes_a_configuration_that_loads() {
    let rig = machine();
    let mut given = args(&rig);
    given.yes = true;
    let (said, result) = run_yes(&rig, &given);
    result.unwrap();
    let config = Config::load(&config_file(&rig)).unwrap();
    assert_eq!(config.profiles.len(), 2);
    assert!(!said.contains("Numbers, separated"));
}

#[test]
fn yes_refuses_to_replace_a_configuration_and_leaves_it_as_it_was() {
    let rig = machine();
    fs::write(config_file(&rig), CONFIG).unwrap();
    let mut given = args(&rig);
    given.yes = true;
    let (said, result) = run_yes(&rig, &given);
    let error = result.unwrap_err();
    assert_eq!(error.exit_code(), 3, "{said}");
    assert!(error.to_string().contains("--force"));
    assert_eq!(fs::read_to_string(config_file(&rig)).unwrap(), CONFIG);
    assert!(!rig.dir.path().join("home/.claude/settings.json").exists());
}

#[test]
fn force_replaces_the_configuration_and_keeps_a_backup() {
    let rig = machine();
    fs::write(config_file(&rig), CONFIG).unwrap();
    let mut given = args(&rig);
    given.yes = true;
    given.force = true;
    let (said, result) = run_yes(&rig, &given);
    result.unwrap();
    assert!(said.contains("written, backup at"), "{said}");
    let backup = rig
        .dir
        .path()
        .join("config.toml.tokendealer-backup-1800000000");
    assert_eq!(fs::read_to_string(backup).unwrap(), CONFIG);
    let config = Config::load(&config_file(&rig)).unwrap();
    assert_eq!(config.pots.len(), 3);
}

#[test]
fn a_person_who_is_asked_and_says_no_leaves_everything_as_it_was() {
    let rig = machine();
    fs::write(config_file(&rig), CONFIG).unwrap();
    let (said, result) = run_with(&rig, &answers_taking_the_group(), &args(&rig));
    assert_eq!(result.unwrap(), Output::default());
    assert!(said.contains("Nothing was written."));
    assert_eq!(fs::read_to_string(config_file(&rig)).unwrap(), CONFIG);
}

#[test]
fn a_person_who_is_asked_and_says_yes_replaces_it_with_a_backup() {
    let rig = machine();
    fs::write(config_file(&rig), CONFIG).unwrap();
    let ask = Scripted::new(&answers_taking_the_group()).when("Replace it", "y");
    let (said, result) = run_asked(&rig, ask, &args(&rig));
    result.unwrap();
    assert!(said.contains("written, backup at"), "{said}");
    let backups = fs::read_dir(rig.dir.path())
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_string_lossy().contains("tokendealer-backup")
        })
        .count();
    assert_eq!(backups, 1);
    assert_eq!(Config::load(&config_file(&rig)).unwrap().pots.len(), 3);
}

#[test]
fn running_it_again_changes_nothing_and_says_so() {
    let rig = machine();
    let mut given = args(&rig);
    given.yes = true;
    run_yes(&rig, &given).1.unwrap();
    let before = fs::read_to_string(config_file(&rig)).unwrap();
    let (said, result) = run_yes(&rig, &given);
    result.unwrap();
    assert!(said.contains("already holds exactly this"));
    assert!(!said.contains("backup at"), "{said}");
    assert_eq!(fs::read_to_string(config_file(&rig)).unwrap(), before);
}

#[test]
fn running_it_again_still_installs_the_hooks_that_are_missing() {
    let rig = machine();
    let mut given = args(&rig);
    given.yes = true;
    run_yes(&rig, &given).1.unwrap();
    let settings = rig.dir.path().join("home/.claude/settings.json");
    fs::remove_file(&settings).unwrap();
    let (said, result) = run_yes(&rig, &given);
    result.unwrap();
    assert!(said.contains("already holds exactly this"), "{said}");
    assert!(settings.is_file(), "{said}");
    assert!(said.contains("Checking what is in place:"), "{said}");
}

#[test]
fn declining_to_replace_a_different_configuration_still_stops_there() {
    let rig = machine();
    fs::write(config_file(&rig), CONFIG).unwrap();
    let ask = Scripted::new(&answers_taking_the_group()).when("Replace it", "n");
    let (said, result) = run_asked(&rig, ask, &args(&rig));
    result.unwrap();
    assert!(said.contains("Nothing was written."), "{said}");
    assert!(!said.contains("Checking what is in place:"), "{said}");
}

#[test]
fn the_words_that_skip_the_scan_name_no_directory() {
    let rig = machine();
    let cwd = rig.dir("work");
    let words = [Path::new(""), Path::new("-")];
    let skipped = rig.scene(&cwd, |scene| words.map(|word| scan_dir(word, scene)));
    assert_eq!(skipped, [None, None]);
}

#[cfg(unix)]
#[test]
fn a_scan_directory_that_is_not_utf8_is_kept_as_it_was_given() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let rig = machine();
    let cwd = rig.dir("work");
    let odd = Path::new(OsStr::from_bytes(b"example-\xe9"));
    let kept = rig.scene(&cwd, |scene| scan_dir(odd, scene));
    assert_eq!(kept, Some(cwd.join(odd)));
}

#[test]
fn a_person_can_decline_to_write_a_new_file() {
    let rig = machine();
    let ask = Scripted::new(&answers_taking_the_group()).when("Write it to", "n");
    let (said, result) = run_asked(&rig, ask, &args(&rig));
    result.unwrap();
    assert!(said.contains("Nothing was written."), "{said}");
    assert!(!config_file(&rig).exists());
}

#[test]
fn a_person_can_decline_the_hooks_of_a_client() {
    let rig = machine();
    let ask =
        Scripted::new(&answers_taking_the_group()).when("Install the hooks of claude-code", "n");
    let (said, result) = run_asked(&rig, ask, &args(&rig));
    result.unwrap();
    let skipped = said.contains("Skipped; later: `tokendealer install claude-code --apply`.");
    assert!(skipped, "{said}");
    assert!(!rig.dir.path().join("home/.claude/settings.json").exists());
    assert!(
        rig.dir
            .path()
            .join("home/.kiro/hooks/tokendealer.json")
            .is_file()
    );
}

#[test]
fn the_hooks_are_offered_for_the_clients_that_have_a_pot_and_for_no_other() {
    // Only Kiro is installed, so the configuration gets a Kiro pot alone.
    let mut rig = Rig::new(None);
    let bin = rig.dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    installed(&bin, "kiro-cli");
    rig.env
        .insert("PATH".to_string(), bin.to_string_lossy().into_owned());
    rig.dir("src");
    let (said, result) = run_with(&rig, &[], &args(&rig));
    result.unwrap();
    let config = Config::load(&config_file(&rig)).unwrap();
    let clients: Vec<String> = config
        .pots
        .iter()
        .map(|pot| pot.client.to_string())
        .collect();
    assert_eq!(clients, ["kiro"], "{said}");
    assert!(said.contains("Install the hooks of kiro now?"), "{said}");
    assert!(!said.contains("Install the hooks of claude-code"), "{said}");
    assert!(!said.contains("Install the hooks of copilot"), "{said}");
    let home = rig.dir.path().join("home");
    assert!(home.join(".kiro/hooks/tokendealer.json").is_file());
    assert!(!home.join(".claude/settings.json").exists());
}

#[test]
fn a_hook_install_that_fails_is_reported_and_sets_the_exit_code() {
    let rig = machine();
    fs::create_dir_all(rig.dir.path().join("home/.claude")).unwrap();
    fs::write(
        rig.dir.path().join("home/.claude/settings.json"),
        "{ // note\n}",
    )
    .unwrap();
    let mut given = args(&rig);
    given.yes = true;
    let (said, result) = run_yes(&rig, &given);
    let output = result.unwrap();
    assert_eq!(output.code, 4, "{said}");
    assert!(
        said.contains("JSON with comments") || said.contains("comment"),
        "{said}"
    );
    // The other clients were still installed.
    assert!(
        rig.dir
            .path()
            .join("home/.kiro/hooks/tokendealer.json")
            .is_file()
    );
}

#[test]
fn a_failing_check_after_the_install_sets_the_exit_code() {
    // Kiro has a directory and no program: its hooks can be written and the
    // check still fails. Nothing is offered by default for such a client, so
    // the person says yes.
    let mut rig = Rig::new(None);
    let bin = rig.dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    rig.dir(".kiro");
    rig.env
        .insert("PATH".to_string(), bin.to_string_lossy().into_owned());
    let mut given = args(&rig);
    given.scan = None;
    let ask = Scripted::new(&[])
        .when("Directory to read", "-")
        .when("Set up a pot for kiro", "y")
        .when("Install the hooks of kiro", "y");
    let (said, result) = run_asked(&rig, ask, &given);
    assert_eq!(result.unwrap().code, 1, "{said}");
    assert!(said.contains("!! kiro: kiro-cli is not on PATH"), "{said}");
}

#[test]
fn the_directory_to_scan_is_asked_for_and_a_dash_skips_it() {
    let rig = machine();
    let mut given = args(&rig);
    given.scan = None;
    let ask = Scripted::new(&[]).when("Directory to read", "-");
    let (said, result) = run_asked(&rig, ask, &given);
    assert!(result.is_ok());
    assert!(said.contains("Directory to read repository remotes from"));
    assert!(!said.contains("Reading the remotes"));
}

#[test]
fn the_directory_to_scan_defaults_to_the_parent_of_the_current_one() {
    let rig = machine();
    let mut given = args(&rig);
    given.scan = None;
    // The current directory is `home/work`, so the parent is the home
    // directory, written with a tilde in the question.
    let (said, _) = run_with(&rig, &[], &given);
    assert!(
        said.contains(
            "Directory to read repository remotes from, for profile rules (- to skip) [~]: "
        ),
        "{said}"
    );
    assert!(said.contains("Reading the remotes of the repositories below"));
}

#[test]
fn a_scan_directory_that_is_not_one_is_said_and_skipped() {
    let rig = machine();
    let mut given = args(&rig);
    given.scan = Some(PathBuf::from("no-such-directory"));
    let (said, result) = run_with(&rig, &[], &given);
    assert!(result.is_ok());
    assert!(said.contains("is not a directory; no remotes read."));
}

#[test]
fn a_relative_scan_directory_starts_at_the_current_directory() {
    let rig = machine();
    let work = rig.dir("work");
    let nested = work.join("deeper");
    fs::create_dir_all(nested.join("r/.git")).unwrap();
    fs::write(nested.join("r/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        nested.join("r/.git/config"),
        "[remote \"o\"]\n\turl = https://code.example.com/example-user/r.git\n",
    )
    .unwrap();
    let mut given = args(&rig);
    given.scan = Some(Path::new("deeper").to_path_buf());
    let (said, _) = run_with(&rig, &[], &given);
    assert!(
        said.contains("1) code.example.com/example-user (1 repository)"),
        "{said}"
    );
}

#[test]
fn questions_need_a_terminal_unless_yes_asks_none() {
    assert!(require_terminal(true, false).is_ok());
    assert!(require_terminal(false, true).is_ok());
    let error = require_terminal(false, false).unwrap_err();
    assert_eq!(error.exit_code(), 2);
    assert!(error.to_string().contains("--yes"));
}

/// What the person is told, in the order setup runs: discovery before the
/// questions, the file before the writing, the hooks before the check.
#[test]
fn the_steps_run_in_their_order() {
    let rig = machine();
    let mut given = args(&rig);
    given.yes = true;
    let (said, result) = run_yes(&rig, &given);
    result.unwrap();
    let at = |needle: &str| {
        said.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {said}"))
    };
    let order = [
        at("Found on this machine:"),
        at("Reading the remotes"),
        at("This is the configuration:"),
        at("config.toml: written"),
        at("settings.json: written"),
        at("Checking what is in place:"),
        at("Next:"),
    ];
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
}

/// The trait object is what the questions are put to.
#[test]
fn the_questions_are_put_to_any_ask() {
    fn takes(_: &mut dyn Ask) {}
    takes(&mut Scripted::new(&[]));
    takes(&mut Defaults::new(Vec::new()));
}
