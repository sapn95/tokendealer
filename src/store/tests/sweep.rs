use super::*;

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
fn a_file_that_vanished_since_it_was_listed_is_neither_expired_nor_an_error() {
    let (dir, _store) = store();
    let gone = dir.path().join("gone.json");
    assert!(!expired(&gone, THEN).unwrap());
    assert!(!remove(&gone).unwrap());
}

#[cfg(unix)]
#[test]
fn a_path_below_a_file_is_an_error_to_look_at_or_to_remove() {
    let (dir, _store) = store();
    let file = dir.path().join("file.json");
    fs::write(&file, "{}").unwrap();
    let below = file.join("record.json");
    assert!(expired(&below, THEN).is_err());
    assert!(remove(&below).is_err());
}

#[test]
fn a_time_before_the_epoch_is_negative_seconds() {
    assert_eq!(unix_seconds(UNIX_EPOCH - Duration::from_secs(5)), -5);
}
