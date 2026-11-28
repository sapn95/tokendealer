//! What the project file of the task's tree changes about a hand-over.

use super::*;
use crate::project::FILE_NAME;

/// A project file in `dir`, for its owner alone.
fn project_file(dir: &Path, text: &str) {
    let file = dir.join(FILE_NAME);
    fs::write(&file, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

/// A request for `mode` from `dir`.
fn asking(dir: &Path, mode: RunMode) -> RunRequest {
    RunRequest {
        mode,
        ..request(dir)
    }
}

#[test]
fn a_project_file_lowers_the_mode_a_task_may_ask_for() {
    let machine = Machine::new("max_mode = \"write\"", POTS);
    let repo = machine.dir("work/repo");
    assert!(chosen(&machine, &asking(&repo, RunMode::Write)).is_ok());
    project_file(&repo, "[settings]\nmax_mode = \"read\"\n");
    let reason = refusal(chosen(&machine, &asking(&repo, RunMode::Write)));
    assert!(reason.starts_with("the mode write is above settings.max_mode, which is read"));
    assert!(chosen(&machine, &asking(&repo, RunMode::Read)).is_ok());
}

#[test]
fn a_project_file_does_not_lower_the_mode_for_a_task_elsewhere() {
    let machine = Machine::new("max_mode = \"write\"", POTS);
    project_file(
        &machine.dir("work/repo"),
        "[settings]\nmax_mode = \"read\"\n",
    );
    let other = machine.dir("work/other");
    assert!(chosen(&machine, &asking(&other, RunMode::Write)).is_ok());
}

#[test]
fn a_project_file_cannot_raise_the_mode_it_is_refused_instead() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    project_file(&repo, "[settings]\nmax_mode = \"write\"\n");
    let error = chosen(&machine, &asking(&repo, RunMode::Read)).unwrap_err();
    assert_eq!(error.exit_code(), 4);
    assert!(error.to_string().contains("only lower it"), "{error}");
}

#[test]
fn a_project_file_that_is_not_valid_stops_a_task_even_without_a_mode() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    project_file(&repo, "texts = 1\n");
    let error = chosen(&machine, &request(&repo)).unwrap_err();
    assert!(error.to_string().contains(FILE_NAME), "{error}");
}

#[test]
fn a_project_file_that_names_a_profile_gives_a_task_that_profile() {
    let machine = machine();
    let repo = machine.dir("elsewhere/repo");
    project_file(&machine.dir("elsewhere"), "profile = \"work\"\n");
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_rule_beats_the_profile_of_a_project_file_for_a_task_as_well() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    project_file(&machine.dir("work"), "profile = \"private\"\n");
    let decision = chosen(&machine, &request(&repo)).unwrap();
    assert_eq!(decision, goes_to("kiro-work", "work"));
}

#[test]
fn a_broken_project_file_in_the_directory_of_the_calling_session_stops_the_task() {
    let mut machine = Machine::new("max_mode = \"write\"", POTS);
    let repo = machine.dir("work/repo");
    let elsewhere = machine.dir("elsewhere");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    // The file widens max_mode, so it is not valid. The task's own directory
    // has none, and the rules would give the session the profile work.
    project_file(&repo, "[settings]\nmax_mode = \"full\"\n");
    let error = chosen(&machine, &request(&elsewhere)).unwrap_err();
    assert_eq!(error.exit_code(), 4, "{error}");
    assert!(error.to_string().contains(FILE_NAME), "{error}");
}

#[cfg(unix)]
#[test]
fn a_directory_that_cannot_be_searched_stops_the_task_and_not_a_hook() {
    use std::os::unix::fs::PermissionsExt;
    let machine = Machine::new("max_mode = \"write\"", POTS);
    let repo = machine.dir("work/repo");
    project_file(&repo, "[settings]\nmax_mode = \"read\"\n");
    let shut = machine.dir("work/repo/shut");
    let inner = machine.dir("work/repo/shut/inner");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o600)).unwrap();
    let blind = fs::metadata(inner.join(FILE_NAME))
        .is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound);
    let result = chosen(&machine, &asking(&inner, RunMode::Write));
    let effective = machine.with(|world| {
        crate::dealer::effective_in(world, &crate::dealer::resolved_dir(&inner)).found
    });
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).unwrap();
    if !blind {
        // Root searches every directory.
        return;
    }
    let error = result.unwrap_err();
    assert_eq!(error.exit_code(), 4, "{error}");
    assert!(error.to_string().contains("cannot be searched"), "{error}");
    // The hook only ignores it.
    assert!(matches!(effective, crate::project::Found::Ignored { .. }));
}

#[test]
fn the_limit_of_the_calling_sessions_own_tree_bounds_a_task_sent_elsewhere() {
    let mut machine = Machine::new("max_mode = \"write\"", POTS);
    let repo = machine.dir("work/repo");
    let elsewhere = machine.dir("elsewhere");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    project_file(&repo, "[settings]\nmax_mode = \"read\"\n");
    // The task's own directory has no file, so its limit is `write`.
    let reason = refusal(chosen(&machine, &asking(&elsewhere, RunMode::Write)));
    assert!(
        reason.starts_with("the mode write is above settings.max_mode, which is read"),
        "{reason}"
    );
    assert!(chosen(&machine, &asking(&elsewhere, RunMode::Read)).is_ok());
}

#[test]
fn the_lower_limit_of_the_two_trees_holds_whichever_tree_has_it() {
    let mut machine = Machine::new("max_mode = \"full\"", POTS);
    let repo = machine.dir("work/repo");
    let task = machine.dir("work/task");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    project_file(&repo, "[settings]\nmax_mode = \"write\"\n");
    project_file(&task, "[settings]\nmax_mode = \"read\"\n");
    // The task's tree has the lower limit.
    assert!(chosen(&machine, &asking(&task, RunMode::Write)).is_err());
    assert!(chosen(&machine, &asking(&task, RunMode::Read)).is_ok());
    // And the other way round: the session's tree has the lower limit.
    fs::remove_file(task.join(FILE_NAME)).unwrap();
    project_file(&repo, "[settings]\nmax_mode = \"read\"\n");
    project_file(&task, "[settings]\nmax_mode = \"write\"\n");
    assert!(chosen(&machine, &asking(&task, RunMode::Write)).is_err());
    assert!(chosen(&machine, &asking(&task, RunMode::Read)).is_ok());
}

#[test]
fn a_task_in_the_directory_of_the_calling_session_is_judged_once() {
    let mut machine = Machine::new("max_mode = \"write\"", POTS);
    let repo = machine.dir("work/repo");
    called_from_session(&mut machine, |record| record.cwd = recorded(&repo));
    project_file(&repo, "[settings]\nmax_mode = \"read\"\n");
    assert!(chosen(&machine, &asking(&repo, RunMode::Write)).is_err());
    assert!(chosen(&machine, &asking(&repo, RunMode::Read)).is_ok());
}

#[test]
fn a_stale_record_cannot_lift_the_limit_of_the_directory_the_task_starts_in() {
    // The record says the session works in a tree with no limit, which is
    // where it was when the record was written. `run` is started in a tree
    // that lowers the mode, which is where the session is now (the process
    // directory of a shell call is the session's own). The lower limit holds,
    // also when the recorded directory is gone.
    let mut machine = Machine::new("max_mode = \"full\"", POTS);
    let old = machine.dir("work/old");
    let now = machine.dir("work/now");
    called_from_session(&mut machine, |record| record.cwd = recorded(&old));
    project_file(&now, "[settings]\nmax_mode = \"read\"\n");
    assert!(chosen(&machine, &asking(&now, RunMode::Write)).is_err());
    fs::remove_dir_all(&old).unwrap();
    assert!(chosen(&machine, &asking(&now, RunMode::Write)).is_err());
    assert!(chosen(&machine, &asking(&now, RunMode::Read)).is_ok());
}
