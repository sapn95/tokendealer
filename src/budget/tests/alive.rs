//! The mark of a run under way.

use super::super::alive::{Alive, is_gone};

#[test]
fn a_run_is_under_way_for_as_long_as_its_mark_lives() {
    let root = tempfile::tempdir().unwrap();
    let mark = Alive::mark(root.path(), "run-1").unwrap();
    assert!(!is_gone(root.path(), "run-1"));
    drop(mark);
    let left = std::fs::read_dir(root.path().join("runs")).unwrap();
    assert_eq!(left.count(), 0);
    assert!(is_gone(root.path(), "run-1"));
}

#[test]
fn a_file_nobody_holds_is_of_a_run_that_is_gone_and_is_removed() {
    // What a process that was killed leaves behind.
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("runs").join("run-1.lock");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "").unwrap();
    assert!(is_gone(root.path(), "run-1"));
    assert!(!file.exists());
}

#[test]
fn a_run_cannot_be_marked_twice() {
    let root = tempfile::tempdir().unwrap();
    let _mark = Alive::mark(root.path(), "run-1").unwrap();
    assert!(Alive::mark(root.path(), "run-1").is_err());
}
