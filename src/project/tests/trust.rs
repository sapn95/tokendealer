//! Whose file may be read, and why a file is passed over.

use super::*;
use crate::project::find::trust;

#[test]
fn a_file_of_the_owner_that_only_the_owner_can_write_is_trusted() {
    let tree = Tree::new();
    for bits in [0o600, 0o644, 0o444, 0o400, 0o640, 0o604] {
        let file = tree.project(&tree.dir(&format!("home/repo-{bits:o}")), "");
        mode(&file, bits);
        assert_eq!(trust(&file, &tree.home()), Ok(()), "{bits:o}");
    }
}

#[cfg(unix)]
#[test]
fn a_file_that_group_or_others_can_write_is_not_trusted() {
    let tree = Tree::new();
    for bits in [0o660, 0o666, 0o620, 0o602, 0o664, 0o646, 0o777] {
        let file = tree.project(&tree.dir(&format!("home/repo-{bits:o}")), "");
        mode(&file, bits);
        assert_eq!(
            trust(&file, &tree.home()),
            Err(Untrusted::Writable),
            "{bits:o}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_file_found_through_a_link_is_judged_by_what_the_link_leads_to() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new();
    let target = tree.project(&tree.dir("home/elsewhere"), "");
    let link = tree.dir("home/repo").join(FILE_NAME);
    symlink(&target, &link).unwrap();
    assert_eq!(trust(&link, &tree.home()), Ok(()));
    mode(&target, 0o666);
    assert_eq!(trust(&link, &tree.home()), Err(Untrusted::Writable));
}

#[cfg(unix)]
#[test]
fn a_link_to_nowhere_is_not_trusted() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new();
    let link = tree.dir("home/repo").join(FILE_NAME);
    symlink(tree.root.join("missing"), &link).unwrap();
    assert!(trust(&link, &tree.home()).is_err());
}

/// Whether the file belongs to the user who owns `/`, so that a test of
/// another owner cannot be told apart from one of the same owner. That is
/// the case when the tests run as root.
#[cfg(unix)]
fn owned_like_the_root_directory(file: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(file).unwrap().uid() == fs::metadata("/").unwrap().uid()
}

#[cfg(unix)]
#[test]
fn a_file_of_another_owner_than_the_home_directory_is_not_trusted() {
    let tree = Tree::new();
    let file = tree.project(&tree.dir("home/repo"), "");
    // `/` belongs to root, and so does no file of a test.
    if owned_like_the_root_directory(&file) {
        return;
    }
    assert_eq!(trust(&file, Path::new("/")), Err(Untrusted::Owner));
}

#[cfg(unix)]
#[test]
fn a_home_directory_whose_owner_cannot_be_read_trusts_no_file() {
    let tree = Tree::new();
    let file = tree.project(&tree.dir("home/repo"), "");
    let missing_home = tree.root.join("no-such-home");
    assert_eq!(trust(&file, &missing_home), Err(Untrusted::Owner));
}

#[cfg(unix)]
#[test]
fn a_file_of_another_owner_is_ignored_and_the_configuration_stays_as_it_is() {
    let tree = Tree::new();
    let file = tree.project(&tree.dir("home/repo"), "profile = \"private\"\n");
    if owned_like_the_root_directory(&file) {
        return;
    }
    let config = config();
    let effective = effective(&config, file.parent().unwrap(), Path::new("/"));
    assert_eq!(
        effective.found,
        Found::Ignored {
            file,
            why: Untrusted::Owner
        }
    );
    assert_eq!(*effective.config, config);
}

#[cfg(unix)]
#[test]
fn a_writable_file_is_ignored_and_the_configuration_stays_as_it_is() {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = tree.project(&dir, "profile = \"private\"\n[settings]\nbrief = false\n");
    mode(&file, 0o666);
    let config = config();
    let effective = effective(&config, &dir, &tree.home());
    assert_eq!(
        effective.found,
        Found::Ignored {
            file,
            why: Untrusted::Writable
        }
    );
    assert_eq!(*effective.config, config);
    assert!(effective.config.project.is_none());
}

#[test]
fn the_reasons_are_said_with_the_way_out() {
    let owner = Untrusted::Owner.to_string();
    let writable = Untrusted::Writable.to_string();
    assert!(owner.contains("does not belong to the owner of the home directory"));
    assert!(writable.contains("chmod go-w"));
}
