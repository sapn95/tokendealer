//! The one spelling of a directory: case, links, `.` and `..`.

use super::*;

#[test]
fn a_directory_that_is_not_there_is_not_said_to_ignore_case() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!ignores_case(&dir.path().join("example-missing")));
}

#[test]
fn a_path_without_a_letter_cannot_be_asked_whether_case_counts() {
    assert!(!ignores_case(Path::new("/")));
}

#[test]
fn a_directory_ignores_case_exactly_when_its_other_spelling_is_the_same_directory() {
    let dir = tempfile::tempdir().unwrap();
    let made = resolve_dir(&dir.path().join("example-dir"), dir.path());
    std::fs::create_dir(&made).unwrap();
    std::fs::write(made.join("marker"), "").unwrap();
    // The volume of the test says itself whether the other spelling
    // leads to the directory that was made.
    let other = made.to_string_lossy().to_ascii_uppercase();
    let same = Path::new(&other).join("marker").exists();
    // Linux gives a path back as it was asked for, so a volume there that
    // folds case is not recognised; see the limits at `ignores_case`.
    let expected = same && !cfg!(target_os = "linux");
    assert_eq!(ignores_case(&made), expected);
}

#[test]
fn the_same_directory_is_the_same_whatever_the_system() {
    assert!(same_dir("/tmp/checkout", "/tmp/checkout", false));
    assert!(same_dir("/tmp/checkout", "/tmp/checkout", true));
    assert!(!same_dir("/tmp/checkout", "/tmp/other", true));
}

#[test]
fn two_spellings_of_a_directory_are_the_same_one_on_windows_only() {
    let (written, reported) = ("c:/Users/example-user", "C:/users/Example-User");
    assert!(same_dir(written, reported, true));
    assert!(!same_dir(written, reported, false));
}

/// A fresh directory with the directories `names` in it, next to the test
/// binary so that nothing is left outside the cargo target directory. The
/// second value is the directory as the system itself spells it, because
/// the way there may lead through a link.
fn tree(names: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let binary = std::env::current_exe().unwrap();
    let dir = tempfile::tempdir_in(binary.parent().unwrap()).unwrap();
    for name in names {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    let real = plain(std::fs::canonicalize(dir.path()).unwrap(), cfg!(windows));
    (dir, real)
}

#[test]
fn a_relative_directory_is_resolved_below_the_base() {
    let (dir, real) = tree(&["work/repo"]);
    let resolved = resolve_dir(Path::new("work/repo"), dir.path());
    assert_eq!(resolved, real.join("work").join("repo"));
}

#[test]
fn a_dot_is_the_directory_it_was_typed_in() {
    let (dir, real) = tree(&["work"]);
    let resolved = resolve_dir(Path::new("."), &dir.path().join("work"));
    assert_eq!(resolved, real.join("work"));
}

#[test]
fn an_absolute_directory_does_not_care_about_the_base() {
    let (dir, real) = tree(&["work", "src"]);
    let resolved = resolve_dir(&dir.path().join("src"), &dir.path().join("work"));
    assert_eq!(resolved, real.join("src"));
}

#[test]
fn two_dots_leave_the_directory_before_them() {
    let (dir, real) = tree(&["work", "src"]);
    let resolved = resolve_dir(Path::new("work/../src"), dir.path());
    assert_eq!(resolved, real.join("src"));
}

#[cfg(unix)]
#[test]
fn a_link_is_replaced_by_the_directory_it_points_to() {
    let (dir, real) = tree(&["work"]);
    std::os::unix::fs::symlink(dir.path().join("work"), dir.path().join("link")).unwrap();
    let resolved = resolve_dir(Path::new("link"), dir.path());
    assert_eq!(resolved, real.join("work"));
}

#[cfg(unix)]
#[test]
fn two_dots_after_a_link_leave_the_directory_the_link_points_to() {
    let (dir, real) = tree(&["work/repo"]);
    std::os::unix::fs::symlink(dir.path().join("work/repo"), dir.path().join("link")).unwrap();
    let resolved = resolve_dir(Path::new("link/.."), dir.path());
    assert_eq!(resolved, real.join("work"));
}

#[cfg(unix)]
#[test]
fn a_base_reached_through_a_link_is_resolved_too() {
    let (dir, real) = tree(&["work/repo"]);
    std::os::unix::fs::symlink(dir.path().join("work"), dir.path().join("link")).unwrap();
    let resolved = resolve_dir(Path::new("repo"), &dir.path().join("link"));
    assert_eq!(resolved, real.join("work").join("repo"));
}

#[test]
fn a_directory_that_does_not_exist_is_folded_below_the_nearest_one_that_does() {
    let (dir, real) = tree(&[]);
    let resolved = resolve_dir(Path::new("missing/./work/../src"), dir.path());
    assert_eq!(resolved, real.join("missing").join("src"));
}

#[cfg(unix)]
#[test]
fn a_link_that_points_nowhere_keeps_its_name_below_the_directory_it_lies_in() {
    let (dir, real) = tree(&[]);
    std::os::unix::fs::symlink(dir.path().join("gone"), dir.path().join("link")).unwrap();
    let resolved = resolve_dir(Path::new("./link"), dir.path());
    assert_eq!(resolved, real.join("link"));
}

#[cfg(unix)]
#[test]
fn a_directory_that_is_gone_below_a_link_is_spelled_as_the_link_resolves() {
    let (dir, real) = tree(&["volume/work/repo"]);
    std::os::unix::fs::symlink(dir.path().join("volume/work"), dir.path().join("work")).unwrap();
    let there = resolve_dir(Path::new("work/repo"), dir.path());
    let gone = resolve_dir(Path::new("work/gone/deeper"), dir.path());
    assert_eq!(there, real.join("volume").join("work").join("repo"));
    assert_eq!(
        gone,
        real.join("volume").join("work").join("gone").join("deeper")
    );
}

#[cfg(unix)]
#[test]
fn two_dots_after_a_link_are_resolved_before_a_name_that_is_not_there() {
    let (dir, real) = tree(&["volume/work/repo"]);
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path().join("volume/work/repo"), link).unwrap();
    let resolved = resolve_dir(Path::new("link/../gone"), dir.path());
    assert_eq!(resolved, real.join("volume").join("work").join("gone"));
}

#[cfg(unix)]
#[test]
fn a_link_behind_the_two_dots_of_a_missing_name_is_resolved_as_well() {
    let (dir, real) = tree(&["volume/work"]);
    std::os::unix::fs::symlink(dir.path().join("volume/work"), dir.path().join("work")).unwrap();
    let resolved = resolve_dir(Path::new("gone/../work/repo"), dir.path());
    assert_eq!(resolved, real.join("volume").join("work").join("repo"));
}

#[cfg(unix)]
#[test]
fn a_path_with_hundreds_of_missing_names_is_resolved_like_a_short_one() {
    let (dir, real) = tree(&["volume/work"]);
    std::os::unix::fs::symlink(dir.path().join("volume/work"), dir.path().join("work")).unwrap();
    let deep = "gone/".repeat(300);
    let resolved = resolve_dir(Path::new(&format!("work/{deep}")), dir.path());
    assert_eq!(resolved, real.join("volume").join("work").join(&deep));
}

#[test]
fn without_a_base_a_relative_directory_that_is_not_there_stays_relative() {
    // `src` is there, below the directory the tests run in.
    assert!(Path::new("src").is_dir());
    let resolved = resolve_dir(Path::new("src/example-gone/../x"), Path::new(""));
    assert_eq!(resolved, Path::new("src/x"));
}

#[test]
fn a_relative_path_of_which_nothing_is_there_stays_as_it_is() {
    let path = Path::new("example-missing-a/example-missing-b");
    assert_eq!(as_far_as_it_is_there(path), path);
}

#[test]
fn folding_drops_single_dots() {
    assert_eq!(
        fold(Path::new("/srv/./example/.")),
        Path::new("/srv/example")
    );
}

#[test]
fn folding_lets_two_dots_take_the_name_before_them() {
    assert_eq!(
        fold(Path::new("/srv/example/../work/repo/..")),
        Path::new("/srv/work")
    );
}

#[test]
fn folding_stops_at_the_root() {
    assert_eq!(fold(Path::new("/srv/../../example")), Path::new("/example"));
}

#[test]
fn folding_keeps_the_two_dots_a_relative_path_cannot_use_up() {
    assert_eq!(fold(Path::new("work/../../src/..")), Path::new(".."));
    assert_eq!(fold(Path::new("../../src")), Path::new("../../src"));
}

#[test]
fn folding_drops_a_leading_dot() {
    assert_eq!(fold(Path::new("./work/../src")), Path::new("src"));
}
