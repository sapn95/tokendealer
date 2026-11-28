//! `install`: what a plan changes and how an applied file is reported.

use std::path::PathBuf;

use crate::cli::install::{changes, outcome_line};
use crate::clients::FilePlan;
use crate::install::Outcome;

/// A plan for the file `hooks.json` that turns `before` into `content`.
fn file_plan(before: Option<&str>, content: &str, backup: bool) -> FilePlan {
    FilePlan {
        path: PathBuf::from("/home/example-user/.example/hooks.json"),
        content: content.to_string(),
        what: "example hooks".to_string(),
        before: before.map(str::to_string),
        backup,
    }
}

#[test]
fn a_plan_changes_something_unless_the_file_is_as_planned_or_absent_as_planned() {
    assert!(changes(&file_plan(None, "new\n", false)));
    assert!(changes(&file_plan(Some("old\n"), "new\n", true)));
    assert!(changes(&file_plan(Some("old\n"), "", false)));
    assert!(!changes(&file_plan(Some("same\n"), "same\n", true)));
    assert!(!changes(&file_plan(None, "", false)));
}

/// The line `install --apply` prints for a plan that ended in `changed`
/// with this backup.
fn outcome_of(plan: &FilePlan, changed: bool, backup: Option<&str>) -> String {
    let outcome = Outcome {
        path: plan.path.clone(),
        changed,
        backup: backup.map(PathBuf::from),
    };
    outcome_line(plan, &outcome)
}

#[test]
fn the_line_about_an_applied_file_says_what_happened_and_where_the_backup_is() {
    let path = "/home/example-user/.example/hooks.json";
    let backup = "/home/example-user/.example/hooks.json.tokendealer-backup-1800000000";
    let written = file_plan(Some("old\n"), "new\n", true);
    let lines = [
        outcome_of(&written, true, Some(backup)),
        outcome_of(&file_plan(None, "new\n", false), true, None),
        outcome_of(&file_plan(Some("old\n"), "", false), true, None),
        outcome_of(&written, false, None),
    ];
    let expected = [
        format!("{path}: written, backup at {backup}\n"),
        format!("{path}: written\n"),
        format!("{path}: removed\n"),
        format!("{path}: unchanged\n"),
    ];
    assert_eq!(lines, expected);
}
