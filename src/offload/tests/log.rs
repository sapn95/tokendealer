//! The log of offloads and what is counted from it.

use super::super::log::{Entry, LOCKOUT, OFFLOAD_LOG, counts, entries, write};
use crate::error::Error;
use crate::store::Store;
use crate::time::format_rfc3339;

/// Noon of a day, so that an hour back stays on that day.
const NOON: i64 = 1_798_200_000 - 1_798_200_000 % 86_400 + 43_200;

/// An entry of `event` at `at`.
fn at(event: &str, at: i64) -> Entry {
    Entry::new(event, at)
}

#[test]
fn refusals_of_the_last_hour_are_counted_and_lockouts_are_not() {
    let mut lockout = at("refused", NOON - 10);
    lockout.rule = Some(LOCKOUT.to_string());
    let list = [
        at("refused", NOON - 3601),
        at("refused", NOON - 3599),
        at("refused", NOON - 1),
        lockout,
    ];
    assert_eq!(counts(&list, NOON).refusals_last_hour, 2);
}

#[test]
fn runs_and_cost_are_counted_from_midnight() {
    let midnight = NOON - 43_200;
    let mut yesterday = at("end", midnight - 1);
    yesterday.cost_usd = Some(9.0);
    let mut today = at("end", midnight);
    today.cost_usd = Some(0.5);
    let mut nan = at("end", midnight + 5);
    nan.cost_usd = Some(f64::NAN);
    let list = [
        at("start", midnight - 1),
        at("start", midnight),
        at("start", NOON - 5),
        yesterday,
        today,
        nan,
        Entry {
            ts: "not a time".to_string(),
            ..at("start", NOON)
        },
    ];
    let counted = counts(&list, NOON);
    assert_eq!(counted.runs_today, 2);
    assert!((counted.cost_today - 0.5).abs() < 1e-9);
    assert_eq!(counted.last_end, Some(midnight + 5));
    assert_eq!(counted.last_start, Some(NOON - 5));
}

#[test]
fn an_empty_log_counts_nothing() {
    let counted = counts(&[], NOON);
    assert_eq!(counted.runs_today, 0);
    assert_eq!(counted.last_end, None);
}

#[test]
fn entries_are_written_and_read_back_with_the_rotated_file_first() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let older = format!(
        "{}\nnot json\n",
        serde_json::to_string(&at("start", NOON - 9)).unwrap()
    );
    std::fs::write(dir.path().join(format!("{OFFLOAD_LOG}.1")), older).unwrap();
    let mut entry = at("refused", NOON);
    entry.rule = Some("marker (1 hit)".to_string());
    entry.task_bytes = Some(12);
    write(&store, &entry).unwrap();
    let read = entries(&store).unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!(read[0].ts, format_rfc3339(NOON - 9));
    assert_eq!(read[1], entry);
    let line = std::fs::read_to_string(dir.path().join(OFFLOAD_LOG)).unwrap();
    assert!(
        !line.contains("\"id\""),
        "absent fields are left out: {line}"
    );
}

#[test]
fn a_log_that_cannot_be_written_is_a_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state");
    std::fs::write(&file, "a file where the directory should be").unwrap();
    let store = Store::open(&file).unwrap();
    let result = write(&store, &at("start", NOON));
    assert!(matches!(result, Err(Error::Policy(_))), "{result:?}");
    // Below a file there is no log, and on Unix none can be told to be
    // empty. Windows reports such a path as not found.
    if cfg!(unix) {
        assert!(matches!(entries(&store), Err(Error::Policy(_))));
    }
}

#[test]
fn a_missing_log_is_an_empty_history() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    assert!(entries(&store).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn a_log_that_is_there_and_cannot_be_read_is_an_error() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let file = dir.path().join(OFFLOAD_LOG);
    std::fs::write(&file, "").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&file).is_ok() {
        // A user who may read every file, such as root, cannot test this.
        return;
    }
    assert!(matches!(entries(&store), Err(Error::Policy(_))));
}

#[test]
fn the_last_run_is_the_later_of_its_start_and_its_end() {
    let unended = counts(&[at("start", NOON - 100), at("end", NOON - 200)], NOON);
    assert_eq!(unended.last_run(), Some(NOON - 100));
    let ended = counts(&[at("start", NOON - 300), at("end", NOON - 200)], NOON);
    assert_eq!(ended.last_run(), Some(NOON - 200));
}
