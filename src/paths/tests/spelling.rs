//! How a path is written as text: the plain form and the normalized form.

use super::*;

#[test]
fn a_canonical_path_is_left_alone_outside_windows() {
    let path = PathBuf::from("/home/example-user/work");
    assert_eq!(plain(path.clone(), false), path);
}

#[test]
fn on_windows_a_canonical_path_loses_its_literal_prefix() {
    let path = PathBuf::from("\\\\?\\C:\\Users\\example-user");
    assert_eq!(plain(path, true), Path::new(WINDOWS_HOME));
}

#[test]
fn on_windows_a_canonical_path_on_a_server_becomes_an_ordinary_one() {
    assert_eq!(
        plain_windows("\\\\?\\UNC\\server.example.com\\share\\work"),
        "\\\\server.example.com\\share\\work"
    );
}

#[test]
fn on_windows_the_drive_letter_is_written_in_upper_case() {
    assert_eq!(
        plain_windows("\\\\?\\c:\\Users\\example-user"),
        WINDOWS_HOME
    );
    assert_eq!(plain_windows("c:\\Users\\example-user"), WINDOWS_HOME);
}

#[test]
fn on_windows_a_literal_path_without_a_drive_keeps_its_prefix() {
    let volume = "\\\\?\\Volume{00000000-0000-0000-0000-000000000000}\\work";
    assert_eq!(plain_windows(volume), volume);
}

#[test]
fn on_windows_a_path_that_names_a_server_is_left_alone() {
    let share = "\\\\server.example.com\\share\\work";
    assert_eq!(plain_windows(share), share);
}

#[test]
fn on_windows_a_normalized_path_has_forward_slashes_only() {
    assert_eq!(
        normalize_on(Path::new("C:\\Users\\example-user\\work"), true),
        "C:/Users/example-user/work"
    );
}

#[test]
fn off_windows_a_backslash_is_part_of_a_name() {
    let dir = Path::new("/home/example-user/work\\evil");
    assert_eq!(normalize_on(dir, false), "/home/example-user/work\\evil");
}

#[test]
fn normalize_applies_the_rule_of_the_system_it_runs_on() {
    let dir = Path::new("work\\example");
    assert_eq!(normalize(dir), normalize_on(dir, cfg!(windows)));
}

#[test]
fn a_normalized_path_has_no_trailing_slash() {
    assert_eq!(normalize(Path::new("/home/example-user/")), UNIX_HOME);
    assert_eq!(normalize(Path::new("work//")), "work");
    assert_eq!(normalize_on(Path::new("C:\\Users\\"), true), "C:/Users");
}

#[test]
fn the_root_stays_a_slash() {
    assert_eq!(normalize(Path::new("/")), "/");
}

#[test]
fn a_normalized_path_has_no_dot_components() {
    assert_eq!(normalize(Path::new("/home/./example-user/.")), UNIX_HOME);
    assert_eq!(normalize(Path::new("./work")), "work");
}

#[test]
fn a_name_that_starts_with_a_dot_is_kept() {
    assert_eq!(normalize(Path::new("/home/.config/..")), "/home/.config/..");
}

#[test]
fn a_normalized_path_has_no_empty_components() {
    assert_eq!(normalize(Path::new("//home///example-user")), UNIX_HOME);
}

#[test]
fn a_relative_path_stays_relative() {
    assert_eq!(normalize(Path::new("work/repo")), "work/repo");
}

#[test]
fn a_path_that_does_not_exist_normalizes_too() {
    let missing = tempfile::tempdir()
        .unwrap()
        .path()
        .join("missing")
        .join(".");
    assert!(!missing.exists());
    let text = missing.to_string_lossy();
    let expected = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    };
    assert_eq!(
        Some(normalize(&missing).as_str()),
        expected.strip_suffix("/.")
    );
}

#[test]
fn on_windows_a_path_that_is_not_unicode_is_left_alone() {
    let path = PathBuf::from(not_unicode());
    assert_eq!(plain(path.clone(), true), path);
}
