use super::*;

#[test]
fn opening_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("a").join("b");
    let store = Store::open(&root).unwrap();
    assert_eq!(store.root(), root);
    assert_eq!(names(dir.path()), Vec::<String>::new());
}

#[test]
fn opening_a_path_that_is_a_file_does_not_fail() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("occupied");
    fs::write(&file, "x").unwrap();
    assert!(Store::open(&file).is_ok());
}

#[test]
fn the_first_write_creates_the_directory_and_those_above_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("a").join("b");
    let store = Store::open(&root).unwrap();
    store.write("count.json", &1_u64).unwrap();
    assert_eq!(names(&root), ["count.json"]);
}

#[test]
fn the_first_update_creates_the_directory_as_well() {
    let (_dir, store) = unmade_store();
    store
        .update_strict("count.json", |n: &mut u64| *n += 1)
        .unwrap();
    assert_eq!(names(store.root()), [LOCK_FILE, "count.json"]);
}

#[test]
fn a_store_whose_directory_is_not_there_reads_as_empty() {
    let (_dir, store) = unmade_store();
    assert_eq!(store.read::<u64>("count.json").unwrap(), None);
    assert_eq!(store.pins().unwrap(), Pins::default());
    assert_eq!(store.session(ClientKind::Kiro, SESSION_ID).unwrap(), None);
}

#[test]
fn sweeping_a_store_whose_directory_is_not_there_deletes_nothing() {
    let (_dir, store) = unmade_store();
    assert_eq!(store.sweep("sessions/kiro", THEN).unwrap(), 0);
    assert!(!store.root().exists());
}

/// A store whose directory is a regular file.
fn store_at_a_file() -> (tempfile::TempDir, Store) {
    let (dir, store) = unmade_store();
    fs::write(store.root(), "not a directory").unwrap();
    (dir, store)
}

#[test]
fn pins_cannot_be_told_where_a_file_stands_in_place_of_the_directory() {
    let (_dir, store) = store_at_a_file();
    assert!(store.pins().is_err());
}

#[test]
fn a_session_cannot_be_told_where_a_file_stands_in_place_of_the_directory() {
    let (_dir, store) = store_at_a_file();
    assert!(store.session(ClientKind::Kiro, SESSION_ID).is_err());
}

#[test]
fn a_reading_is_none_where_a_file_stands_in_place_of_the_directory() {
    let (_dir, store) = store_at_a_file();
    assert_eq!(store.reading("kiro-work").ok().flatten(), None);
}

#[test]
fn nothing_is_written_where_a_file_stands_in_place_of_the_directory() {
    let (_dir, store) = store_at_a_file();
    assert!(store.write("count.json", &1_u64).is_err());
    assert!(store.update_pins(|_| ()).is_err());
    assert_eq!(fs::read_to_string(store.root()).unwrap(), "not a directory");
}

#[cfg(unix)]
#[test]
fn pins_cannot_be_told_where_the_directory_is_a_link_that_leads_nowhere() {
    let (dir, store) = unmade_store();
    std::os::unix::fs::symlink(dir.path().join("unmounted"), store.root()).unwrap();
    let (kind, path) = io_fault(store.pins());
    assert_eq!(
        (kind, path.as_path()),
        (io::ErrorKind::InvalidData, store.root())
    );
}

#[cfg(unix)]
#[test]
fn a_link_to_a_directory_is_a_state_directory_like_any_other() {
    let (dir, store) = unmade_store();
    let real = dir.path().join("volume");
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, store.root()).unwrap();
    assert_eq!(store.pins().unwrap(), Pins::default());
}

#[cfg(unix)]
#[test]
fn a_missing_directory_below_a_parent_that_takes_no_write_reads_as_empty() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("read-only");
    fs::create_dir(&parent).unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
    let store = Store::open(&parent.join("state")).unwrap();
    assert_eq!(store.pins().unwrap(), Pins::default());
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_directory_that_the_first_write_creates_is_for_its_owner_only() {
    let (_dir, store) = unmade_store();
    store.write("count.json", &1_u64).unwrap();
    assert_eq!(mode(store.root()), DIR_MODE);
}

#[cfg(unix)]
#[test]
fn a_write_leaves_the_mode_of_an_existing_directory_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let store = Store::open(dir.path()).unwrap();
    store.write("count.json", &1_u64).unwrap();
    assert_eq!(mode(dir.path()), 0o755);
}
