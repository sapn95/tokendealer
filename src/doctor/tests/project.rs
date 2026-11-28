//! What `doctor` says about the project file of the current directory.

use super::*;
use crate::project::FILE_NAME;

/// A project file in `dir`, for its owner alone.
fn project_file(dir: &Path, text: &str) -> PathBuf {
    let file = dir.join(FILE_NAME);
    fs::write(&file, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    }
    file
}

/// What the check says for `dir` on `machine`.
fn check_for(machine: &Machine, dir: &Path) -> Option<Check> {
    machine.with(|world| project_check(world, dir))
}

#[test]
fn without_a_project_file_there_is_nothing_to_say() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    assert_eq!(check_for(&machine, &repo), None);
}

#[test]
fn a_project_file_that_applies_is_said_with_what_it_sets() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let file = project_file(
        &repo,
        "profile = \"work\"\n[settings]\non_mismatch = \"handover\"\nbrief = false\n",
    );
    let check = check_for(&machine, &repo).unwrap();
    let file = crate::dealer::resolved_dir(&file);
    assert_eq!(check.verdict, Verdict::Passed);
    assert_eq!(
        check.text,
        format!(
            "the project file {} applies: profile = work, on_mismatch = handover, brief = false",
            file.display()
        )
    );
}

#[test]
fn a_project_file_that_sets_nothing_says_so() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    project_file(&repo, "# nothing\n");
    let check = check_for(&machine, &repo).unwrap();
    assert!(
        check.text.ends_with("applies: sets nothing"),
        "{}",
        check.text
    );
}

#[test]
fn a_project_file_that_is_not_valid_is_a_failure_with_its_line() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    project_file(&repo, "[settings]\ntexts = 1\n");
    let check = check_for(&machine, &repo).unwrap();
    assert_eq!(check.verdict, Verdict::Failed);
    assert!(
        check
            .text
            .contains("is not valid, so none of it applies and run refuses")
    );
    assert!(check.text.contains("line 2: unknown key"), "{}", check.text);
}

#[cfg(unix)]
#[test]
fn a_project_file_that_is_passed_over_is_a_note_with_the_reason() {
    use std::os::unix::fs::PermissionsExt;
    let machine = machine();
    let repo = machine.dir("work/repo");
    let file = project_file(&repo, "[settings]\nbrief = false\n");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
    let check = check_for(&machine, &repo).unwrap();
    assert_eq!(check.verdict, Verdict::Note);
    assert!(
        check
            .text
            .contains("is not read: group or others may write to it"),
        "{}",
        check.text
    );
}

#[test]
fn the_report_holds_the_project_check_and_stays_healthy_for_a_file_that_applies() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    project_file(&repo, "[settings]\nbrief = false\n");
    let checks = machine.with(|world| report(world, &repo));
    assert!(
        checks
            .iter()
            .any(|check| check.text.contains("the project file"))
    );
    assert!(
        checks
            .iter()
            .all(|check| check.verdict != Verdict::Failed || !check.text.contains("project file"))
    );
}

#[test]
fn the_report_is_not_healthy_for_a_project_file_that_is_not_valid() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    project_file(&repo, "nonsense = 1\n");
    let checks = machine.with(|world| report(world, &repo));
    let failed = checks
        .iter()
        .any(|check| check.verdict == Verdict::Failed && check.text.contains("project file"));
    assert!(failed);
}
