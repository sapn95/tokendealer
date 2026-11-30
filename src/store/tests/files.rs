use super::*;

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
        override_since: Some(THEN + 30),
        override_asked_for: Vec::new(),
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
fn a_log_is_only_ever_added_to() {
    let (_dir, store) = store();
    store.append("example.log", "one").unwrap();
    store.append("example.log", "two").unwrap();
    let text = fs::read_to_string(store.root().join("example.log")).unwrap();
    assert_eq!(text, "one\ntwo\n");
}

#[cfg(unix)]
#[test]
fn a_log_is_readable_by_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, store) = store();
    store.append("example.log", "one").unwrap();
    let meta = fs::metadata(store.root().join("example.log")).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
}

#[test]
fn a_log_above_its_bound_is_moved_aside_before_the_next_line() {
    let (_dir, store) = store();
    let log = store.root().join("example.log");
    let full = "x".repeat(usize::try_from(MAX_LOG_BYTES).unwrap() + 1);
    fs::write(&log, &full).unwrap();
    store.append("example.log", "next").unwrap();
    assert_eq!(fs::read_to_string(&log).unwrap(), "next\n");
    let aside = store.root().join("example.log.1");
    assert_eq!(fs::read_to_string(aside).unwrap(), full);
}

#[test]
fn two_writers_that_find_the_log_too_large_keep_the_old_one_aside() {
    let (_dir, store) = store();
    let log = store.root().join("example.log");
    let full = "x".repeat(usize::try_from(MAX_LOG_BYTES).unwrap() + 1);
    fs::write(&log, &full).unwrap();
    let root = store.root().to_path_buf();
    let writers: Vec<_> = (0..8)
        .map(|n| {
            let root = root.clone();
            thread::spawn(move || {
                Store::open(&root)
                    .unwrap()
                    .patient()
                    .append("example.log", &format!("line {n}"))
                    .unwrap();
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    let aside = store.root().join("example.log.1");
    assert_eq!(fs::read_to_string(aside).unwrap(), full);
    assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 8);
}
