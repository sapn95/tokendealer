//! Putting the configuration in place: a new file, one that is there, and
//! the backup.

use std::fs;

use crate::error::Error;
use crate::setup::ask::Scripted;
use crate::setup::{Decision, decide, plan, write};

/// The time the tests call now.
const NOW: i64 = 1_800_000_000;

/// A configuration file below a tempdir, with this content or none.
fn file_with(content: Option<&str>) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config").join("config.toml");
    if let Some(content) = content {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, content).unwrap();
    }
    (dir, file)
}

#[test]
fn a_plan_remembers_what_the_file_holds_now() {
    let (_dir, file) = file_with(Some("version = 1\n"));
    let planned = plan(&file, "version = 1\n# new\n").unwrap();
    assert_eq!(planned.before.as_deref(), Some("version = 1\n"));
    assert_eq!(planned.content, "version = 1\n# new\n");
    assert!(planned.backup);
    let (_dir, absent) = file_with(None);
    assert_eq!(plan(&absent, "x").unwrap().before, None);
}

#[test]
fn a_file_that_is_not_there_is_written_without_asking() {
    let (_dir, file) = file_with(None);
    let mut ask = Scripted::new(&[]);
    let planned = plan(&file, "new\n").unwrap();
    assert_eq!(
        decide(&mut ask, &planned, true, false).unwrap(),
        Decision::Write
    );
    assert!(ask.said.is_empty());
}

#[test]
fn a_file_that_already_holds_the_text_is_left_alone() {
    let (_dir, file) = file_with(Some("same\n"));
    let mut ask = Scripted::new(&[]);
    let planned = plan(&file, "same\n").unwrap();
    assert_eq!(
        decide(&mut ask, &planned, true, true).unwrap(),
        Decision::Unchanged
    );
    assert!(ask.said.contains("already holds exactly this"));
}

#[test]
fn nobody_to_ask_means_a_refusal_that_names_force_and_shows_the_change() {
    let (_dir, file) = file_with(Some("old\n"));
    let mut ask = Scripted::new(&[]);
    let planned = plan(&file, "new\n").unwrap();
    let error = decide(&mut ask, &planned, true, false).unwrap_err();
    assert!(matches!(error, Error::Policy(_)), "{error}");
    assert_eq!(error.exit_code(), 3);
    assert!(error.to_string().contains("--force"));
    assert!(ask.said.contains("- old\n"));
    assert!(ask.said.contains("+ new\n"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "old\n");
}

#[test]
fn force_replaces_without_asking_and_still_shows_the_change() {
    let (_dir, file) = file_with(Some("old\n"));
    let mut ask = Scripted::new(&[]);
    let planned = plan(&file, "new\n").unwrap();
    assert_eq!(
        decide(&mut ask, &planned, true, true).unwrap(),
        Decision::Write
    );
    assert!(ask.said.contains("+ new\n"));
}

#[test]
fn a_person_is_asked_and_no_is_the_default() {
    let (_dir, file) = file_with(Some("old\n"));
    let planned = plan(&file, "new\n").unwrap();
    let mut ask = Scripted::new(&[]);
    assert_eq!(
        decide(&mut ask, &planned, false, false).unwrap(),
        Decision::Keep
    );
    assert!(
        ask.said
            .contains("Replace it? The old file is kept as a backup (y/n) [n]: ")
    );
    let mut ask = Scripted::new(&["y"]);
    assert_eq!(
        decide(&mut ask, &planned, false, false).unwrap(),
        Decision::Write
    );
}

#[test]
fn a_new_file_is_written_in_a_new_directory_for_its_owner_only() {
    let (_dir, file) = file_with(None);
    let outcome = write(&plan(&file, "new\n").unwrap(), NOW).unwrap();
    assert!(outcome.changed);
    assert_eq!(outcome.backup, None);
    assert_eq!(fs::read_to_string(&file).unwrap(), "new\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode =
            |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
    }
}

#[test]
fn a_file_that_is_replaced_is_backed_up_and_ends_owner_only() {
    let (_dir, file) = file_with(Some("old\n"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let outcome = write(&plan(&file, "new\n").unwrap(), NOW).unwrap();
    assert!(outcome.changed);
    let backup = outcome.backup.unwrap();
    assert_eq!(
        backup.file_name().unwrap().to_string_lossy(),
        format!("config.toml.tokendealer-backup-{NOW}")
    );
    assert_eq!(fs::read_to_string(&backup).unwrap(), "old\n");
    assert_eq!(fs::read_to_string(&file).unwrap(), "new\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn a_file_that_changed_since_the_plan_is_not_written_over() {
    let (_dir, file) = file_with(Some("old\n"));
    let planned = plan(&file, "new\n").unwrap();
    fs::write(&file, "somebody else\n").unwrap();
    assert!(write(&planned, NOW).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "somebody else\n");
}

#[test]
fn a_file_that_appeared_since_the_plan_is_not_written_over() {
    let (_dir, file) = file_with(None);
    let planned = plan(&file, "new\n").unwrap();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "appeared\n").unwrap();
    let error = write(&planned, NOW).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("appeared while setup was asking")
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "appeared\n");
}

#[test]
fn a_directory_that_cannot_be_made_is_an_error_naming_it() {
    let (_dir, file) = file_with(None);
    let planned = plan(&file, "x").unwrap();
    // A file stands where the directory should be.
    fs::write(file.parent().unwrap(), "in the way").unwrap();
    let error = write(&planned, NOW).unwrap_err();
    assert_eq!(error.exit_code(), 1);
    assert!(
        error
            .to_string()
            .contains(&file.parent().unwrap().display().to_string())
    );
}

#[cfg(unix)]
#[test]
fn a_directory_that_takes_no_file_is_an_error_naming_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, file) = file_with(None);
    let planned = plan(&file, "x").unwrap();
    let dir = file.parent().unwrap();
    fs::create_dir_all(dir).unwrap();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
    let result = write(&planned, NOW);
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    // Whoever may write anywhere, as root may, is not stopped by the mode.
    if let Err(error) = result {
        assert!(error.to_string().contains("config.toml"));
    }
}

#[test]
fn a_plan_for_a_file_that_cannot_be_read_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    // A directory in place of the file.
    assert!(plan(dir.path(), "x").is_err());
}
