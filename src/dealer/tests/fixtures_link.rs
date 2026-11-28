//! How the fixtures make the file that stands for the program on `PATH`,
//! where a symbolic link cannot be made.

use std::path::PathBuf;

use super::super::fixtures::{Linker, Made, link_with};
use super::*;

/// A way of linking that always fails, as a symbolic link does on Windows
/// without Developer Mode.
fn denied(_target: &Path, _link: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::PermissionDenied.into())
}

/// A way of linking that copies the file, which stands for a link that works.
fn copying(target: &Path, link: &Path) -> std::io::Result<()> {
    fs::copy(target, link).map(|_| ())
}

/// A target file and a place for a link, in a directory of their own.
fn target_and_link() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    fs::write(&target, "example program").unwrap();
    let link = dir.path().join("link");
    (dir, target, link)
}

#[test]
fn a_symbolic_link_is_the_first_choice() {
    let (_dir, target, link) = target_and_link();
    let made = link_with(&target, &link, [copying as Linker, denied as Linker]);
    assert_eq!(made, Made::Symlink);
    assert!(made.is_the_program());
}

#[test]
fn a_hard_link_follows_when_a_symbolic_link_is_denied() {
    let (_dir, target, link) = target_and_link();
    let made = link_with(&target, &link, [denied as Linker, copying as Linker]);
    assert_eq!(made, Made::HardLink);
    assert!(made.is_the_program());
    assert_eq!(fs::read_to_string(&link).unwrap(), "example program");
}

#[test]
fn a_copy_comes_last_and_is_not_the_program() {
    let (_dir, target, link) = target_and_link();
    let made = link_with(&target, &link, [denied as Linker, denied as Linker]);
    assert_eq!(made, Made::Copy);
    assert!(!made.is_the_program());
    assert_eq!(fs::read_to_string(&link).unwrap(), "example program");
}

#[cfg(unix)]
#[test]
fn the_real_links_of_a_hard_link_or_symlink_are_the_same_file_and_a_copy_is_not() {
    let (_dir, target, link) = target_and_link();
    assert_eq!(
        link_with(
            &target,
            &link,
            [denied as Linker, |t, l| fs::hard_link(t, l)]
        ),
        Made::HardLink
    );
    assert!(paths::same_file(&target, &link));
    let copy = link.with_extension("copy");
    link_with(&target, &copy, [denied as Linker, denied as Linker]);
    assert!(!paths::same_file(&target, &copy));
}

#[test]
fn a_machine_whose_path_holds_only_a_copy_says_so() {
    let mut machine = machine();
    assert!(!machine.lacks_the_program_on_path());
    machine.program_on_path = Made::Copy;
    assert!(machine.lacks_the_program_on_path());
}
