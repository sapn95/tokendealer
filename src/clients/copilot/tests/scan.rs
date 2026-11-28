//! The incremental scan of the event logs and its cache.

use super::*;

#[test]
fn the_cache_keeps_size_time_offset_and_the_highest_totals_of_each_log() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 2)]);
    date(&log, now());
    machine.share();
    let size = fs::metadata(&log).unwrap().len();
    let expected = LogState {
        size,
        modified: now(),
        offset: size,
        at: Some(instant(THIS_MONTH)),
        credits: 3.0,
        requests: 2.0,
        ..LogState::default()
    };
    let cache = machine.cache(&credit_pot());
    assert_eq!(
        cache.logs,
        BTreeMap::from([(SESSION.to_string(), expected)])
    );
}

#[test]
fn the_cache_keeps_the_sums_of_the_records_and_what_was_reached_before_the_month() {
    let machine = Machine::new();
    let lines = [
        user_call(LAST_MONTH, 3 * CREDIT),
        checkpoint(LAST_MONTH, 3 * CREDIT, 1),
        user_call(THIS_MONTH, 2 * CREDIT),
    ];
    machine.write_log(SESSION, &lines);
    machine.share();
    let state = machine.cache(&credit_pot()).logs[SESSION];
    let sums = (state.record_nano, state.record_requests);
    assert_eq!(sums, ((3 * CREDIT + 2 * CREDIT) as f64, 1.0 + 1.0));
    assert_eq!((state.earlier_credits, state.earlier_requests), (3.0, 1.0));
    assert_eq!((state.credits, state.requests), (3.0 + 2.0, 1.0 + 1.0));
    assert_eq!(state.at, Some(instant(THIS_MONTH)));
}

#[test]
fn a_cache_written_before_the_sums_of_the_records_were_kept_is_built_again() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    let size = fs::metadata(&log).unwrap().len();
    // The state of a log as it was kept before: read to its end, with a
    // count the log does not hold. Believed, it would give nine credits.
    let old = json!({"logs": {SESSION: {
        "size": size, "modified": 0, "offset": size, "in_long_line": false,
        "at": instant(THIS_MONTH), "credits": 9.0, "requests": 1.0,
    }}});
    let file = machine.cache_file(&credit_pot());
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, old.to_string()).unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
}

#[test]
fn only_bytes_after_the_offset_are_read() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(1.0));
    // The line that was read now states more, and a line follows it. A
    // scan that started over would find the nine.
    let lines = [
        checkpoint(THIS_MONTH, 9 * CREDIT, 1),
        checkpoint(THIS_MONTH, 2 * CREDIT, 1),
    ];
    fs::write(&log, text(&lines)).unwrap();
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn a_log_that_shrank_is_read_from_the_start() {
    let machine = Machine::new();
    let first = text(&[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
    let log = machine.write_log(SESSION, &[]);
    // A second line is still being written, so the offset stays behind
    // the first one, which is exactly as long as the log that replaces it.
    fs::write(&log, format!("{first}{{\"type\":\"session.usage_che")).unwrap();
    assert_eq!(machine.share(), of_limit(5.0));
    fs::write(&log, text(&[checkpoint(THIS_MONTH, CREDIT, 1)])).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_log_whose_modification_time_went_backwards_is_read_from_the_start() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 6 * CREDIT, 1)]);
    date(&log, now());
    assert_eq!(machine.share(), of_limit(6.0));
    // The same size, so nothing but the time tells that it is another log.
    fs::write(&log, text(&[checkpoint(THIS_MONTH, 2 * CREDIT, 1)])).unwrap();
    date(&log, now() - 3_600);
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn an_offset_beyond_the_end_of_its_log_is_not_believed() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 2 * CREDIT, 1)]);
    date(&log, now());
    let stale = LogState {
        size: 1,
        modified: now(),
        offset: 1_000_000,
        ..LogState::default()
    };
    let cache = Cache {
        logs: BTreeMap::from([(SESSION.to_string(), stale)]),
        ..Cache::default()
    };
    machine
        .store
        .write(&scan_key(&credit_pot().id), &cache)
        .unwrap();
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn a_scan_cache_of_fifty_thousand_sessions_is_written_and_read_back() {
    let machine = Machine::new();
    let pot = credit_pot();
    let state = |session: u64| LogState {
        size: 4_096 + session,
        modified: now(),
        offset: 4_096 + session,
        at: Some(now()),
        credits: 0.080_388,
        requests: 1.0,
        ..LogState::default()
    };
    // Session directories are named by a UUID, 36 characters long.
    let name = |session: u64| format!("0a1b2c3d-0000-4000-8000-{session:012}");
    let cache = Cache {
        logs: (0..50_000).map(|n| (name(n), state(n))).collect(),
        ..Cache::default()
    };
    machine.store.write(&scan_key(&pot.id), &cache).unwrap();
    assert!(fs::metadata(machine.cache_file(&pot)).unwrap().len() > 1024 * 1024);
    assert_eq!(machine.cache(&pot), cache);
}

#[test]
fn a_log_that_is_gone_keeps_its_count_and_drops_its_offset() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(3.0 + 4.0));
    fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
    assert_eq!(machine.share(), of_limit(3.0 + 4.0));
    let gone = machine.cache(&credit_pot()).logs[SESSION];
    assert!(gone.gone);
    assert_eq!((gone.size, gone.offset, gone.modified), (0, 0, 0));
}

#[test]
fn a_log_that_is_gone_drops_out_once_its_month_is_over() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[]);
    machine.share();
    fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
    machine.share();
    let next_month = time::next_month_start(now()) + 86_400;
    let ctx = SourceCtx {
        store: &machine.store,
        home: &machine.home(),
        now: next_month,
        max_bytes: None,
    };
    Copilot.read_usage(&credit_pot(), &ctx).unwrap();
    let cache = machine.cache(&credit_pot());
    assert_eq!(cache.logs.keys().collect::<Vec<_>>(), [OTHER_SESSION]);
}

#[test]
fn a_log_that_was_moved_to_another_name_is_counted_once() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(3.0));
    let to = machine.sessions().join(OTHER_SESSION);
    fs::rename(machine.sessions().join(SESSION), &to).unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
    let cache = machine.cache(&credit_pot());
    assert_eq!(cache.logs.keys().collect::<Vec<_>>(), [OTHER_SESSION]);
}

#[cfg(unix)]
#[test]
fn a_log_whose_replacement_cannot_be_opened_keeps_its_state_until_it_can() {
    use std::os::unix::fs::PermissionsExt;
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
    date(&log, now() - 60);
    assert_eq!(machine.share(), of_limit(5.0));
    let before = machine.cache(&credit_pot()).logs[SESSION];
    let lines = [
        user_message(THIS_MONTH),
        checkpoint(THIS_MONTH, 2 * CREDIT, 1),
    ];
    fs::write(&log, text(&lines)).unwrap();
    date(&log, now());
    fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();
    if File::open(&log).is_ok() {
        // Whoever runs this may open any file; nothing can be tried.
        fs::set_permissions(&log, fs::Permissions::from_mode(0o644)).unwrap();
        eprintln!("skipped: a file without permissions can still be opened here");
        return;
    }
    machine.share();
    let kept = machine.cache(&credit_pot()).logs[SESSION];
    fs::set_permissions(&log, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(kept, before);
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn a_gone_log_that_turns_up_again_is_counted_once() {
    let machine = Machine::new();
    let lines = [checkpoint(THIS_MONTH, 3 * CREDIT, 1)];
    machine.write_log(SESSION, &lines);
    machine.write_log(OTHER_SESSION, &[]);
    assert_eq!(machine.share(), of_limit(3.0));
    fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(3.0));
}

#[test]
fn a_log_written_anew_with_a_later_time_and_more_bytes_is_read_from_the_start() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
    date(&log, now() - 60);
    assert_eq!(machine.share(), of_limit(5.0));
    // Another log in its place: a longer first line, so a newline does
    // not end where the old one ended, and a count below the old one.
    let lines = [
        user_message(THIS_MONTH),
        checkpoint(THIS_MONTH, 2 * CREDIT, 1),
    ];
    fs::write(&log, text(&lines)).unwrap();
    date(&log, now());
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn a_last_line_without_a_newline_waits_for_the_next_scan() {
    let machine = Machine::new();
    let first = text(&[checkpoint(THIS_MONTH, CREDIT, 1)]);
    let log = machine.write_log(SESSION, &[]);
    // The second line is complete but for its newline.
    let second = checkpoint(THIS_MONTH, 2 * CREDIT, 1);
    fs::write(&log, format!("{first}{second}")).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
    assert_eq!(
        machine.cache(&credit_pot()).logs[SESSION].offset,
        first.len() as u64
    );
    append(&log, "\n");
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn an_unfinished_last_line_is_charged_to_the_limit_once_and_not_on_every_scan() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[]);
    let unfinished = checkpoint(THIS_MONTH, 2 * CREDIT, 1);
    fs::write(&log, &unfinished).unwrap();
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    // The limit is used up by the unfinished line of the first log.
    let limit = Some(unfinished.len() as u64);
    assert_eq!(machine.usage(&credit_pot(), limit), None);
    let reading = machine.usage(&credit_pot(), limit).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(4.0));
}

#[test]
fn a_line_that_does_not_contain_the_name_of_a_totals_event_is_not_parsed() {
    let machine = Machine::new();
    // An escaped underscore: the same event name to a JSON parser, and
    // not the name to a search of the text.
    let hidden =
        checkpoint(THIS_MONTH, 9 * CREDIT, 1).replace("usage_checkpoint", "usage\\u005fcheckpoint");
    assert!(totals_of_line(&hidden).is_some());
    machine.write_log(SESSION, &[hidden, checkpoint(THIS_MONTH, CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_line_that_is_not_utf8_is_passed_over() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[]);
    let mut bytes = b"\xff session.shutdown \xfe\n".to_vec();
    bytes.extend(text(&[checkpoint(THIS_MONTH, CREDIT, 1)]).as_bytes());
    fs::write(&log, bytes).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_line_longer_than_one_mebibyte_is_passed_over() {
    let machine = Machine::new();
    let too_long = MEBIBYTE + 1;
    let lines = [
        padded_checkpoint(THIS_MONTH, 9 * CREDIT, too_long),
        checkpoint(THIS_MONTH, CREDIT, 1),
    ];
    assert!(totals_of_line(&lines[0]).is_some());
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_line_of_exactly_one_mebibyte_is_read() {
    let machine = Machine::new();
    let lines = [
        padded_checkpoint(THIS_MONTH, 9 * CREDIT, MEBIBYTE),
        checkpoint(THIS_MONTH, CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(9.0));
}

#[test]
fn the_rest_of_a_long_line_is_not_a_line_of_its_own() {
    let machine = Machine::new();
    let filler = "x".repeat(MEBIBYTE + 1);
    // Cut after the filler, what remains of the first line is a totals line.
    let lines = [
        format!("{filler}{}", checkpoint(THIS_MONTH, 9 * CREDIT, 1)),
        checkpoint(THIS_MONTH, CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_scan_that_stops_inside_a_long_line_goes_on_passing_it_over() {
    let machine = Machine::new();
    let filler = "x".repeat(MEBIBYTE + 1);
    let first_piece = filler.len() as u64;
    let lines = [
        format!("{filler}{}", checkpoint(THIS_MONTH, 9 * CREDIT, 1)),
        checkpoint(THIS_MONTH, CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.usage(&credit_pot(), Some(first_piece)), None);
    let state = machine.cache(&credit_pot()).logs[SESSION];
    assert_eq!((state.offset, state.in_long_line), (first_piece, true));
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_scan_that_reaches_its_limit_gives_no_reading_and_stores_how_far_it_came() {
    let machine = Machine::new();
    let first = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    let limit = fs::metadata(&first).unwrap().len();
    assert_eq!(machine.usage(&credit_pot(), Some(limit)), None);
    let cache = machine.cache(&credit_pot());
    assert_eq!(
        (cache.logs[SESSION].offset, cache.logs[OTHER_SESSION].offset),
        (limit, 0)
    );
}

#[test]
fn a_scan_that_stopped_goes_on_where_it_stopped() {
    let machine = Machine::new();
    let first = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    let limit = fs::metadata(&first).unwrap().len();
    assert_eq!(machine.usage(&credit_pot(), Some(limit)), None);
    // The same limit is enough now: only the second log is still unread.
    let reading = machine.usage(&credit_pot(), Some(limit)).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(3.0 + 4.0));
}

#[test]
fn a_limit_that_is_exactly_enough_does_not_stop_the_scan() {
    let machine = Machine::new();
    let first = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    let second = machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    let both = fs::metadata(&first).unwrap().len() + fs::metadata(&second).unwrap().len();
    let reading = machine.usage(&credit_pot(), Some(both)).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(3.0 + 4.0));
}

#[test]
fn a_limit_of_nothing_reads_nothing() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    assert_eq!(machine.usage(&credit_pot(), Some(0)), None);
    assert_eq!(machine.cache(&credit_pot()).logs[SESSION].offset, 0);
}

#[test]
fn a_scan_with_nothing_new_to_read_is_not_stopped_by_its_limit() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(3.0));
    let reading = machine.usage(&credit_pot(), Some(0)).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(3.0));
}

#[test]
fn a_scan_stops_at_the_end_of_a_line_and_never_inside_one() {
    let machine = Machine::new();
    let lines = [
        checkpoint(THIS_MONTH, CREDIT, 1),
        checkpoint(THIS_MONTH, 2 * CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    // One byte is less than any line, and still the first one is taken in.
    assert_eq!(machine.usage(&credit_pot(), Some(1)), None);
    let state = machine.cache(&credit_pot()).logs[SESSION];
    assert_eq!(state.offset, text(&lines[..1]).len() as u64);
    assert_eq!(state.credits, 1.0);
    let reading = machine.usage(&credit_pot(), Some(1)).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(2.0));
}

#[test]
fn sessions_are_read_in_sorted_order() {
    let machine = Machine::new();
    let names: Vec<String> = (0..12).map(|n| format!("session-{n:02}")).collect();
    // Created last to first, so that no file system lists them sorted by
    // the order they were made in.
    for name in names.iter().rev() {
        machine.write_log(name, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    }
    let one = fs::metadata(machine.log("session-00")).unwrap().len();
    assert_eq!(machine.usage(&credit_pot(), Some(4 * one)), None);
    let cache = machine.cache(&credit_pot());
    let read: Vec<&String> = names
        .iter()
        .filter(|name| cache.logs[*name].offset > 0)
        .collect();
    assert_eq!(read, names.iter().take(4).collect::<Vec<_>>());
}

#[cfg(unix)]
#[test]
fn a_log_behind_a_symbolic_link_is_not_read() {
    let machine = Machine::new();
    let elsewhere = machine.root.path().join("elsewhere.jsonl");
    fs::write(&elsewhere, text(&[checkpoint(THIS_MONTH, 9 * CREDIT, 1)])).unwrap();
    fs::create_dir_all(machine.sessions().join(SESSION)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, machine.log(SESSION)).unwrap();
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(1.0));
}

#[cfg(unix)]
#[test]
fn a_session_directory_behind_a_symbolic_link_is_not_read() {
    let machine = Machine::new();
    let elsewhere = machine.root.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let line = checkpoint(THIS_MONTH, 9 * CREDIT, 1);
    fs::write(elsewhere.join(EVENT_LOG), text(&[line])).unwrap();
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    std::os::unix::fs::symlink(&elsewhere, machine.sessions().join(SESSION)).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_log_that_is_not_a_regular_file_is_not_read() {
    let machine = Machine::new();
    fs::create_dir_all(machine.log(SESSION)).unwrap();
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(1.0));
    let cache = machine.cache(&credit_pot());
    assert_eq!(cache.logs.keys().collect::<Vec<_>>(), [OTHER_SESSION]);
}

#[test]
fn a_file_directly_in_session_state_is_not_a_session() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    let stray = machine.sessions().join(EVENT_LOG);
    fs::write(stray, text(&[checkpoint(THIS_MONTH, 9 * CREDIT, 1)])).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_cache_that_cannot_be_read_is_built_again() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    let file = machine.cache_file(&credit_pot());
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{ not json").unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
    assert_eq!(machine.cache(&credit_pot()).logs[SESSION].credits, 3.0);
}

#[test]
fn a_scan_that_learned_nothing_leaves_the_cache_file_alone() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.share();
    // The same cache in another spelling: a write would bring back the
    // store's own.
    let file = machine.cache_file(&credit_pot());
    let compact = serde_json::to_string(&machine.cache(&credit_pot())).unwrap();
    fs::write(&file, &compact).unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
    assert_eq!(fs::read_to_string(&file).unwrap(), compact);
}

#[cfg(unix)]
#[test]
fn a_log_that_cannot_be_read_makes_the_reading_wait_until_it_can() {
    use std::os::unix::fs::PermissionsExt;
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
    fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();
    if File::open(&log).is_ok() {
        fs::set_permissions(&log, fs::Permissions::from_mode(0o644)).unwrap();
        eprintln!("skipped: a file without permissions can still be opened here");
        return;
    }
    // Reported as nothing used, it would be taken for a complete reading.
    let unreadable = machine.usage(&credit_pot(), None);
    fs::set_permissions(&log, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(unreadable, None);
    assert_eq!(machine.share(), of_limit(5.0));
}

#[test]
fn two_sessions_that_count_the_same_are_both_kept_when_one_log_goes() {
    let machine = Machine::new();
    let lines = [checkpoint(THIS_MONTH, 2 * CREDIT, 1)];
    machine.write_log(SESSION, &lines);
    machine.write_log(OTHER_SESSION, &lines);
    assert_eq!(machine.share(), of_limit(4.0));
    fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
    assert_eq!(machine.share(), of_limit(4.0));
}

#[test]
fn a_pot_whose_directory_changed_does_not_keep_the_cache_of_the_old_one() {
    let machine = Machine::new();
    let at = |dir: &str| {
        let home = machine.root.path().join(dir);
        let log = home.join(SESSION_STATE).join(SESSION).join(EVENT_LOG);
        (home, log)
    };
    let (home_a, log_a) = at("a");
    let (home_b, log_b) = at("b");
    // Same length, same newline, same time: only the count differs.
    for (log, credits) in [(&log_a, 2), (&log_b, 3)] {
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(log, text(&[checkpoint(THIS_MONTH, credits * CREDIT, 1)])).unwrap();
        date(log, now());
    }
    let limit = format!("limit = {{ amount = {CREDIT_LIMIT}, unit = \"credits\" }}");
    let pot_in = |home: &Path| pot(&format!("home = {:?}\n{limit}", home.to_str().unwrap()));
    let share = |home: &Path| machine.usage(&pot_in(home), None).unwrap().windows[0].used;
    assert_eq!(share(&home_a), of_limit(2.0));
    assert_eq!(share(&home_b), of_limit(3.0));
}
