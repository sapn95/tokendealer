
use super::*;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

/// A session id as a client really sends it.
const SESSION_ID: &str = "sess_7c7d5b8a-f68e-4dbc-9e70-121a867bc53b";

/// An instant to date files to; any value well in the past will do.
const THEN: Unix = 1_700_000_000;

/// How long a test lets an attempt on the lock run before it calls it
/// stuck. Far above the 250 ms bound, so that a slow machine cannot fail
/// a test, and still finite, so that a broken bound cannot hang one.
const STUCK: Duration = Duration::from_secs(10);

/// A truncated pins file, as a write cut short by a full disk leaves it.
const TORN_PINS: &str = "{\"dirs\": {\"/home/exa";

/// A fresh and empty state directory, made the way a first write makes
/// it, that disappears with the returned guard.
fn store() -> (tempfile::TempDir, Store) {
    let (dir, store) = unmade_store();
    create_dirs(store.root()).unwrap();
    (dir, store)
}

/// A store whose directory is not there yet, as on a machine nothing
/// was ever written on.
fn unmade_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state")).unwrap();
    (dir, store)
}

/// Set the modification time of a file, the way time passing would.
fn date(path: &Path, modified: Unix) {
    let time = UNIX_EPOCH + Duration::from_secs(modified.unsigned_abs());
    let file = OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

/// The names directly inside a directory, sorted.
fn names(dir: &Path) -> Vec<String> {
    sorted_names(dir)
        .unwrap()
        .unwrap()
        .iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

/// The permission bits of a path.
#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// The fault a store method reports for a key, taken from its error.
fn usage(result: Result<()>) -> String {
    match result {
        Err(Error::Usage(text)) => text,
        other => panic!("expected a usage error, got {other:?}"),
    }
}

/// The kind of the I/O error a store method failed with, and the path the
/// error names.
fn io_fault<T: std::fmt::Debug>(result: Result<T>) -> (io::ErrorKind, PathBuf) {
    match result {
        Err(Error::Io { path, source }) => (source.kind(), path),
        other => panic!("expected an I/O error, got {other:?}"),
    }
}

/// Put `content` where the pins file belongs, bypassing the store, the
/// way damage from outside arrives.
fn plant_pins(store: &Store, content: &str) -> PathBuf {
    let path = store.root().join(PINS);
    fs::write(&path, content).unwrap();
    path
}

/// Put `content` where the record of [`SESSION_ID`] of Kiro belongs.
fn plant_session(store: &Store, content: &str) -> PathBuf {
    let folder = store.root().join("sessions").join("kiro");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{SESSION_ID}.json"));
    fs::write(&path, content).unwrap();
    path
}

/// Hold the lock of the store the way another process would: through a
/// file handle of its own, until the handle is dropped.
fn hold(store: &Store) -> File {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(store.root().join(LOCK_FILE))
        .unwrap();
    file.lock().unwrap();
    file
}

/// Run `attempt` while somebody else holds the lock of the store for
/// `held_for` and then lets it go. Returns what it returned and how long
/// it took.
fn while_held_for<R: Send>(
    store: &Store,
    held_for: Duration,
    attempt: impl FnOnce() -> R + Send,
) -> (R, Duration) {
    let held = hold(store);
    let started = Instant::now();
    thread::scope(|scope| {
        let attempt = scope.spawn(move || (attempt(), started.elapsed()));
        thread::sleep(held_for);
        drop(held);
        attempt.join().unwrap()
    })
}

/// Run `attempt` while somebody else holds the lock of the store. Returns
/// what it returned and how long it took.
fn while_held<R: Send>(store: &Store, attempt: impl FnOnce() -> R + Send) -> (R, Duration) {
    let held = hold(store);
    let (send, receive) = mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(move || {
            let started = Instant::now();
            let outcome = attempt();
            let _ = send.send((outcome, started.elapsed()));
        });
        let outcome = receive.recv_timeout(STUCK);
        // Released before the verdict: an attempt that waits without a
        // bound can then end, and the test fails instead of hanging.
        drop(held);
        outcome.expect("the attempt was still waiting for the lock")
    })
}

/// Add one to the stored counter. An update that found the lock too busy
/// has changed nothing and is tried again, so every call counts once.
fn increment(store: &Store) {
    loop {
        match store.update_strict("count.json", |n: &mut u64| *n += 1) {
            Ok(()) => return,
            Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::TimedOut => {}
            Err(other) => panic!("{other}"),
        }
    }
}

/// A session directory with one record and one temporary file left next
/// to it, both last modified at `modified`. Returns the directory.
fn folder_with_leftover(store: &Store, modified: Unix) -> PathBuf {
    store
        .write("sessions/kiro/kept.json", &Session::default())
        .unwrap();
    let folder = store.root().join("sessions").join("kiro");
    let leftover = folder.join("kept.json.4711.0.1700000000000000000.tmp");
    fs::write(&leftover, "{\"half").unwrap();
    date(&leftover, modified);
    date(&folder.join("kept.json"), modified);
    folder
}

/// Every Windows device name the contract lists: the four without a
/// number, and `COM` and `LPT` with each digit from 1 to 9.
fn device_names() -> Vec<String> {
    let numbered = ["COM", "LPT"]
        .into_iter()
        .flat_map(|device| (1..=9).map(move |number| format!("{device}{number}")));
    ["CON", "PRN", "AUX", "NUL"]
        .into_iter()
        .map(str::to_string)
        .chain(numbered)
        .collect()
}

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

#[test]
fn a_missing_file_reads_as_none() {
    let (_dir, store) = store();
    assert_eq!(store.read::<u64>("count.json").unwrap(), None);
}

#[test]
fn a_file_that_does_not_parse_reads_as_none() {
    let (_dir, store) = store();
    fs::write(store.root().join("count.json"), "4{").unwrap();
    assert_eq!(store.read::<u64>("count.json").unwrap(), None);
}

#[test]
fn a_file_of_the_wrong_shape_reads_as_none() {
    let (_dir, store) = store();
    fs::write(store.root().join("count.json"), "[1, 2, 3]").unwrap();
    assert_eq!(store.read::<u64>("count.json").unwrap(), None);
}

#[test]
fn a_file_larger_than_the_bound_reads_as_none() {
    let (_dir, store) = store();
    // A number followed by blank lines up to one byte past the bound.
    // Every prefix of it is valid JSON, so only its size can be the
    // reason it is not read.
    let padding = "\n".repeat(usize::try_from(MAX_REBUILT_BYTES).unwrap());
    fs::write(store.root().join("count.json"), format!("7{padding}")).unwrap();
    assert_eq!(store.read::<u64>("count.json").unwrap(), None);
}

#[test]
fn a_file_just_within_the_bound_is_read() {
    let (_dir, store) = store();
    // The two quotes count towards the size.
    let content = "a".repeat(usize::try_from(MAX_REBUILT_BYTES).unwrap() - 2);
    fs::write(store.root().join("big.json"), format!("\"{content}\"")).unwrap();
    assert_eq!(store.read::<String>("big.json").unwrap(), Some(content));
}

#[test]
fn a_file_that_can_be_rebuilt_may_be_larger_than_one_that_holds_a_decision() {
    let (_dir, store) = store();
    // One byte past the bound of a strict read, and valid JSON.
    let padding = "\n".repeat(usize::try_from(MAX_FILE_BYTES).unwrap());
    fs::write(store.root().join("count.json"), format!("7{padding}")).unwrap();
    assert_eq!(store.read::<u64>("count.json").unwrap(), Some(7));
    let (kind, _) = io_fault(store.read_strict::<u64>("count.json"));
    assert_eq!(kind, io::ErrorKind::InvalidData);
}

#[test]
fn a_directory_where_a_file_should_be_is_an_io_error() {
    let (_dir, store) = store();
    fs::create_dir(store.root().join(PINS)).unwrap();
    assert!(matches!(store.read::<Pins>(PINS), Err(Error::Io { .. })));
}

#[test]
fn a_missing_file_reads_strictly_as_none() {
    let (_dir, store) = store();
    assert_eq!(store.read_strict::<Pins>(PINS).unwrap(), None);
}

#[test]
fn a_strict_read_returns_what_was_written() {
    let (_dir, store) = store();
    let pins = Pins {
        dirs: BTreeMap::from([("/home/example-user/work".to_string(), "work".to_string())]),
    };
    store.write(PINS, &pins).unwrap();
    assert_eq!(store.read_strict::<Pins>(PINS).unwrap(), Some(pins));
}

#[test]
fn a_strict_read_of_a_file_that_does_not_parse_is_invalid_data_naming_it() {
    let (_dir, store) = store();
    let path = plant_pins(&store, TORN_PINS);
    assert_eq!(
        io_fault(store.read_strict::<Pins>(PINS)),
        (io::ErrorKind::InvalidData, path)
    );
}

#[test]
fn a_strict_read_of_a_file_of_the_wrong_shape_is_invalid_data() {
    let (_dir, store) = store();
    plant_pins(&store, "{\"dirs\": [1, 2, 3]}");
    let (kind, _) = io_fault(store.read_strict::<Pins>(PINS));
    assert_eq!(kind, io::ErrorKind::InvalidData);
}

#[test]
fn a_strict_read_of_an_empty_file_is_invalid_data() {
    let (_dir, store) = store();
    // What a power cut can leave of a file that was not synced.
    plant_pins(&store, "");
    let (kind, _) = io_fault(store.read_strict::<Pins>(PINS));
    assert_eq!(kind, io::ErrorKind::InvalidData);
}

#[test]
fn a_strict_read_of_a_file_larger_than_the_bound_is_invalid_data() {
    let (_dir, store) = store();
    // Valid JSON at every length, so only its size can be the fault.
    let padding = "\n".repeat(usize::try_from(MAX_FILE_BYTES).unwrap());
    fs::write(store.root().join("count.json"), format!("7{padding}")).unwrap();
    let (kind, _) = io_fault(store.read_strict::<u64>("count.json"));
    assert_eq!(kind, io::ErrorKind::InvalidData);
}

#[test]
fn the_error_of_a_strict_read_does_not_quote_the_file() {
    let (_dir, store) = store();
    // The parser's own message would repeat the misplaced string.
    plant_pins(&store, "{\"dirs\": \"/home/example-user/work\"}");
    let error = store.read_strict::<Pins>(PINS).unwrap_err().to_string();
    assert!(!error.contains("example-user"), "{error}");
}

#[test]
fn what_is_written_is_read_back() {
    let (_dir, store) = store();
    let session = Session {
        pinned_profile: Some("work".to_string()),
        pot: Some("kiro-work".to_string()),
        cwd: Some("/home/example-user/work/example".to_string()),
        last_seen: THEN + 60,
        notified: vec!["brief".to_string()],
    };
    let key = session_key(ClientKind::Kiro, SESSION_ID);
    store.write(&key, &session).unwrap();
    assert_eq!(store.read::<Session>(&key).unwrap(), Some(session));
}

#[test]
fn a_key_is_a_path_below_the_root() {
    let (_dir, store) = store();
    store.write("pots/kiro-work.json", &1_u64).unwrap();
    assert!(store.root().join("pots").join("kiro-work.json").is_file());
}

#[test]
fn writing_replaces_the_whole_file() {
    let (_dir, store) = store();
    let long: Vec<u64> = (0..100).collect();
    store.write("list.json", &long).unwrap();
    store.write("list.json", &vec![7_u64]).unwrap();
    assert_eq!(store.read::<Vec<u64>>("list.json").unwrap(), Some(vec![7]));
}

#[test]
fn writing_leaves_no_temporary_file_behind() {
    let (_dir, store) = store();
    store.write(PINS, &Pins::default()).unwrap();
    store.write(PINS, &Pins::default()).unwrap();
    assert_eq!(names(store.root()), [PINS]);
}

#[test]
fn a_failed_write_leaves_no_temporary_file_behind() {
    let (_dir, store) = store();
    // A directory in the way makes the rename fail after the temporary
    // file has been written.
    fs::create_dir(store.root().join(PINS)).unwrap();
    assert!(matches!(
        store.write(PINS, &Pins::default()),
        Err(Error::Io { .. })
    ));
    assert_eq!(names(store.root()), [PINS]);
}

#[cfg(unix)]
#[test]
fn a_written_file_is_for_its_owner_only() {
    let (_dir, store) = store();
    store.write(PINS, &Pins::default()).unwrap();
    assert_eq!(mode(&store.root().join(PINS)), FILE_MODE);
}

#[cfg(unix)]
#[test]
fn a_directory_that_writing_creates_is_for_its_owner_only() {
    let (_dir, store) = store();
    store.write("pots/kiro-work.json", &1_u64).unwrap();
    assert_eq!(mode(&store.root().join("pots")), DIR_MODE);
}

#[cfg(unix)]
#[test]
fn the_lock_file_is_for_its_owner_only() {
    let (_dir, store) = store();
    store
        .update_strict("count.json", |n: &mut u64| *n += 1)
        .unwrap();
    assert_eq!(mode(&store.root().join(LOCK_FILE)), FILE_MODE);
}

#[test]
fn an_empty_key_is_refused() {
    assert_eq!(key_fault(""), Some("is empty"));
}

#[test]
fn an_absolute_key_is_refused() {
    assert_eq!(key_fault("/etc/example.json"), Some("is absolute"));
}

#[test]
fn a_key_with_a_backslash_is_refused() {
    assert_eq!(
        key_fault("pots\\kiro-work.json"),
        Some("contains a backslash")
    );
}

#[test]
fn a_key_with_a_colon_is_refused() {
    assert_eq!(key_fault("C:example.json"), Some("contains a colon"));
}

#[test]
fn a_key_with_a_nul_is_refused() {
    assert_eq!(key_fault("pots/kiro\0work.json"), Some("contains a NUL"));
}

#[test]
fn a_key_with_an_empty_component_is_refused() {
    for key in ["pots//kiro-work.json", "pots/"] {
        assert_eq!(key_fault(key), Some("has an empty component"), "{key}");
    }
}

#[test]
fn a_key_with_a_component_of_dots_is_refused() {
    for key in ["./pins.json", "pots/../pins.json", "..", "pots/.../x.json"] {
        let fault = Some("has a component made only of dots");
        assert_eq!(key_fault(key), fault, "{key}");
    }
}

#[test]
fn the_key_of_the_lock_file_is_refused() {
    assert_eq!(key_fault(LOCK_FILE), Some("names the lock file"));
}

#[test]
fn the_keys_this_crate_builds_are_accepted() {
    let keys = [
        PINS.to_string(),
        reading_key("kiro-work"),
        sessions_dir(ClientKind::ClaudeCode),
        session_key(ClientKind::Copilot, SESSION_ID),
        "kiro/kiro-work.calibration.json".to_string(),
    ];
    for key in keys {
        assert_eq!(key_fault(&key), None, "{key}");
    }
}

#[test]
fn every_operation_refuses_a_malformed_key_as_a_usage_error() {
    let (_dir, store) = store();
    let key = "../escape.json";
    let fault = format!("state key {key:?} has a component made only of dots");
    assert_eq!(usage(store.read::<u64>(key).map(|_| ())), fault);
    assert_eq!(usage(store.read_strict::<u64>(key).map(|_| ())), fault);
    assert_eq!(usage(store.write(key, &1_u64)), fault);
    assert_eq!(
        usage(store.update_strict(key, |n: &mut u64| *n += 1)),
        fault
    );
    assert_eq!(usage(store.sweep(key, THEN).map(|_| ())), fault);
}

#[test]
fn a_refused_key_touches_nothing_on_disk() {
    let (dir, store) = store();
    // Without the refusal each of these would create `new` or the lock
    // file before climbing out of the root.
    let key = "new/../../escape.json";
    assert!(store.write(key, &1_u64).is_err());
    assert!(store.update_strict(key, |n: &mut u64| *n += 1).is_err());
    assert_eq!(names(store.root()), Vec::<String>::new());
    assert_eq!(names(dir.path()), ["state"]);
}

#[test]
fn an_update_creates_the_directories_above_its_file() {
    let (_dir, store) = store();
    store
        .update_strict("kiro/kiro-work.scan.json", |n: &mut u64| *n += 1)
        .unwrap();
    assert_eq!(names(&store.root().join("kiro")), ["kiro-work.scan.json"]);
}

#[test]
fn a_strict_update_of_a_missing_file_starts_from_the_default() {
    let (_dir, store) = store();
    let before = store
        .update_strict(PINS, |pins: &mut Pins| pins.clone())
        .unwrap();
    assert_eq!(before, Pins::default());
}

#[test]
fn a_strict_update_sees_what_was_stored_and_stores_what_it_changed() {
    let (_dir, store) = store();
    store.write("count.json", &41_u64).unwrap();
    store
        .update_strict("count.json", |n: &mut u64| *n += 1)
        .unwrap();
    assert_eq!(store.read::<u64>("count.json").unwrap(), Some(41 + 1));
}

#[test]
fn a_strict_update_returns_what_the_change_returned() {
    let (_dir, store) = store();
    store.write("count.json", &41_u64).unwrap();
    let returned = store
        .update_strict("count.json", |n: &mut u64| *n * 2)
        .unwrap();
    assert_eq!(returned, 41 * 2);
}

#[test]
fn a_strict_update_of_a_file_that_does_not_parse_is_invalid_data_naming_it() {
    let (_dir, store) = store();
    let path = plant_pins(&store, TORN_PINS);
    let result = store.update_strict(PINS, |pins: &mut Pins| pins.dirs.clear());
    assert_eq!(io_fault(result), (io::ErrorKind::InvalidData, path));
}

#[test]
fn a_strict_update_never_writes_over_a_file_that_does_not_parse() {
    let (_dir, store) = store();
    let path = plant_pins(&store, TORN_PINS);
    let _ = store.update_strict(PINS, |pins: &mut Pins| pins.dirs.clear());
    assert_eq!(fs::read_to_string(path).unwrap(), TORN_PINS);
}

#[test]
fn a_strict_update_does_not_run_its_change_on_a_file_that_does_not_parse() {
    let (_dir, store) = store();
    plant_pins(&store, TORN_PINS);
    let mut ran = false;
    let _ = store.update_strict(PINS, |_: &mut Pins| ran = true);
    assert!(!ran);
}

#[test]
fn a_strict_update_never_writes_over_a_file_larger_than_the_bound() {
    let (_dir, store) = store();
    let padding = "\n".repeat(usize::try_from(MAX_FILE_BYTES).unwrap());
    let path = store.root().join("count.json");
    fs::write(&path, format!("7{padding}")).unwrap();
    let result = store.update_strict("count.json", |n: &mut u64| *n += 1);
    let (kind, _) = io_fault(result);
    assert_eq!(kind, io::ErrorKind::InvalidData);
    assert_eq!(fs::metadata(path).unwrap().len(), MAX_FILE_BYTES + 1);
}

#[test]
fn updates_anywhere_in_the_store_share_one_lock_file_in_the_root() {
    let (_dir, store) = store();
    store
        .update_strict("count.json", |n: &mut u64| *n += 1)
        .unwrap();
    store.update_pins(|pins| pins.dirs.clear()).unwrap();
    store
        .update_session(ClientKind::Kiro, SESSION_ID, |session| {
            session.last_seen = THEN;
        })
        .unwrap();
    assert_eq!(
        names(store.root()),
        [LOCK_FILE, "count.json", PINS, "sessions"]
    );
    assert_eq!(
        names(&store.root().join("sessions").join("kiro")),
        [format!("{SESSION_ID}.json")]
    );
}

#[test]
fn a_lock_file_that_nobody_holds_does_not_block_an_update() {
    let (_dir, store) = store();
    // What a process leaves that died in the middle of an update.
    fs::write(store.root().join(LOCK_FILE), "").unwrap();
    store
        .update_strict("count.json", |n: &mut u64| *n += 1)
        .unwrap();
    assert_eq!(store.read::<u64>("count.json").unwrap(), Some(1));
}

#[test]
fn a_strict_update_fails_as_timed_out_while_somebody_else_holds_the_lock() {
    let (_dir, store) = store();
    let (result, _) = while_held(&store, || {
        store.update_strict(PINS, |pins: &mut Pins| pins.dirs.clear())
    });
    assert_eq!(
        io_fault(result),
        (io::ErrorKind::TimedOut, store.root().join(LOCK_FILE))
    );
}

#[test]
fn an_update_waits_250_milliseconds_for_the_lock_before_it_gives_up() {
    let (_dir, store) = store();
    let (result, took) = while_held(&store, || {
        store.update_strict("count.json", |n: &mut u64| *n += 1)
    });
    assert!(result.is_err());
    assert!(took >= Duration::from_millis(250), "gave up after {took:?}");
}

#[test]
fn an_update_that_did_not_get_the_lock_changes_nothing() {
    let (_dir, store) = store();
    store.write("count.json", &41_u64).unwrap();
    let mut ran = false;
    let _ = while_held(&store, || {
        store.update_strict("count.json", |n: &mut u64| {
            ran = true;
            *n += 1;
        })
    });
    assert!(!ran);
    assert_eq!(store.read::<u64>("count.json").unwrap(), Some(41));
}

#[test]
fn reads_and_plain_writes_do_not_wait_for_the_lock() {
    let (_dir, store) = store();
    let _held = hold(&store);
    store.write("count.json", &7_u64).unwrap();
    assert_eq!(store.read::<u64>("count.json").unwrap(), Some(7));
    assert_eq!(store.read_strict::<u64>("count.json").unwrap(), Some(7));
}

#[test]
fn a_lock_that_is_released_within_the_wait_is_taken() {
    let (_dir, store) = store();
    let path = store.root().join(LOCK_FILE);
    let held = hold(&store);
    let (send, receive) = mpsc::channel();
    let taken = thread::scope(|scope| {
        let waiter = scope.spawn(|| {
            send.send(()).unwrap();
            acquire(&path, STUCK).map(|_| ())
        });
        receive.recv().unwrap();
        // Long enough for the waiter to find the lock held at least once.
        thread::sleep(4 * LOCK_RETRY);
        drop(held);
        waiter.join().unwrap()
    });
    assert!(taken.is_ok(), "{taken:?}");
}

#[test]
fn the_pause_between_two_attempts_on_the_lock_is_the_retry_interval() {
    assert_eq!(pause(Duration::ZERO, LOCK_WAIT), Some(LOCK_RETRY));
}

#[test]
fn the_last_pause_ends_with_the_wait() {
    let rest = LOCK_RETRY / 2;
    assert_eq!(pause(LOCK_WAIT - rest, LOCK_WAIT), Some(rest));
}

#[test]
fn there_is_no_pause_once_the_wait_is_used_up() {
    for waited in [LOCK_WAIT, LOCK_WAIT + LOCK_RETRY] {
        assert_eq!(pause(waited, LOCK_WAIT), None, "{waited:?}");
    }
}

#[test]
fn concurrent_updates_of_one_counter_lose_no_increment() {
    const THREADS: u64 = 8;
    const ROUNDS: u64 = 50;
    let (_dir, store) = store();
    thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                for _ in 0..ROUNDS {
                    increment(&store);
                }
            });
        }
    });
    assert_eq!(
        store.read::<u64>("count.json").unwrap(),
        Some(THREADS * ROUNDS)
    );
}

#[test]
fn concurrent_updates_leave_the_lock_file_and_no_temporary_file() {
    let (_dir, store) = store();
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..20 {
                    increment(&store);
                }
            });
        }
    });
    assert_eq!(names(store.root()), [LOCK_FILE, "count.json"]);
}

#[test]
fn a_reader_never_sees_a_half_written_file() {
    const WRITES: u64 = 300;
    const LENGTH: u64 = 20_000;
    let (_dir, store) = store();
    let path = store.root().join("list.json");
    // Large enough that writing it in place would take several steps.
    let list = |first: u64| -> Vec<u64> { (first..first + LENGTH).collect() };
    store.write("list.json", &list(0)).unwrap();
    let done = AtomicBool::new(false);
    let complete_reads = thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut complete = 0_u64;
            while !done.load(Ordering::Relaxed) {
                match fs::read(&path) {
                    Ok(bytes) => {
                        let seen: Vec<u64> = serde_json::from_slice(&bytes)
                            .expect("a reader saw a file that is not whole JSON");
                        assert_eq!(seen.len() as u64, LENGTH);
                        complete += 1;
                    }
                    // On Unix the file is always there. Only Windows may
                    // refuse a read while the file is being replaced.
                    Err(error) if cfg!(unix) => panic!("{error}"),
                    Err(_) => {}
                }
            }
            complete
        });
        for round in 1..=WRITES {
            store.write("list.json", &list(round)).unwrap();
        }
        done.store(true, Ordering::Relaxed);
        reader.join().unwrap()
    });
    assert!(complete_reads > 0);
}

#[test]
fn two_temporary_names_for_one_file_differ() {
    let target = Path::new("state").join(PINS);
    assert_ne!(temp_path(&target), temp_path(&target));
}

#[test]
fn a_temporary_file_lies_next_to_its_target() {
    let target = Path::new("state").join("pots").join("kiro-work.json");
    let temp = temp_path(&target);
    assert_eq!(temp.parent(), target.parent());
    assert!(has_extension(&temp, TEMP_EXTENSION));
}

#[test]
fn a_temporary_file_left_by_a_crashed_writer_does_not_break_reads() {
    let (_dir, store) = store();
    store.write("count.json", &7_u64).unwrap();
    // What a writer leaves that is killed between writing and renaming.
    fs::write(temp_path(&store.root().join("count.json")), "{\"half").unwrap();
    assert_eq!(store.read::<u64>("count.json").unwrap(), Some(7));
    store
        .update_strict("count.json", |n: &mut u64| *n += 1)
        .unwrap();
    assert_eq!(store.read::<u64>("count.json").unwrap(), Some(7 + 1));
}

#[test]
fn sweeping_deletes_records_older_than_the_bound_and_keeps_newer_ones() {
    let (_dir, store) = store();
    let dir = sessions_dir(ClientKind::Kiro);
    for name in ["old-a", "old-b", "new"] {
        store
            .write(&format!("{dir}/{name}.json"), &Session::default())
            .unwrap();
    }
    let folder = store.root().join("sessions").join("kiro");
    date(&folder.join("old-a.json"), THEN - 10);
    date(&folder.join("old-b.json"), THEN - 1);
    date(&folder.join("new.json"), THEN + 10);
    assert_eq!(store.sweep(&dir, THEN).unwrap(), 2);
    assert_eq!(names(&folder), ["new.json"]);
}

#[test]
fn sweeping_waits_for_the_lock_and_keeps_a_record_renewed_meanwhile() {
    let (_dir, store) = store();
    let store = store.patient();
    let key = session_key(ClientKind::Kiro, SESSION_ID);
    store.write(&key, &Session::default()).unwrap();
    let record = store
        .root()
        .join("sessions")
        .join("kiro")
        .join(format!("{SESSION_ID}.json"));
    date(&record, THEN - 10);
    let held = hold(&store);
    let (send, receive) = mpsc::channel();
    let deleted = thread::scope(|scope| {
        let sweeper = scope.spawn(|| {
            send.send(()).unwrap();
            store.sweep_at(&sessions_dir(ClientKind::Kiro), THEN, THEN)
        });
        receive.recv().unwrap();
        // A prompt renews the record while it holds the lock.
        thread::sleep(Duration::from_millis(100));
        date(&record, THEN + 10);
        drop(held);
        sweeper.join().unwrap()
    });
    assert_eq!(deleted.unwrap(), 0);
    assert!(record.is_file());
}

#[test]
fn sweeping_removes_nothing_while_it_cannot_get_the_lock() {
    let (_dir, store) = store();
    store
        .write("sessions/kiro/old.json", &Session::default())
        .unwrap();
    let record = store.root().join("sessions").join("kiro").join("old.json");
    date(&record, THEN - 10);
    let (result, _) = while_held(&store, || store.sweep_at("sessions/kiro", THEN, THEN));
    assert_eq!(io_fault(result).0, io::ErrorKind::TimedOut);
    assert!(record.is_file());
}

#[test]
fn a_patient_store_waits_seconds_for_the_lock() {
    let (_dir, store) = store();
    assert_eq!(store.lock_wait(), Duration::from_millis(250));
    let store = store.patient();
    assert_eq!(store.lock_wait(), PATIENT_LOCK_WAIT);
    assert!(PATIENT_LOCK_WAIT >= Duration::from_secs(2));
    let (result, took) = while_held_for(&store, Duration::from_millis(600), || {
        store.update_strict("count.json", |n: &mut u64| *n += 1)
    });
    assert!(result.is_ok(), "{result:?}");
    assert!(took >= Duration::from_millis(600), "{took:?}");
}

#[test]
fn a_record_modified_exactly_at_the_bound_is_kept() {
    let (_dir, store) = store();
    store
        .write("sessions/kiro/edge.json", &Session::default())
        .unwrap();
    let folder = store.root().join("sessions").join("kiro");
    date(&folder.join("edge.json"), THEN);
    assert_eq!(store.sweep("sessions/kiro", THEN).unwrap(), 0);
    assert_eq!(names(&folder), ["edge.json"]);
    assert_eq!(store.sweep("sessions/kiro", THEN + 1).unwrap(), 1);
}

#[test]
fn sweeping_leaves_subdirectories_and_what_is_in_them() {
    let (_dir, store) = store();
    store
        .write("sessions/top.json", &Session::default())
        .unwrap();
    store
        .write("sessions/kiro/nested.json", &Session::default())
        .unwrap();
    // A bound in the future makes everything old, the directory included,
    // so only the plain-file rule can spare it.
    let later = time::now() + 3_600;
    assert_eq!(store.sweep("sessions", later).unwrap(), 1);
    assert_eq!(names(&store.root().join("sessions")), ["kiro"]);
    assert_eq!(
        names(&store.root().join("sessions").join("kiro")),
        ["nested.json"]
    );
}

#[cfg(unix)]
#[test]
fn sweeping_leaves_links_alone() {
    let (dir, store) = store();
    let outside = dir.path().join("outside.json");
    fs::write(&outside, "{}").unwrap();
    fs::create_dir(store.root().join("sessions")).unwrap();
    std::os::unix::fs::symlink(&outside, store.root().join("sessions").join("link.json")).unwrap();
    let later = time::now() + 3_600;
    assert_eq!(store.sweep("sessions", later).unwrap(), 0);
    assert_eq!(names(&store.root().join("sessions")), ["link.json"]);
    assert!(outside.is_file());
}

#[test]
fn sweeping_a_missing_directory_deletes_nothing() {
    let (_dir, store) = store();
    assert_eq!(store.sweep("sessions/kiro", THEN).unwrap(), 0);
}

#[test]
fn sweeping_the_last_record_of_a_session_leaves_the_lock_of_the_store() {
    let (_dir, store) = store();
    store
        .update_session(ClientKind::Kiro, SESSION_ID, |session| {
            session.last_seen = THEN;
        })
        .unwrap();
    let later = time::now() + 3_600;
    let dir = sessions_dir(ClientKind::Kiro);
    assert_eq!(store.sweep(&dir, later).unwrap(), 1);
    assert_eq!(
        names(&store.root().join("sessions").join("kiro")),
        Vec::<String>::new()
    );
    assert_eq!(names(store.root()), [LOCK_FILE, "sessions"]);
}

#[test]
fn sweeping_removes_a_temporary_file_older_than_one_hour_without_counting_it() {
    let (_dir, store) = store();
    let folder = folder_with_leftover(&store, THEN - TEMP_MAX_AGE_SECS - 1);
    // The bound lies a day before both files, so that the record stays
    // and only the age of the temporary file can be what removes it.
    let swept = store.sweep_at("sessions/kiro", THEN - 86_400, THEN);
    assert_eq!(swept.unwrap(), 0);
    assert_eq!(names(&folder), ["kept.json"]);
}

#[test]
fn a_temporary_file_exactly_one_hour_old_is_kept() {
    let (_dir, store) = store();
    let folder = folder_with_leftover(&store, THEN - TEMP_MAX_AGE_SECS);
    store
        .sweep_at("sessions/kiro", THEN - 86_400, THEN)
        .unwrap();
    assert_eq!(names(&folder).len(), 2);
}

#[test]
fn the_bound_for_records_does_not_remove_a_temporary_file_younger_than_one_hour() {
    let (_dir, store) = store();
    let folder = folder_with_leftover(&store, THEN - 60);
    // A bound after both files: the record goes, and a writer that is a
    // minute into its work keeps its file.
    let swept = store.sweep_at("sessions/kiro", THEN + 60, THEN);
    assert_eq!(swept.unwrap(), 1);
    assert_eq!(names(&folder), ["kept.json.4711.0.1700000000000000000.tmp"]);
}

#[test]
fn the_age_of_a_temporary_file_is_measured_against_the_clock() {
    let (_dir, store) = store();
    let folder = folder_with_leftover(&store, time::now() - 2 * TEMP_MAX_AGE_SECS);
    // `THEN` lies years before both files, so no record is old enough.
    assert_eq!(store.sweep("sessions/kiro", THEN).unwrap(), 0);
    assert_eq!(names(&folder), ["kept.json"]);
}

#[test]
fn a_reading_is_stored_under_the_key_of_its_pot() {
    let (_dir, store) = store();
    let reading = Reading {
        pot: "kiro-work".to_string(),
        observed_at: THEN,
        source: "kiro-usage".to_string(),
        estimate: false,
        windows: Vec::new(),
        note: Some("199.4 credits used this month, limit unknown".to_string()),
    };
    store.put_reading(&reading).unwrap();
    assert!(store.root().join("pots").join("kiro-work.json").is_file());
    assert_eq!(store.reading("kiro-work").unwrap(), Some(reading));
}

#[test]
fn a_reading_that_does_not_parse_counts_as_none() {
    let (_dir, store) = store();
    fs::create_dir(store.root().join("pots")).unwrap();
    let torn = "{\"pot\": \"kiro-work\", \"observed_at\": 17";
    fs::write(store.root().join("pots").join("kiro-work.json"), torn).unwrap();
    assert_eq!(store.reading("kiro-work").unwrap(), None);
}

#[test]
fn a_pot_id_that_tries_to_climb_stays_below_the_root() {
    let (dir, store) = store();
    let reading = Reading {
        pot: "../../escape".to_string(),
        observed_at: THEN,
        source: "example-source".to_string(),
        estimate: true,
        windows: Vec::new(),
        note: None,
    };
    store.put_reading(&reading).unwrap();
    assert_eq!(names(&store.root().join("pots")), [".._.._escape.json"]);
    assert_eq!(names(dir.path()), ["state"]);
}

#[test]
fn missing_pins_are_no_pins() {
    let (_dir, store) = store();
    assert_eq!(store.pins().unwrap(), Pins::default());
}

#[test]
fn pins_that_do_not_parse_are_an_error_and_not_no_pins() {
    let (_dir, store) = store();
    let path = plant_pins(&store, TORN_PINS);
    assert_eq!(io_fault(store.pins()), (io::ErrorKind::InvalidData, path));
}

#[test]
fn updating_the_pins_adds_to_the_pins_that_are_there() {
    let (_dir, store) = store();
    let pin = |dir: &str, profile: &str| (dir.to_string(), profile.to_string());
    let (work, private) = (
        pin("/home/example-user/work", "work"),
        pin("/home/example-user/own", "private"),
    );
    for (dir, profile) in [work.clone(), private.clone()] {
        store
            .update_pins(|pins| pins.dirs.insert(dir, profile))
            .unwrap();
    }
    assert_eq!(store.pins().unwrap().dirs, BTreeMap::from([work, private]));
}

#[test]
fn updating_the_pins_returns_what_the_change_returned() {
    let (_dir, store) = store();
    let dir = "/home/example-user/work".to_string();
    let returned = store
        .update_pins(|pins| pins.dirs.insert(dir, "work".to_string()))
        .unwrap();
    // `insert` returns the previous value, and there was none.
    assert_eq!(returned, None);
}

#[test]
fn updating_pins_that_do_not_parse_fails_and_leaves_the_file_as_it_is() {
    let (_dir, store) = store();
    let path = plant_pins(&store, TORN_PINS);
    let (kind, _) = io_fault(store.update_pins(|pins| pins.dirs.clear()));
    assert_eq!(kind, io::ErrorKind::InvalidData);
    assert_eq!(fs::read_to_string(path).unwrap(), TORN_PINS);
}

#[test]
fn a_session_without_a_record_is_none() {
    let (_dir, store) = store();
    assert_eq!(store.session(ClientKind::Kiro, SESSION_ID).unwrap(), None);
}

#[test]
fn updating_a_session_without_a_record_starts_from_an_empty_one() {
    let (_dir, store) = store();
    let before = store
        .update_session(ClientKind::Kiro, SESSION_ID, |session| session.clone())
        .unwrap();
    assert_eq!(before, Session::default());
}

#[test]
fn a_session_reads_back_what_its_update_stored() {
    let (_dir, store) = store();
    store
        .update_session(ClientKind::Kiro, SESSION_ID, |session| {
            session.pinned_profile = Some("work".to_string());
            session.last_seen = THEN;
        })
        .unwrap();
    let expected = Session {
        pinned_profile: Some("work".to_string()),
        last_seen: THEN,
        ..Session::default()
    };
    assert_eq!(
        store.session(ClientKind::Kiro, SESSION_ID).unwrap(),
        Some(expected)
    );
}

#[test]
fn the_record_of_a_session_belongs_to_one_client() {
    let (_dir, store) = store();
    store
        .update_session(ClientKind::Kiro, SESSION_ID, |session| {
            session.last_seen = THEN;
        })
        .unwrap();
    assert_eq!(
        store.session(ClientKind::Copilot, SESSION_ID).unwrap(),
        None
    );
}

#[test]
fn a_session_record_that_does_not_parse_is_an_error_and_not_no_record() {
    let (_dir, store) = store();
    let path = plant_session(&store, "{\"pinned_profile\": \"wo");
    assert_eq!(
        io_fault(store.session(ClientKind::Kiro, SESSION_ID)),
        (io::ErrorKind::InvalidData, path)
    );
}

#[test]
fn updating_a_session_record_that_does_not_parse_fails_and_leaves_it_as_it_is() {
    let (_dir, store) = store();
    let torn = "{\"pinned_profile\": \"wo";
    let path = plant_session(&store, torn);
    let result = store.update_session(ClientKind::Kiro, SESSION_ID, |session| {
        session.last_seen = THEN;
    });
    let (kind, _) = io_fault(result);
    assert_eq!(kind, io::ErrorKind::InvalidData);
    assert_eq!(fs::read_to_string(path).unwrap(), torn);
}

#[test]
fn a_session_record_with_fields_this_build_does_not_know_still_reads() {
    let (_dir, store) = store();
    // Two fields no version of this program writes.
    let old = serde_json::json!({
        "pinned_profile": "work",
        "pot": "kiro-work",
        "cwd": "/home/example-user/work/example",
        "first_seen": THEN,
        "last_seen": THEN + 60,
        "prompts": 3,
        "notified": ["brief"],
    });
    plant_session(&store, &serde_json::to_string_pretty(&old).unwrap());
    let expected = Session {
        pinned_profile: Some("work".to_string()),
        pot: Some("kiro-work".to_string()),
        cwd: Some("/home/example-user/work/example".to_string()),
        last_seen: THEN + 60,
        notified: vec!["brief".to_string()],
    };
    assert_eq!(
        store.session(ClientKind::Kiro, SESSION_ID).unwrap(),
        Some(expected)
    );
}

#[test]
fn a_session_record_holds_five_fields_and_nothing_about_prompts() {
    let written = serde_json::to_value(Session::default()).unwrap();
    let fields: Vec<&str> = written
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        ["pinned_profile", "pot", "cwd", "last_seen", "notified"]
    );
}

#[test]
fn a_session_key_names_the_client_and_the_tamed_id() {
    assert_eq!(
        session_key(ClientKind::ClaudeCode, "a/b"),
        "sessions/claude-code/a_b.json"
    );
}

#[test]
fn letters_digits_dot_underscore_and_hyphen_are_kept() {
    let kept = "ABCXYZ-abcxyz_0189.json";
    assert_eq!(safe_name(kept), kept);
}

#[test]
fn a_real_session_id_stays_unchanged() {
    assert_eq!(safe_name(SESSION_ID), SESSION_ID);
}

#[test]
fn separators_spaces_and_punctuation_become_underscores() {
    assert_eq!(
        safe_name("a/b\\c:d e*f?g\"h<i>j|k"),
        "a_b_c_d_e_f_g_h_i_j_k"
    );
}

#[test]
fn control_characters_become_underscores() {
    assert_eq!(safe_name("a\0b\nc\td\u{7f}e"), "a_b_c_d_e");
}

#[test]
fn each_character_outside_ascii_becomes_one_underscore() {
    // Two letters with an accent, one emoji-free wide character, one
    // letter that only looks like a Latin `a`.
    assert_eq!(safe_name("é-ü-語-а"), "_-_-_-_");
}

#[test]
fn a_long_name_is_cut_to_eighty_characters() {
    let long = "a".repeat(MAX_NAME_CHARS + 20);
    assert_eq!(safe_name(&long), "a".repeat(MAX_NAME_CHARS));
}

#[test]
fn a_name_of_exactly_eighty_characters_is_kept_whole() {
    let exact = "b".repeat(MAX_NAME_CHARS);
    assert_eq!(safe_name(&exact), exact);
}

#[test]
fn the_cut_counts_characters_and_never_splits_one() {
    // Seventy-nine one-byte characters, then two-byte ones: a cut at
    // eighty bytes would fall inside the first `é`.
    let text = format!("{}{}", "a".repeat(MAX_NAME_CHARS - 1), "é".repeat(5));
    let expected = format!("{}_", "a".repeat(MAX_NAME_CHARS - 1));
    assert_eq!(safe_name(&text), expected);
}

#[test]
fn empty_text_becomes_an_underscore() {
    assert_eq!(safe_name(""), "_");
}

#[test]
fn a_name_made_only_of_dots_becomes_an_underscore() {
    for dots in [".", "..", "...", &".".repeat(MAX_NAME_CHARS + 20)] {
        assert_eq!(safe_name(dots), "_", "{dots}");
    }
}

#[test]
fn dots_next_to_other_characters_are_kept() {
    assert_eq!(safe_name("..a"), "..a");
    assert_eq!(safe_name(".hidden"), ".hidden");
}

#[test]
fn a_path_traversal_attempt_becomes_one_harmless_component() {
    let name = safe_name("../../etc/passwd");
    assert_eq!(name, ".._.._etc_passwd");
    assert_eq!(key_fault(&format!("pots/{name}.json")), None);
}

#[test]
fn a_windows_drive_path_loses_its_colon_and_backslashes() {
    assert_eq!(
        safe_name("C:\\Users\\example-user"),
        "C__Users_example-user"
    );
}

#[test]
fn every_windows_device_name_gets_an_underscore_in_front() {
    let names = device_names();
    assert_eq!(names.len(), 4 + 2 * 9);
    for name in names {
        assert_eq!(safe_name(&name), format!("_{name}"));
    }
}

#[test]
fn a_device_name_is_recognised_in_any_case() {
    for name in device_names() {
        let lower = name.to_ascii_lowercase();
        assert_eq!(safe_name(&lower), format!("_{lower}"));
    }
    assert_eq!(safe_name("cOm7"), "_cOm7");
}

#[test]
fn only_the_part_before_the_first_dot_makes_a_device_name() {
    assert_eq!(safe_name("NUL.json"), "_NUL.json");
    assert_eq!(safe_name("aux.tar.gz"), "_aux.tar.gz");
    assert_eq!(safe_name("LPT1."), "_LPT1.");
    assert_eq!(safe_name("example.CON"), "example.CON");
    assert_eq!(safe_name("example.nul.json"), "example.nul.json");
}

#[test]
fn a_name_that_only_resembles_a_device_name_is_kept() {
    let kept = [
        "CONSOLE", "NULL", "AUX1", "COM", "LPT", "COM0", "LPT0", "COM10", "LPT1a", "_CON", "CON_",
        "CON-1",
    ];
    for name in kept {
        assert_eq!(safe_name(name), name);
    }
}

#[test]
fn a_device_name_followed_by_a_colon_is_no_device_name_any_more() {
    // The colon has become an underscore before the name is looked at.
    assert_eq!(safe_name("COM1:"), "COM1_");
}

#[test]
fn a_device_name_with_its_underscore_still_fits_in_eighty_characters() {
    let extension = "a".repeat(MAX_NAME_CHARS - "CON.".len());
    let name = safe_name(&format!("CON.{extension}"));
    // The underscore is paid for with the last character.
    let expected = format!("_CON.{}", "a".repeat(extension.len() - 1));
    assert_eq!(name, expected);
    assert_eq!(name.chars().count(), MAX_NAME_CHARS);
}

#[test]
fn a_pot_named_like_a_device_gets_a_file_that_is_no_device() {
    // Without the underscore the file would be `nul.json`, which Windows
    // takes for the device.
    assert_eq!(reading_key("nul"), "pots/_nul.json");
}
