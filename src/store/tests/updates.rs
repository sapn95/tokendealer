use super::*;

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
fn a_strict_update_that_grows_the_file_past_the_bound_is_refused_and_keeps_the_old_file() {
    let (_dir, store) = store();
    store
        .update_pins(|pins| {
            pins.dirs
                .insert("/home/example-user/work".to_string(), "work".to_string());
        })
        .unwrap();
    let kept = fs::read(store.root().join(PINS)).unwrap();
    // 6,000 keys of 200 characters are more than 1 MiB as written.
    let result = store.update_pins(|pins| {
        for number in 0..6_000 {
            pins.dirs
                .insert(format!("/{number:0>199}"), "work".to_string());
        }
    });
    let (kind, path) = io_fault(result);
    assert_eq!(kind, io::ErrorKind::InvalidData);
    assert_eq!(path, store.root().join(PINS));
    // What was decided before is still there, and still readable.
    assert_eq!(fs::read(store.root().join(PINS)).unwrap(), kept);
    let pins = store.pins().unwrap();
    assert_eq!(pins.dirs.len(), 1);
    assert_eq!(names(store.root()), [LOCK_FILE, PINS]);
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
    let held = hold(&store);
    let (send, receive) = mpsc::channel();
    let taken = thread::scope(|scope| {
        let waiter = scope.spawn(|| {
            send.send(()).unwrap();
            acquire(store.root(), STUCK).map(|_| ())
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

/// Sets the flag when dropped, so that a reader that polls it ends on
/// unwinding as it does on a normal end.
struct StopReader<'a>(&'a AtomicBool);

impl Drop for StopReader<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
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
    let started = AtomicBool::new(false);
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
                        started.store(true, Ordering::Release);
                    }
                    // On Unix the file is always there. Only Windows may
                    // refuse a read while the file is being replaced.
                    Err(error) if cfg!(unix) => panic!("{error}"),
                    Err(_) => {}
                }
            }
            complete
        });
        // However the write loop ends, a panic included, the reader is told
        // to stop before the scope waits for it.
        let _stop = StopReader(&done);
        // The reader has seen the file at least once before the writes
        // start, or has ended without doing so.
        while !started.load(Ordering::Acquire) && !reader.is_finished() {
            thread::yield_now();
        }
        for round in 1..=WRITES {
            store.write("list.json", &list(round)).unwrap();
        }
        done.store(true, Ordering::Relaxed);
        reader.join().unwrap()
    });
    assert!(complete_reads > 0);
}
