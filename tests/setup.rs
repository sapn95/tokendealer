//! End to end: `setup` on an invented machine.
//!
//! The built binary runs in a home directory of its own with stand-in
//! clients on its `PATH`. Nothing of the real user is read or written, and
//! no real client is started.

// Test code may fail loudly; that is what it is for.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::fs;
use std::path::PathBuf;

use common::Bench;

/// A machine with Claude Code and Copilot installed, a second Copilot
/// directory that is signed in, and a repository below `home/src`.
fn machine() -> Bench {
    let bench = Bench::bare();
    bench.installed("claude");
    bench.installed("copilot");
    let work = bench.dir(".copilot-work");
    fs::write(
        work.join("config.json"),
        r#"{"loggedInUsers":[{"login":"example-work-login"}]}"#,
    )
    .unwrap();
    let git = bench.dir("src/a/.git");
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        git.join("config"),
        "[remote \"origin\"]\n\turl = https://git.example.com/team/a.git\n",
    )
    .unwrap();
    bench
}

/// A start of `setup` with `PATH` cut down to the stand-ins in `bin`, so that
/// no client of the real machine can be found or started. `setup` needs no
/// other program.
fn setup<'a>(bench: &'a Bench, args: &[&str]) -> common::Call<'a> {
    let mut all = vec!["setup"];
    all.extend_from_slice(args);
    bench.call(&all).env("PATH", &bench.bin().to_string_lossy())
}

/// The directory `--scan` is given.
fn scan(bench: &Bench) -> String {
    bench.home().join("src").to_string_lossy().into_owned()
}

/// The backups of the configuration file.
fn backups(bench: &Bench) -> Vec<PathBuf> {
    let dir = bench.config_file().parent().unwrap().to_path_buf();
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains("tokendealer-backup"))
        .collect();
    found.sort();
    found
}

#[test]
fn a_dry_run_with_every_default_shows_what_it_found_and_what_it_would_write() {
    let bench = machine();
    let ran = setup(
        &bench,
        &["--yes", "--dry-run", "--scan", scan(&bench).as_str()],
    )
    .run();
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out.starts_with("Found on this machine:\n"),
        "{}",
        ran.out
    );
    assert!(ran.out.contains("claude-code: claude at "));
    assert!(
        ran.out
            .contains("~/.copilot-work: no hooks yet; signed in as example-work-login")
    );
    assert!(ran.out.contains("kiro: its program is not on PATH"));
    assert!(ran.out.contains("[[pot]]\nid = \"copilot-work\""));
    assert!(ran.out.contains("contains = \"example-work-login\""));
    assert!(ran.out.contains("--dry-run: nothing was written"));
    assert!(!bench.config_file().exists());
    assert!(!bench.state().exists());
    assert!(!bench.home().join(".claude").join("settings.json").exists());
}

#[test]
fn the_text_of_a_dry_run_is_a_configuration_the_binary_reads_back() {
    let bench = machine();
    let ran = setup(
        &bench,
        &["--yes", "--dry-run", "--scan", scan(&bench).as_str()],
    )
    .run();
    let start = ran
        .out
        .find("# tokendealer configuration, written")
        .unwrap();
    let end = ran.out.find("--dry-run: nothing was written").unwrap();
    bench.write_config(&ran.out[start..end]);
    let check = bench.call(&["config", "check"]).run();
    assert_eq!(check.code, 0, "{}", check.err);
}

#[test]
fn setup_with_yes_writes_the_file_and_the_hooks_and_ends_healthy() {
    let bench = machine();
    let ran = setup(&bench, &["--yes", "--scan", scan(&bench).as_str()]).run();
    assert_eq!(ran.code, 0, "{}\n{}", ran.out, ran.err);
    assert!(bench.config_file().is_file());
    assert!(bench.home().join(".claude").join("settings.json").is_file());
    assert!(
        bench
            .home()
            .join(".copilot-work/hooks/tokendealer.json")
            .is_file()
    );
    assert!(ran.out.contains("Checking what is in place:"));
    // The same PATH as setup had, so a client installed on this machine
    // cannot change what doctor finds.
    let doctor = bench
        .call(&["doctor"])
        .env("PATH", &bench.bin().to_string_lossy())
        .run();
    assert_eq!(doctor.code, 0, "{}", doctor.out);
}

#[cfg(unix)]
#[test]
fn the_written_file_is_for_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let bench = machine();
    setup(&bench, &["--yes", "--scan", scan(&bench).as_str()]).run();
    let mode = fs::metadata(bench.config_file())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_second_run_with_yes_refuses_to_replace_and_force_replaces_with_a_backup() {
    let bench = machine();
    bench.write_config("version = 1\n# mine\n");
    let dir = scan(&bench);
    let refused = setup(&bench, &["--yes", "--scan", dir.as_str()]).run();
    assert_eq!(refused.code, 3, "{}", refused.out);
    assert!(
        refused.err.starts_with("tokendealer: refused: "),
        "{}",
        refused.err
    );
    assert!(refused.err.contains("--force"));
    assert_eq!(
        fs::read_to_string(bench.config_file()).unwrap(),
        "version = 1\n# mine\n"
    );
    assert!(backups(&bench).is_empty());
    let forced = setup(
        &bench,
        &["--yes", "--force", "--scan", scan(&bench).as_str()],
    )
    .run();
    assert_eq!(forced.code, 0, "{}\n{}", forced.out, forced.err);
    let kept = backups(&bench);
    assert_eq!(kept.len(), 1);
    assert_eq!(
        fs::read_to_string(&kept[0]).unwrap(),
        "version = 1\n# mine\n"
    );
}

#[test]
fn questions_without_a_terminal_and_without_yes_are_refused() {
    let bench = machine();
    let ran = setup(&bench, &["--scan", scan(&bench).as_str()])
        .input("\n\n\n")
        .run();
    assert_eq!(ran.code, 2, "{}", ran.out);
    assert!(ran.err.contains("needs a terminal"), "{}", ran.err);
    assert!(ran.err.contains("--yes"));
    assert!(!bench.config_file().exists());
}

#[test]
fn the_help_says_what_each_option_does() {
    let bench = Bench::bare();
    let ran = setup(&bench, &["--help"]).run();
    assert_eq!(ran.code, 0);
    for needle in [
        "--yes",
        "--dry-run",
        "--force",
        "--scan <DIR>",
        "never written over",
        "backup",
    ] {
        assert!(ran.out.contains(needle), "{needle}: {}", ran.out);
    }
}

#[test]
fn the_top_level_help_lists_the_command() {
    let bench = Bench::bare();
    let ran = bench.call(&["--help"]).run();
    assert!(ran.out.contains("setup"), "{}", ran.out);
}

#[cfg(unix)]
#[test]
fn a_client_on_the_system_path_is_never_found_or_started() {
    let bench = machine();
    // A stand-in that writes down the PATH it is started with.
    let note = bench.notes().join("claude.path");
    bench.stand_in(
        "claude",
        &format!("printf '%s' \"$PATH\" > '{}'\nexit 0", note.display()),
    );
    let ran = setup(
        &bench,
        &["--yes", "--dry-run", "--scan", scan(&bench).as_str()],
    )
    .run();
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        fs::read_to_string(&note).unwrap(),
        bench.bin().to_string_lossy()
    );
}
