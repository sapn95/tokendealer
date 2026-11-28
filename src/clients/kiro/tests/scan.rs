//! The incremental scan of the session logs and its cache.

use super::*;

#[test]
fn a_log_is_only_read_from_where_the_last_scan_stopped() {
    let machine = Machine::new();
    let (first, changed) = (
        usage_line("2026-11-27T10:00:00.000Z", 0.25),
        usage_line("2026-11-27T10:00:00.000Z", 0.75),
    );
    assert_eq!(first.len(), changed.len());
    let path = machine.write_log("workspace-a", "sess_1", &first);
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    // A scan from the start would now find 0.75 where it found 0.25.
    let added = usage_line("2026-11-27T11:00:00.000Z", 0.5);
    fs::write(&path, format!("{changed}{added}")).unwrap();
    assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
}

#[test]
fn a_log_that_shrank_is_read_from_the_start() {
    let machine = Machine::new();
    let lines = [
        usage_line("2026-11-27T10:00:00.000Z", 0.25),
        usage_line("2026-11-27T11:00:00.000Z", 0.5),
    ];
    let path = machine.write_log("workspace-a", "sess_1", &lines.concat());
    assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
    fs::write(&path, usage_line("2026-11-27T12:00:00.000Z", 2.0)).unwrap();
    assert_eq!(machine.used(), 2.0 / POT_LIMIT);
}

#[test]
fn a_log_whose_modification_time_went_backwards_is_read_from_the_start() {
    let machine = Machine::new();
    let (first, replaced) = (
        usage_line("2026-11-27T10:00:00.000Z", 0.25),
        usage_line("2026-11-27T10:00:00.000Z", 0.75),
    );
    assert_eq!(first.len(), replaced.len());
    let path = machine.write_log("workspace-a", "sess_1", &first);
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    let written = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, replaced).unwrap();
    set_modified(&path, written - Duration::from_secs(3_600));
    assert_eq!(machine.used(), 0.75 / POT_LIMIT);
}

#[test]
fn a_log_that_is_gone_keeps_its_usage_and_drops_its_offset() {
    let machine = Machine::new();
    let first = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    let second = usage_line("2026-11-27T11:00:00.000Z", 0.5);
    machine.write_log("workspace-a", "sess_1", &first);
    machine.write_log("workspace-a", "sess_2", &second);
    assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
    fs::remove_dir_all(machine.sessions().join("workspace-a/sess_1")).unwrap();
    assert_eq!(machine.used(), (0.5 + 0.25) / POT_LIMIT);
    let gone = &machine.cache().files["workspace-a/sess_1"];
    assert!(gone.gone);
    assert_eq!((gone.size, gone.offset, gone.modified), (0, 0, 0));
    assert_eq!(gone.entries.len(), 1);
}

#[test]
fn the_usage_of_logs_is_kept_when_the_whole_sessions_directory_is_gone() {
    let machine = Machine::new();
    machine.write_log(
        "workspace-a",
        "sess_1",
        &usage_line("2026-11-27T10:00:00.000Z", 0.25),
    );
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    fs::remove_dir_all(machine.sessions()).unwrap();
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
}

#[test]
fn the_usage_of_a_gone_log_is_forgotten_with_its_month() {
    let machine = Machine::new();
    machine.write_log(
        "workspace-a",
        "sess_1",
        &usage_line("2026-11-10T10:00:00.000Z", 1.0),
    );
    machine.write_log("workspace-a", "sess_2", "");
    machine.read_at(&pot(), now(), None);
    fs::remove_dir_all(machine.sessions().join("workspace-a/sess_1")).unwrap();
    machine.read_at(&pot(), now(), None);
    assert!(machine.cache().files.contains_key("workspace-a/sess_1"));
    // Two months on, November lies before what any period needs.
    machine.read_at(&pot(), at("2027-01-15T12:00:00Z"), None);
    let cached: Vec<_> = machine.cache().files.into_keys().collect();
    assert_eq!(cached, ["workspace-a/sess_2"]);
}

#[test]
fn a_log_that_was_moved_to_another_name_is_counted_once() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    machine.write_log("workspace-a", "sess_1", &line);
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    let (from, to) = (
        machine.sessions().join("workspace-a/sess_1"),
        machine.sessions().join("workspace-b/sess_1"),
    );
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::rename(&from, &to).unwrap();
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    assert!(machine.cache().files["workspace-a/sess_1"].gone);
}

#[test]
fn a_gone_log_that_turns_up_again_is_counted_once() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    machine.write_log("workspace-a", "sess_1", &line);
    machine.write_log("workspace-a", "sess_2", "");
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    let dir = machine.sessions().join("workspace-a/sess_1");
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    machine.write_log("workspace-a", "sess_1", &line);
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
}

#[test]
fn a_log_written_anew_with_a_later_time_and_more_bytes_is_read_from_the_start() {
    let machine = Machine::new();
    let first = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    let path = machine.write_log("workspace-a", "sess_1", &first);
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    let written = fs::metadata(&path).unwrap().modified().unwrap();
    // Another log in its place, restored from a backup or rewritten: its
    // first line is longer, so a newline does not end where the old one
    // ended.
    let replaced = format!(
        "{}{}",
        usage_line("2026-11-27T11:00:00.000Z", 0.5),
        usage_line("2026-11-27T12:00:00.000Z", 0.125)
    );
    fs::write(&path, replaced).unwrap();
    set_modified(&path, written + Duration::from_secs(10));
    assert_eq!(machine.used(), (0.5 + 0.125) / POT_LIMIT);
}

#[test]
fn the_entries_of_a_period_that_began_two_months_back_are_kept() {
    let machine = Machine::new();
    // A reset on the 31st, which has passed: the periods run from the
    // 31st of one month to about the 31st of the next, so the period of
    // the 1st of March began on the 31st of January.
    machine.calibrate(&Calibration {
        used: 0.0,
        limit: 1000.0,
        resets_at: at("2027-01-31T00:00:00Z"),
        observed_at: at("2027-01-01T00:00:00Z"),
    });
    let log = format!(
        "{}{}",
        usage_line("2027-01-31T10:00:00.000Z", 1.0),
        usage_line("2027-02-15T10:00:00.000Z", 2.0)
    );
    machine.write_log("workspace-a", "sess_1", &log);
    let now = at("2027-03-01T12:00:00Z");
    let credits = || month(&machine.read_at(&pot(), now, None).unwrap()).used * 1000.0;
    assert!((credits() - 3.0).abs() < 1e-9, "{}", credits());
    // A second look reads the cache, which must still hold January.
    assert!((credits() - 3.0).abs() < 1e-9, "{}", credits());
}

#[test]
fn a_last_line_without_a_newline_waits_for_the_next_scan() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    let path = machine.write_log("workspace-a", "sess_1", line.trim_end());
    assert_eq!(machine.used(), 0.0);
    File::options()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"\n")
        .unwrap();
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
}

#[test]
fn an_unfinished_last_line_is_charged_to_the_byte_limit_once_and_not_on_every_scan() {
    let machine = Machine::new();
    let unfinished = usage_json("2026-11-27T10:00:00.000Z", &[0.25]);
    machine.write_log("workspace-a", "sess_1", &unfinished);
    let line = usage_line("2026-11-27T11:00:00.000Z", 0.5);
    machine.write_log("workspace-b", "sess_1", &line);
    // The limit is used up by the unfinished line of the first log.
    let limit = Some(unfinished.len() as u64);
    assert_eq!(machine.read_at(&pot(), now(), limit), None);
    let reading = machine.read_at(&pot(), now(), limit).unwrap();
    assert_eq!(month(&reading).used, 0.5 / POT_LIMIT);
}

#[test]
fn an_unfinished_last_line_is_read_again_once_its_log_has_changed() {
    let machine = Machine::new();
    let unfinished = usage_json("2026-11-27T10:00:00.000Z", &[0.25]);
    let path = machine.write_log("workspace-a", "sess_1", &unfinished);
    assert_eq!(machine.used(), 0.0);
    assert_eq!(machine.used(), 0.0);
    let next = usage_line("2026-11-27T11:00:00.000Z", 0.5);
    fs::write(&path, format!("{unfinished}\n{next}")).unwrap();
    assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
}

#[test]
fn an_unfinished_last_line_longer_than_one_mebibyte_is_passed_over_like_a_long_line() {
    let machine = Machine::new();
    let endless = "x".repeat(MAX_LINE_BYTES + 1);
    machine.write_log("workspace-a", "sess_1", &endless);
    machine.read(&pot());
    let record = &machine.cache().files["workspace-a/sess_1"];
    assert_eq!(record.offset, endless.len() as u64);
}

#[test]
fn one_endless_unfinished_line_does_not_keep_a_bounded_scan_from_the_logs_after_it() {
    let machine = Machine::new();
    let endless = "x".repeat(MAX_LINE_BYTES + 1);
    machine.write_log("workspace-a", "sess_1", &endless);
    let line = usage_line("2026-11-27T11:00:00.000Z", 0.5);
    machine.write_log("workspace-b", "sess_1", &line);
    // A limit below the endless line: the first scan spends it there.
    let limit = Some(MAX_LINE_BYTES as u64);
    assert_eq!(machine.read_at(&pot(), now(), limit), None);
    let reading = machine.read_at(&pot(), now(), limit).unwrap();
    assert_eq!(month(&reading).used, 0.5 / POT_LIMIT);
}

#[test]
fn what_follows_an_endless_line_up_to_its_newline_is_not_a_line_of_its_own() {
    let machine = Machine::new();
    let endless = "x".repeat(MAX_LINE_BYTES + 1);
    let path = machine.write_log("workspace-a", "sess_1", &endless);
    machine.read(&pot());
    // The line ends at last, and its end reads as usage like any line.
    let end = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    let next = usage_line("2026-11-27T11:00:00.000Z", 0.5);
    fs::write(&path, format!("{endless}{end}{next}")).unwrap();
    assert_eq!(machine.used(), 0.5 / POT_LIMIT);
}

#[cfg(unix)]
#[test]
fn a_log_that_cannot_be_read_is_skipped_and_keeps_what_was_known_of_it() {
    use std::os::unix::fs::PermissionsExt;
    let machine = Machine::new();
    let line = |credits| usage_line("2026-11-27T10:00:00.000Z", credits);
    let locked = machine.write_log("workspace-a", "sess_1", &line(0.25));
    machine.write_log("workspace-b", "sess_1", &line(0.5));
    assert_eq!(machine.used(), (0.25 + 0.5) / POT_LIMIT);
    // Nobody may read the first log any more, the user who runs the
    // tests included; a later log has gained a line meanwhile.
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    machine.write_log("workspace-c", "sess_1", &line(1.0));
    assert_eq!(machine.used(), (0.25 + 0.5 + 1.0) / POT_LIMIT);
}

#[cfg(unix)]
#[test]
fn a_log_that_could_not_be_read_is_tried_again_by_the_next_scan() {
    use std::os::unix::fs::PermissionsExt;
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    let locked = machine.write_log("workspace-a", "sess_1", &line);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(machine.used(), 0.0);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
}

#[test]
fn a_line_is_counted_once_however_often_the_log_is_scanned() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    machine.write_log("workspace-a", "sess_1", &line);
    let scans = [machine.used(), machine.used(), machine.used()];
    assert_eq!(scans, [0.25 / POT_LIMIT; 3]);
}

#[test]
fn entries_older_than_the_month_before_the_current_one_are_forgotten() {
    let machine = Machine::new();
    let lines = [
        usage_line("2026-09-30T23:59:59.000Z", 0.25),
        usage_line("2026-10-01T00:00:00.000Z", 0.5),
    ];
    machine.write_log("workspace-a", "sess_1", &lines.concat());
    machine.read(&pot());
    let kept = Entry {
        at: at("2026-10-01T00:00:00Z"),
        credits: 0.5,
    };
    assert_eq!(machine.cache().files["workspace-a/sess_1"].entries, [kept]);
}

#[test]
fn a_turn_without_credits_takes_no_room_in_the_cache() {
    let machine = Machine::new();
    let failed = format!("{}\n", usage_json("2026-11-27T10:00:00.000Z", &[]));
    machine.write_log("workspace-a", "sess_1", &failed);
    machine.read(&pot());
    assert_eq!(machine.cache().files["workspace-a/sess_1"].entries, []);
}

#[test]
fn a_line_of_exactly_one_mebibyte_is_still_read() {
    let machine = Machine::new();
    let long = padded_usage_json("2026-11-27T10:00:00.000Z", 0.25, MAX_LINE_BYTES);
    machine.write_log("workspace-a", "sess_1", &format!("{long}\n"));
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
}

#[test]
fn a_line_longer_than_one_mebibyte_is_skipped_and_the_next_one_is_read() {
    let machine = Machine::new();
    let long = padded_usage_json("2026-11-27T10:00:00.000Z", 0.25, MAX_LINE_BYTES + 1);
    // Only its length keeps the line out: it reads as usage like any other.
    assert_eq!(usage_of_line(&long).unwrap().1, 0.25);
    let next = usage_line("2026-11-27T11:00:00.000Z", 0.5);
    machine.write_log("workspace-a", "sess_1", &format!("{long}\n{next}"));
    assert_eq!(machine.used(), 0.5 / POT_LIMIT);
}

#[test]
fn lines_that_say_nothing_about_usage_are_passed_over() {
    let machine = Machine::new();
    let lines = [
        other_line("2026-11-27T09:00:00.000Z"),
        "not json at all\n".to_string(),
        "\n".to_string(),
        usage_line("2026-11-27T10:00:00.000Z", 0.25),
    ];
    machine.write_log("workspace-a", "sess_1", &lines.concat());
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
}

#[test]
fn a_scan_that_reaches_the_byte_limit_gives_no_reading_and_stores_how_far_it_came() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    machine.write_log("workspace-a", "sess_1", &line.repeat(3));
    let one_line = line.len() as u64;
    assert_eq!(machine.read_at(&pot(), now(), Some(one_line)), None);
    assert_eq!(machine.cache().files["workspace-a/sess_1"].offset, one_line);
}

#[test]
fn repeated_scans_within_the_byte_limit_finish_the_job_in_pieces() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    let lines = 3;
    machine.write_log("workspace-a", "sess_1", &line.repeat(lines));
    let limit = Some(line.len() as u64);
    let mut calls = 1;
    let reading = loop {
        if let Some(reading) = machine.read_at(&pot(), now(), limit) {
            break reading;
        }
        calls += 1;
    };
    assert_eq!(calls, lines);
    assert_eq!(month(&reading).used, (0.25 + 0.25 + 0.25) / POT_LIMIT);
}

#[test]
fn the_byte_limit_holds_for_all_logs_together() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    machine.write_log("workspace-a", "sess_1", &line);
    machine.write_log("workspace-b", "sess_1", &line);
    let limit = Some(line.len() as u64);
    assert_eq!(machine.read_at(&pot(), now(), limit), None);
    let reading = machine.read_at(&pot(), now(), limit).unwrap();
    assert_eq!(month(&reading).used, (0.25 + 0.25) / POT_LIMIT);
}

#[test]
fn a_byte_limit_that_is_not_reached_does_not_keep_the_reading_back() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    machine.write_log("workspace-a", "sess_1", &line);
    let reading = machine.read_at(&pot(), now(), Some(line.len() as u64));
    assert_eq!(month(&reading.unwrap()).used, 0.25 / POT_LIMIT);
}

#[test]
fn logs_are_scanned_in_the_order_of_their_names() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    let names = ["h", "g", "f", "e", "d", "c", "b", "a"];
    for workspace in names {
        machine.write_log(workspace, "sess_1", &line);
    }
    machine.read_at(&pot(), now(), Some(line.len() as u64));
    let cache = machine.cache();
    let read: Vec<_> = cache
        .files
        .iter()
        .filter(|(_, record)| record.offset > 0)
        .collect();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].0, "a/sess_1");
}

#[test]
fn only_logs_two_levels_below_sessions_are_read() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    let path = machine.write_log("workspace-a", "sess_1", &line);
    let session = path.parent().unwrap();
    fs::write(session.parent().unwrap().join(LOG_FILE), &line).unwrap();
    fs::create_dir(session.join("deeper")).unwrap();
    fs::write(session.join("deeper").join(LOG_FILE), &line).unwrap();
    fs::write(machine.sessions().join(LOG_FILE), &line).unwrap();
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
}

#[cfg(unix)]
#[test]
fn a_log_that_is_a_symbolic_link_is_not_read() {
    let machine = Machine::new();
    let real = machine.home.path().join("elsewhere.jsonl");
    fs::write(&real, usage_line("2026-11-27T10:00:00.000Z", 0.25)).unwrap();
    std::os::unix::fs::symlink(&real, machine.log("workspace-a", "sess_1")).unwrap();
    assert_eq!(machine.used(), 0.0);
}

#[cfg(unix)]
#[test]
fn a_session_directory_that_is_a_symbolic_link_is_not_entered() {
    let machine = Machine::new();
    let real = machine.home.path().join("elsewhere");
    fs::create_dir(&real).unwrap();
    fs::write(
        real.join(LOG_FILE),
        usage_line("2026-11-27T10:00:00.000Z", 0.25),
    )
    .unwrap();
    let workspace = machine.sessions().join("workspace-a");
    fs::create_dir_all(&workspace).unwrap();
    std::os::unix::fs::symlink(&real, workspace.join("sess_1")).unwrap();
    assert_eq!(machine.used(), 0.0);
}

#[test]
fn a_scan_cache_that_cannot_be_read_is_built_again_from_the_logs() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    machine.write_log("workspace-a", "sess_1", &line);
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
    fs::write(machine.cache_file(), "{ not a cache").unwrap();
    assert_eq!(machine.used(), 0.25 / POT_LIMIT);
}

/// How many usage entries a heavy user's cache holds: far more than fit
/// below the megabyte a state file was once bound to.
const HEAVY_ENTRIES: usize = 50_000;

#[test]
fn a_scan_cache_of_fifty_thousand_usage_entries_is_read_back_and_not_scanned_again() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    // Spread over a few logs, as a month of sessions would be.
    let per_log = HEAVY_ENTRIES / 5;
    for session in 0..5 {
        machine.write_log(
            "workspace-a",
            &format!("sess_{session}"),
            &line.repeat(per_log),
        );
    }
    let pot = pot_with("limit = { amount = 100000, unit = \"credits\" }");
    let used = HEAVY_ENTRIES as f64 * 0.25 / 100_000.0;
    assert_eq!(month(&machine.read(&pot)).used, used);
    let cache = machine.cache();
    let entries = cache.files.values().map(|file| file.entries.len());
    assert_eq!(entries.sum::<usize>(), HEAVY_ENTRIES);
    assert!(fs::metadata(machine.cache_file()).unwrap().len() > 1024 * 1024);
    // A scan that may read no new byte answers only when the cache told
    // it that every log has been read to its end.
    let again = machine.read_at(&pot, now(), Some(0));
    assert_eq!(again.map(|reading| month(&reading).used), Some(used));
}

#[test]
fn a_scan_that_finds_nothing_new_does_not_write_the_cache_again() {
    let machine = Machine::new();
    let line = usage_line("2026-11-27T10:00:00.000Z", 0.25);
    machine.write_log("workspace-a", "sess_1", &line);
    machine.read(&pot());
    let long_ago = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    set_modified(&machine.cache_file(), long_ago);
    machine.read(&pot());
    let modified = fs::metadata(machine.cache_file())
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(modified, long_ago);
}

#[test]
fn a_sessions_directory_that_cannot_be_listed_is_an_io_error_naming_it() {
    let machine = Machine::new();
    fs::create_dir_all(machine.home.path().join(DEFAULT_HOME)).unwrap();
    // A file where the directory should be: it is there, and has no listing.
    fs::write(machine.sessions(), "").unwrap();
    let ctx = machine.ctx(now(), None);
    let error = Kiro.read_usage(&pot(), &ctx).unwrap_err();
    assert!(matches!(error, Error::Io { path, .. } if path == machine.sessions()));
}
