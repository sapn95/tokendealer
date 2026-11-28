//! The profile of a directory or a session.

use super::*;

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
