//! Pinning and unpinning.

use super::*;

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
