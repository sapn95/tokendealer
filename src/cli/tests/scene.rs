//! What a command knows of its machine: the program, the file system, the
//! configuration and the lock it may wait for.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::support::{EXE, Rig};
use crate::cli::output::Output;
use crate::cli::scene::{Caller, Configuration, Program, configuration, program_from, same_file};
use crate::config::Config;
use crate::install;
use crate::store;

/// Two paths are one file when they are spelled the same.
fn same_text(one: &Path, other: &Path) -> bool {
    one == other
}

/// No two paths are one file.
fn never_same(_: &Path, _: &Path) -> bool {
    false
}

#[test]
fn a_program_that_path_finds_is_named_by_its_bare_word_and_installed_by_the_path_entry() {
    let link = PathBuf::from("/home/example-user/.local/bin/tokendealer");
    let real = PathBuf::from("/opt/example/versions/2/tokendealer");
    let always = |_: &Path, _: &Path| true;
    let program = program_from(Some(real), Some(link.clone()), &always, false);
    let expected = Program {
        path: link,
        word: "tokendealer".to_string(),
    };
    assert_eq!(program, expected);
}

#[test]
fn another_file_of_our_name_on_path_is_not_this_program() {
    let other = PathBuf::from("/usr/local/bin/tokendealer");
    let program = program_from(Some(PathBuf::from(EXE)), Some(other), &never_same, false);
    let expected = Program {
        path: PathBuf::from(EXE),
        word: EXE.to_string(),
    };
    assert_eq!(program, expected);
}

#[test]
fn a_program_that_is_not_on_path_is_named_by_its_path() {
    let program = program_from(Some(PathBuf::from(EXE)), None, &same_text, false);
    assert_eq!(program.word, EXE);
}

#[test]
fn a_program_path_a_shell_would_act_on_is_named_as_the_shown_word_of_the_platform() {
    let text = "/home/Example User/it's $(example)/tokendealer";
    let exe = PathBuf::from(text);
    for windows in [false, true] {
        let program = program_from(Some(exe.clone()), None, &same_text, windows);
        assert_eq!(program.word, install::shown_word(text, windows));
        assert_eq!(program.path, exe);
    }
}

#[test]
fn a_program_path_with_a_command_substitution_is_named_in_single_quotes() {
    let exe = PathBuf::from("/srv/$(example)/tokendealer");
    let program = program_from(Some(exe), None, &same_text, false);
    assert_eq!(program.word, "'/srv/$(example)/tokendealer'");
}

#[test]
fn a_process_that_cannot_tell_where_it_was_started_from_goes_by_its_name() {
    let program = program_from(None, None, &same_text, false);
    let expected = Program {
        path: PathBuf::from("tokendealer"),
        word: "tokendealer".to_string(),
    };
    assert_eq!(program, expected);
}

#[test]
fn a_path_that_does_not_exist_is_the_same_file_as_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    assert!(!same_file(&missing, &missing));
}

#[cfg(unix)]
#[test]
fn a_link_and_the_file_it_leads_to_are_the_same_file() {
    let dir = tempfile::tempdir().unwrap();
    let (real, link) = (dir.path().join("real"), dir.path().join("link"));
    fs::write(&real, "").unwrap();
    fs::write(dir.path().join("other"), "").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(same_file(&link, &real));
    assert!(!same_file(&link, &dir.path().join("other")));
}

#[cfg(unix)]
#[test]
fn two_hard_links_to_one_file_are_the_same_file() {
    let dir = tempfile::tempdir().unwrap();
    let (one, two) = (dir.path().join("one"), dir.path().join("two"));
    fs::write(&one, "same").unwrap();
    fs::hard_link(&one, &two).unwrap();
    // A copy has the same bytes and is another file.
    let copy = dir.path().join("copy");
    fs::copy(&one, &copy).unwrap();
    assert!(same_file(&one, &two));
    assert!(same_file(&two, &one));
    assert!(!same_file(&one, &copy));
}

#[test]
fn a_missing_configuration_file_is_told_from_one_that_does_not_parse() {
    let missing = Rig::new(None);
    let broken = Rig::new(Some("version = "));
    let kind = |rig: &Rig| match configuration(&rig.dir.path().join("config.toml")) {
        Configuration::Loaded(_) => "loaded",
        Configuration::Missing => "missing",
        Configuration::Broken => "broken",
    };
    let kinds = [kind(&missing), kind(&broken), kind(&Rig::configured())];
    assert_eq!(kinds, ["missing", "broken", "loaded"]);
}

#[test]
fn a_directory_in_place_of_the_configuration_file_counts_as_broken() {
    let rig = Rig::new(None);
    let file = rig.dir.path().join("config.toml");
    fs::create_dir(&file).unwrap();
    assert!(matches!(configuration(&file), Configuration::Broken));
}

#[test]
fn a_command_a_person_started_waits_seconds_for_the_lock_and_a_hook_does_not() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let waits = |caller: Caller| {
        rig.scene(&cwd, |scene| {
            let config = Config::load(&scene.dirs.config_file).unwrap();
            scene
                .with_world(&config, None, caller, |world| Ok(world.store.lock_wait()))
                .unwrap()
        })
    };
    assert_eq!(waits(Caller::Person), store::PATIENT_LOCK_WAIT);
    assert_eq!(waits(Caller::Client), Duration::from_millis(250));
    let in_world = rig.scene(&cwd, |scene| {
        let wait = std::cell::Cell::new(Duration::ZERO);
        scene
            .in_world(|world| {
                wait.set(world.store.lock_wait());
                Ok(Output::default())
            })
            .unwrap();
        wait.get()
    });
    assert_eq!(in_world, store::PATIENT_LOCK_WAIT);
}
