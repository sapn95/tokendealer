use super::*;

#[test]
fn a_repository_above_home_is_asked_from_outside_home() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let elsewhere = tmp.path().join("elsewhere");
    repository(tmp.path(), config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&elsewhere).unwrap();
    assert_eq!(remotes(&elsewhere, &home), [ORIGIN_SHORT]);
}

#[test]
fn a_repository_at_home_itself_is_asked_from_inside_home() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let notes = home.join("notes");
    repository(&home, config_with(&[("origin", ORIGIN)]));
    fs::create_dir_all(&notes).unwrap();
    assert_eq!(remotes(&notes, &home), [ORIGIN_SHORT]);
}

#[test]
fn the_root_of_a_file_system_never_holds_a_repository() {
    assert!(is_volume_root(Path::new("/")));
    assert!(!is_volume_root(Path::new("/home")));
    if cfg!(windows) {
        assert!(is_volume_root(Path::new("C:\\")));
        assert!(!is_volume_root(Path::new("C:\\work")));
    }
}

#[cfg(unix)]
#[test]
fn a_repository_of_another_user_is_not_asked() {
    use std::os::unix::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    let mine = fs::metadata(tmp.path()).unwrap().uid();
    let other = Owner {
        uid: Uid::Of(mine.wrapping_add(1)),
    };
    assert_eq!(
        remotes_owned_by(&root, tmp.path(), other),
        Vec::<String>::new()
    );
    let me = Owner { uid: Uid::Of(mine) };
    assert_eq!(remotes_owned_by(&root, tmp.path(), me), [ORIGIN_SHORT]);
    let nested = root.join("src");
    assert_eq!(
        skipped_by(&nested, tmp.path(), other),
        Some(OwnerSkip::OtherUser)
    );
    assert_eq!(skipped_by(&nested, tmp.path(), me), None);
    let unknown = Owner { uid: Uid::Unknown };
    assert_eq!(
        skipped_by(&nested, tmp.path(), unknown),
        Some(OwnerSkip::HomeOwnerUnknown)
    );
}

#[cfg(unix)]
#[test]
fn the_config_is_read_only_when_the_open_file_belongs_to_the_owner() {
    use std::os::unix::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    let mine = fs::metadata(tmp.path()).unwrap().uid();
    let me = Owner { uid: Uid::Of(mine) };
    let other = Owner {
        uid: Uid::Of(mine.wrapping_add(1)),
    };
    let unknown = Owner { uid: Uid::Unknown };
    // The repository passed the check of its owner; what is read is asked
    // again, because the entries may have been exchanged in between.
    assert!(is_root(&root, me));
    assert!(config_text(&root, me).is_some_and(|text| text.contains(ORIGIN)));
    assert!(config_text(&root, Owner::anyone()).is_some());
    assert_eq!(config_text(&root, other), None);
    assert_eq!(config_text(&root, unknown), None);
}

#[cfg(unix)]
#[test]
fn without_an_owner_of_home_no_repository_is_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    repository(&root, config_with(&[("origin", ORIGIN)]));
    let missing = tmp.path().join("no-such-home");
    assert_eq!(Owner::of(&missing), Owner { uid: Uid::Unknown });
    assert_eq!(remotes(&root, &missing), Vec::<String>::new());
}

#[test]
fn include_sections_are_seen() {
    assert!(includes("[include]\n\tpath = ~/example.inc\n"));
    assert!(includes(
        "[core]\n\tbare = false\n[includeIf \"gitdir:~/work/\"]\n\tpath = x\n"
    ));
    assert!(includes("  [Include]\n"));
    assert!(includes("\u{feff}[INCLUDEIF \"onbranch:main\"]\n"));
    assert!(!includes(&config_with(&[("origin", ORIGIN)])));
    assert!(!includes("[includes]\n"));
    assert!(!includes("\tpath = [include]\n"));
}
