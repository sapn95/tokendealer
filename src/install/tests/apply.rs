//! Writing a planned file.

use super::*;

#[test]
fn unchanged_content_writes_nothing_and_makes_no_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "{}\n").unwrap();
    let outcome = apply(&plan(&path, Some("{}\n"), "{}\n"), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: false,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(names(dir.path()), ["hooks.json"]);
}

#[test]
fn changed_content_is_put_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    let outcome = apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    assert!(outcome.changed);
    assert_eq!(fs::read(&path).unwrap(), b"new\n");
}

#[test]
fn a_file_changed_since_the_plan_was_made_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "edited by the user\n").unwrap();
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"edited by the user\n");
    assert_eq!(names(dir.path()), ["settings.json"]);
}

#[test]
fn a_file_that_grew_since_the_plan_was_made_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "old\nand more\n").unwrap();
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"old\nand more\n");
}

#[test]
fn a_file_that_appeared_since_the_plan_was_made_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "").unwrap();
    let refused = apply(&plan(&path, None, "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"");
}

#[test]
fn a_file_that_vanished_since_the_plan_was_made_is_not_written_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(names(dir.path()), [""; 0]);
}

#[test]
fn a_file_that_already_holds_the_planned_content_by_another_hand_is_still_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "new\n").unwrap();
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
}

#[test]
fn the_backup_holds_the_old_bytes_exactly() {
    let old = "{\r\n  \"example\": \"Büro\"\r\n}";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, old).unwrap();
    let outcome = apply(&plan(&path, Some(old), "{}\n"), NOW).unwrap();
    assert_eq!(fs::read(outcome.backup.unwrap()).unwrap(), old.as_bytes());
}

#[test]
fn the_backup_is_named_after_the_file_and_the_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    let outcome = apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    let expected = dir
        .path()
        .join(format!("hooks.json.tokendealer-backup-{NOW}"));
    assert_eq!(outcome.backup, Some(expected));
}

#[test]
fn a_file_that_is_ours_alone_is_replaced_without_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokendealer.json");
    fs::write(&path, "old\n").unwrap();
    let outcome = apply(&own_file(&path, "old\n", "new\n"), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: true,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(names(dir.path()), ["tokendealer.json"]);
    assert_eq!(fs::read(&path).unwrap(), b"new\n");
}

#[test]
fn a_new_file_in_a_missing_directory_is_created_without_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example").join("hooks").join("hooks.json");
    let outcome = apply(&plan(&path, None, "new\n"), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: true,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(fs::read(&path).unwrap(), b"new\n");
}

#[test]
fn no_temporary_file_is_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    let backup = format!("hooks.json.tokendealer-backup-{NOW}");
    assert_eq!(names(dir.path()), ["hooks.json".to_string(), backup]);
}

/// Change the file at `path` from `old` to `new` at [`NOW`] and return
/// where its backup went.
fn changed_with_backup(path: &Path, old: &str, new: &str) -> PathBuf {
    let outcome = apply(&plan(path, Some(old), new), NOW).unwrap();
    outcome.backup.unwrap()
}

#[test]
fn a_backup_from_the_same_second_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "first\n").unwrap();
    let backup = changed_with_backup(&path, "first\n", "second\n");
    changed_with_backup(&path, "second\n", "third\n");
    assert_eq!(fs::read(&backup).unwrap(), b"first\n");
}

#[test]
fn a_second_change_in_the_same_second_gets_a_numbered_backup_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "first\n").unwrap();
    changed_with_backup(&path, "first\n", "second\n");
    let second = changed_with_backup(&path, "second\n", "third\n");
    let third = changed_with_backup(&path, "third\n", "fourth\n");
    let numbered = |count: u32| {
        dir.path()
            .join(format!("hooks.json.tokendealer-backup-{NOW}.{count}"))
    };
    assert_eq!((second.clone(), third), (numbered(1), numbered(2)));
    assert_eq!(fs::read(second).unwrap(), b"second\n");
    assert_eq!(fs::read(&path).unwrap(), b"fourth\n");
}

#[test]
fn a_change_is_refused_once_one_second_holds_too_many_backups() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    let taken = |suffix: String| {
        let name = format!("hooks.json.tokendealer-backup-{NOW}{suffix}");
        fs::write(dir.path().join(name), "kept\n").unwrap();
    };
    taken(String::new());
    (1..MAX_BACKUPS_PER_SECOND).for_each(|count| taken(format!(".{count}")));
    let refused = apply(&plan(&path, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"old\n");
}

#[test]
fn empty_content_with_a_backup_empties_the_file_and_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    fs::write(&path, "old\n").unwrap();
    let outcome = apply(&plan(&path, Some("old\n"), ""), NOW).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"");
    assert_eq!(fs::read(outcome.backup.unwrap()).unwrap(), b"old\n");
}

#[test]
fn a_removal_deletes_the_file_and_says_that_it_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokendealer.json");
    fs::write(&path, "ours\n").unwrap();
    let outcome = apply(&removal(&path, Some("ours\n")), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: true,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(names(dir.path()), [""; 0]);
}

#[test]
fn a_removal_deletes_a_file_that_is_already_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokendealer.json");
    fs::write(&path, "").unwrap();
    let outcome = apply(&removal(&path, Some("")), NOW).unwrap();
    assert!(outcome.changed);
    assert_eq!(names(dir.path()), [""; 0]);
}

#[test]
fn a_removal_of_a_file_that_is_not_there_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks").join("tokendealer.json");
    let outcome = apply(&removal(&path, None), NOW).unwrap();
    let expected = Outcome {
        path: path.clone(),
        changed: false,
        backup: None,
    };
    assert_eq!(outcome, expected);
    assert_eq!(names(dir.path()), [""; 0]);
}

#[test]
fn a_removal_leaves_a_file_that_changed_since_the_plan_was_made() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokendealer.json");
    fs::write(&path, "edited by the user\n").unwrap();
    let refused = apply(&removal(&path, Some("ours\n")), NOW);
    assert!(is_io_error_at(&refused, &path));
    assert_eq!(fs::read(&path).unwrap(), b"edited by the user\n");
}

#[cfg(unix)]
#[test]
fn a_replaced_file_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "old\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
}

#[test]
fn a_temporary_file_that_is_already_there_is_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let temporary = dir.path().join("settings.json.tokendealer-tmp");
    fs::write(&temporary, "somebody else's\n").unwrap();
    let replaces = dir.path().join("settings.json");
    let refused = write_new(&temporary, "new\n", &replaces, Mode::Keep);
    assert!(is_io_error_at(&refused, &temporary));
    assert_eq!(fs::read(&temporary).unwrap(), b"somebody else's\n");
}

#[cfg(unix)]
#[test]
fn the_temporary_file_is_private_while_it_is_still_being_written() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let temporary = dir.path().join("settings.json.tokendealer-tmp");
    let replaces = dir.path().join("settings.json");
    // Nothing to take the permissions of: the file stays as it was created.
    write_new(&temporary, "secret\n", &replaces, Mode::Keep).unwrap();
    let mode = fs::metadata(&temporary).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "{mode:o}");
}

#[cfg(unix)]
#[test]
fn a_backup_can_be_read_by_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "old\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let outcome = apply(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    let backup = fs::metadata(outcome.backup.unwrap()).unwrap();
    assert_eq!(backup.permissions().mode() & 0o777, 0o600);
}

#[cfg(unix)]
#[test]
fn a_private_replacement_is_owner_only_from_its_creation_to_the_end() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let temporary = dir.path().join("config.toml.tokendealer-tmp");
    let replaces = dir.path().join("config.toml");
    fs::write(&replaces, "old\n").unwrap();
    fs::set_permissions(&replaces, fs::Permissions::from_mode(0o644)).unwrap();
    write_new(&temporary, "new\n", &replaces, Mode::Private).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&temporary), 0o600);
    let kept = dir.path().join("kept.json.tokendealer-tmp");
    write_new(&kept, "new\n", &replaces, Mode::Keep).unwrap();
    assert_eq!(mode(&kept), 0o644);
}

#[cfg(unix)]
#[test]
fn applying_privately_ends_owner_only_whatever_the_old_file_allowed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, "old\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    apply_private(&plan(&path, Some("old\n"), "new\n"), NOW).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(fs::read_to_string(&path).unwrap(), "new\n");
}

#[test]
fn a_private_replacement_that_cannot_be_renamed_leaves_no_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    // A directory in the place of the file: the rename onto it fails.
    let path = dir.path().join("config.toml");
    fs::create_dir(&path).unwrap();
    assert!(replace(&path, "new\n", Mode::Private).is_err());
    let left: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(left.len(), 1);
}
