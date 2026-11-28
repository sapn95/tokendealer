//! Whose file may be read, and why a file is passed over.

use super::*;
use crate::project::find::open_trusted;

/// What judging `file` comes to, without the handle it would be read from.
fn trust(file: &Path, home: &Path) -> Result<(), Untrusted> {
    open_trusted(file, home).map(|_| ())
}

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
    assert_eq!(trust(&link, &tree.home()), Err(Untrusted::Unreadable));
}

#[test]
fn a_directory_is_no_file_to_read() {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    assert_eq!(trust(&dir, &tree.home()), Err(Untrusted::NotRegular));
}

#[cfg(unix)]
#[test]
fn a_link_to_a_directory_is_no_file_to_read() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new();
    let link = tree.dir("home/repo").join(FILE_NAME);
    symlink(tree.dir("home/elsewhere"), &link).unwrap();
    assert_eq!(trust(&link, &tree.home()), Err(Untrusted::NotRegular));
}

#[cfg(unix)]
#[test]
fn what_is_read_is_the_file_that_was_checked_and_not_the_path_after_a_swap() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = tree.project(&dir, "profile = \"work\"\n");
    let handle = open_trusted(&file, &tree.home()).unwrap();
    // Another user, who can write to the directory, swaps the path for a link
    // to a file that was never checked and says something else.
    let other = tree.project(&tree.dir("home/other"), "profile = \"private\"\n");
    fs::remove_file(&file).unwrap();
    symlink(&other, &file).unwrap();
    let parsed = crate::project::file::read(handle, &file).unwrap();
    assert_eq!(parsed.profile.as_deref(), Some("work"));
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
    assert!(
        Untrusted::Unreadable
            .to_string()
            .contains("cannot be opened")
    );
    assert!(Untrusted::NotRegular.to_string().contains("regular file"));
    let writable = Untrusted::Writable.to_string();
    assert!(owner.contains("does not belong to the owner of the home directory"));
    assert!(writable.contains("chmod go-w"));
}

/// Whether this process can open `file` for reading, which it cannot where a
/// mode of 0200 is in force. As root it always can, and a test of a file that
/// cannot be opened has nothing to show.
#[cfg(unix)]
fn can_be_opened(file: &Path) -> bool {
    fs::File::open(file).is_ok()
}

#[cfg(unix)]
#[test]
fn a_file_of_the_owner_that_the_owner_cannot_open_is_unreadable() {
    let tree = Tree::new();
    let file = tree.project(&tree.dir("home/repo"), "");
    mode(&file, 0o200);
    if can_be_opened(&file) {
        return;
    }
    assert_eq!(trust(&file, &tree.home()), Err(Untrusted::Unreadable));
}

#[cfg(unix)]
#[test]
fn a_file_of_another_owner_that_cannot_be_opened_is_the_other_owners_and_not_unreadable() {
    let tree = Tree::new();
    let file = tree.project(&tree.dir("home/repo"), "");
    mode(&file, 0o200);
    if can_be_opened(&file) {
        return;
    }
    // A home directory whose owner cannot be read stands in for a file that
    // belongs to somebody else: nothing is the owner's then.
    let missing_home = tree.root.join("no-such-home");
    assert_eq!(trust(&file, &missing_home), Err(Untrusted::Owner));
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_of_the_owner_stops_run_and_one_of_another_owner_does_not() {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = tree.project(&dir, "");
    mode(&file, 0o200);
    if can_be_opened(&file) {
        return;
    }
    let config = config();
    let own = effective(&config, &dir, &tree.home()).found;
    assert_eq!(
        own,
        Found::Ignored {
            file: file.clone(),
            why: Untrusted::Unreadable
        }
    );
    let said = own.stops_run().unwrap();
    assert!(said.contains(&file.display().to_string()), "{said}");
    assert!(said.contains("run does not go on without it"), "{said}");
    let foreign = effective(&config, &dir, &tree.root.join("no-such-home")).found;
    assert!(matches!(
        foreign,
        Found::Ignored {
            why: Untrusted::Owner,
            ..
        }
    ));
    assert_eq!(foreign.stops_run(), None);
}

#[cfg(unix)]
#[test]
fn a_file_that_others_can_write_does_not_stop_run() {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = tree.project(&dir, "");
    mode(&file, 0o666);
    let found = effective(&config(), &dir, &tree.home()).found;
    assert!(matches!(
        found,
        Found::Ignored {
            why: Untrusted::Writable,
            ..
        }
    ));
    assert_eq!(found.stops_run(), None);
    assert_eq!(Found::Nothing.stops_run(), None);
}

#[test]
fn a_broken_file_stops_run_with_its_message() {
    let found = Found::Broken {
        file: PathBuf::from("example/.tokendealer.toml"),
        message: "example message".to_string(),
    };
    assert_eq!(found.stops_run().as_deref(), Some("example message"));
}

#[cfg(unix)]
#[test]
fn a_fifo_of_the_files_name_is_refused_and_never_waited_for() {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let fifo = dir.join(FILE_NAME);
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.unwrap().success());
    let (sender, receiver) = std::sync::mpsc::channel();
    let home = tree.home();
    let at = fifo.clone();
    // Opened for reading with nobody writing, a FIFO blocks for ever. The
    // thread is left behind if the open does hang; the test then fails.
    std::thread::spawn(move || {
        let trusted = open_trusted(&at, &home).map(|_| ());
        let found = effective(&config(), at.parent().unwrap(), &home).found;
        let _ = sender.send((trusted, found));
    });
    let (trusted, found) = receiver
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("opening a FIFO waited for a writer");
    assert_eq!(trusted, Err(Untrusted::NotRegular));
    assert_eq!(
        found,
        Found::Ignored {
            file: fifo,
            why: Untrusted::NotRegular
        }
    );
}

#[cfg(unix)]
#[test]
fn without_a_known_flag_no_project_file_is_opened() {
    use crate::project::find::open_with_flag;
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = tree.project(&dir, "");
    let refused = open_with_flag(&file, None).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported);
    let fifo = dir.join("fifo");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.unwrap().success());
    let refused = open_with_flag(&fifo, None).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported);
}

#[test]
fn a_system_that_cannot_open_safely_reads_no_file_and_run_stops_for_one() {
    use crate::project::find::open_trusted_using;
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = tree.project(&dir, "");
    let unsupported =
        |_: &Path| -> std::io::Result<fs::File> { Err(std::io::ErrorKind::Unsupported.into()) };
    let refused = open_trusted_using(&file, &tree.home(), &unsupported).unwrap_err();
    assert_eq!(refused, Untrusted::Unsupported);
    assert!(refused.stops_run());
    assert!(refused.to_string().contains("not supported on this system"));
    let found = Found::Ignored {
        file: file.clone(),
        why: refused,
    };
    let said = found.stops_run().unwrap();
    assert!(said.contains("run does not go on without it"), "{said}");
    // The ways a file is judged not to be read that leave `run` going on.
    assert!(!Untrusted::Owner.stops_run());
    assert!(!Untrusted::Writable.stops_run());
    assert!(!Untrusted::NotRegular.stops_run());
}

#[cfg(unix)]
#[test]
fn a_directory_that_cannot_be_searched_on_the_way_stops_run_and_not_a_hook() {
    let tree = Tree::new();
    let shut = tree.dir("home/repo/shut");
    let inner = tree.dir("home/repo/shut/inner");
    tree.project(&tree.dir("home/repo"), "[settings]\nmax_mode = \"read\"\n");
    mode(&shut, 0o600);
    let blind = fs::metadata(inner.join(FILE_NAME)).map_or_else(
        |error| error.kind() != std::io::ErrorKind::NotFound,
        |_| false,
    );
    let found = tree.found(&config(), &inner);
    mode(&shut, 0o700);
    if !blind {
        // Root searches every directory.
        return;
    }
    let Found::Ignored { file, why } = &found else {
        panic!("{found:?}");
    };
    assert_eq!(*why, Untrusted::Unsearchable);
    assert_eq!(file, &inner.join(FILE_NAME));
    let said = found.stops_run().unwrap();
    assert!(said.contains("cannot be searched"), "{said}");
}

#[cfg(unix)]
#[test]
fn the_flag_to_open_without_waiting_is_taken_per_system_and_architecture() {
    use crate::project::find::o_nonblock_for;
    for arch in [
        "x86",
        "x86_64",
        "arm",
        "aarch64",
        "riscv64",
        "s390x",
        "powerpc",
        "powerpc64",
        "loongarch64",
    ] {
        for os in ["linux", "android"] {
            assert_eq!(o_nonblock_for(os, arch), Some(0o4000), "{os} {arch}");
        }
    }
    for os in ["macos", "ios", "freebsd", "openbsd", "netbsd", "dragonfly"] {
        for arch in ["x86_64", "aarch64"] {
            assert_eq!(o_nonblock_for(os, arch), Some(0x0004), "{os} {arch}");
        }
    }
    // MIPS, SPARC and others have another value, or none that was looked at.
    for (os, arch) in [
        ("linux", "mips"),
        ("linux", "mips64"),
        ("linux", "sparc64"),
        ("linux", "riscv32"),
        ("android", "mips"),
        ("solaris", "x86_64"),
        ("illumos", "x86_64"),
        ("haiku", "x86_64"),
        ("windows", "x86_64"),
    ] {
        assert_eq!(o_nonblock_for(os, arch), None, "{os} {arch}");
    }
}

#[cfg(unix)]
#[test]
fn the_flag_of_the_host_is_known_where_the_tests_run() {
    let flag = crate::project::find::o_nonblock_for(std::env::consts::OS, std::env::consts::ARCH);
    assert!(flag.is_some());
}

#[cfg(unix)]
#[test]
fn an_unsearchable_directory_far_above_is_not_taken_for_no_file() {
    let tree = Tree::new();
    let shut = tree.dir("home/repo/shut");
    let deep = tree.dir("home/repo/shut/a/b/c");
    mode(&shut, 0o600);
    let blind = fs::metadata(deep.join(FILE_NAME)).map_or_else(
        |error| error.kind() != std::io::ErrorKind::NotFound,
        |_| false,
    );
    let found = tree.found(&config(), &deep);
    mode(&shut, 0o700);
    if !blind {
        // Root searches every directory.
        return;
    }
    let Found::Ignored { why, .. } = &found else {
        panic!("{found:?}");
    };
    assert_eq!(*why, Untrusted::Unsearchable);
    assert!(found.stops_run().is_some());
}

#[cfg(unix)]
#[test]
fn a_link_to_nothing_stops_the_search_and_is_unreadable() {
    let tree = Tree::new();
    tree.project(&tree.dir("home/repo"), "[settings]\nmax_mode = \"read\"\n");
    let inner = tree.dir("home/repo/inner");
    let link = inner.join(FILE_NAME);
    std::os::unix::fs::symlink(inner.join("missing.toml"), &link).unwrap();
    let found = tree.found(&config(), &inner);
    let Found::Ignored { file, why } = &found else {
        panic!("{found:?}");
    };
    assert_eq!((file, *why), (&link, Untrusted::Unreadable));
    assert!(found.stops_run().is_some());
}

#[cfg(unix)]
#[test]
fn a_link_to_a_directory_is_still_no_file() {
    let tree = Tree::new();
    let repo = tree.dir("home/repo");
    let file = tree.project(&repo, "[settings]\nmax_mode = \"read\"\n");
    let inner = tree.dir("home/repo/inner");
    std::os::unix::fs::symlink(&repo, inner.join(FILE_NAME)).unwrap();
    let found = tree.found(&config(), &inner);
    let Found::Applied { file: used, .. } = &found else {
        panic!("{found:?}");
    };
    assert_eq!(used, &file);
}
