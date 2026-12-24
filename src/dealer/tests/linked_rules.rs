//! Rules written through a link or in another letter case.

use super::*;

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
fn a_path_rule_written_through_a_link_still_holds_for_a_directory_that_was_removed() {
    let (machine, repo) = machine_with_linked_rule();
    // A session goes on firing hooks from a worktree that was deleted under
    // it, by the path it was started in.
    let gone = machine.dirs.home.join("linked").join("gone");
    let found = profile_of(&machine, None, &gone).unwrap().unwrap();
    assert_eq!(found.profile, "work");
    std::fs::remove_dir(&repo).unwrap();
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
