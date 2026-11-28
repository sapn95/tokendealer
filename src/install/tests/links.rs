//! Writing through symbolic links.

use super::*;

/// A settings file that holds `old`, kept in a directory of the user's own
/// and linked into the client's directory by a relative symbolic link, the
/// way a dotfiles repository does it. Returns the link and the real file.
#[cfg(unix)]
fn linked_file(dir: &Path, old: &str) -> (PathBuf, PathBuf) {
    let real = dir.join("dotfiles").join("settings.json");
    let link = dir.join("client").join("settings.json");
    fs::create_dir(dir.join("dotfiles")).unwrap();
    fs::create_dir(dir.join("client")).unwrap();
    fs::write(&real, old).unwrap();
    std::os::unix::fs::symlink("../dotfiles/settings.json", &link).unwrap();
    (link, real)
}

/// Whether there is a symbolic link at `path`.
#[cfg(unix)]
fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|entry| entry.file_type().is_symlink())
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_stays_a_link_when_its_file_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let (link, _) = linked_file(dir.path(), "old\n");
    apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
    assert!(is_link(&link));
}

#[cfg(unix)]
#[test]
fn the_file_a_symbolic_link_leads_to_gets_the_new_content() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "old\n");
    apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
    assert_eq!(fs::read(&real).unwrap(), b"new\n");
}

#[cfg(unix)]
#[test]
fn the_backup_of_a_linked_file_lies_next_to_the_real_file() {
    let dir = tempfile::tempdir().unwrap();
    let (link, _) = linked_file(dir.path(), "old\n");
    apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
    let backup = format!("settings.json.tokendealer-backup-{NOW}");
    assert_eq!(names(&dir.path().join("client")), ["settings.json"]);
    assert_eq!(
        names(&dir.path().join("dotfiles")),
        ["settings.json".to_string(), backup]
    );
}

#[cfg(unix)]
#[test]
fn the_outcome_names_the_path_of_the_plan_not_the_real_file() {
    let dir = tempfile::tempdir().unwrap();
    let (link, _) = linked_file(dir.path(), "old\n");
    let outcome = apply(&plan(&link, Some("old\n"), "new\n"), NOW).unwrap();
    assert_eq!(outcome.path, link);
}

#[cfg(unix)]
#[test]
fn a_linked_file_changed_since_the_plan_was_made_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "edited by the user\n");
    let refused = apply(&plan(&link, Some("old\n"), "new\n"), NOW);
    assert!(is_io_error_at(&refused, &link));
    assert_eq!(fs::read(&real).unwrap(), b"edited by the user\n");
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_that_is_not_there_yet_stays_a_link_and_gets_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "old\n");
    fs::remove_file(&real).unwrap();
    apply(&plan(&link, None, "new\n"), NOW).unwrap();
    assert!(is_link(&link));
    assert_eq!(fs::read(&real).unwrap(), b"new\n");
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_to_a_link_is_followed_to_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "old\n");
    let outer = dir.path().join("settings.json");
    std::os::unix::fs::symlink(&link, &outer).unwrap();
    apply(&plan(&outer, Some("old\n"), "new\n"), NOW).unwrap();
    assert!(is_link(&outer) && is_link(&link));
    assert_eq!(fs::read(&real).unwrap(), b"new\n");
}

#[cfg(unix)]
#[test]
fn links_that_lead_in_a_circle_are_an_error_that_names_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let (one, other) = (dir.path().join("one.json"), dir.path().join("other.json"));
    std::os::unix::fs::symlink("other.json", &one).unwrap();
    std::os::unix::fs::symlink("one.json", &other).unwrap();
    let refused = apply(&plan(&one, None, "new\n"), NOW);
    assert!(is_io_error_at(&refused, &one));
}

#[cfg(unix)]
#[test]
fn a_removal_deletes_the_link_and_not_the_file_it_leads_to() {
    let dir = tempfile::tempdir().unwrap();
    let (link, real) = linked_file(dir.path(), "ours\n");
    let outcome = apply(&removal(&link, Some("ours\n")), NOW).unwrap();
    assert!(outcome.changed);
    assert_eq!(names(&dir.path().join("client")), [""; 0]);
    assert_eq!(fs::read(&real).unwrap(), b"ours\n");
}

#[test]
fn a_path_without_a_file_name_is_an_error_that_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing").join("..");
    let refused = apply(&plan(&path, None, "new\n"), NOW);
    assert!(is_io_error_at(&refused, &path));
}
