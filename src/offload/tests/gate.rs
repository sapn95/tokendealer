//! The gates of a request, the limits from the log and the quota.

use std::path::PathBuf;

use super::super::OffloadRequest;
use super::super::gate::{check_limits, check_quota, check_request, percent};
use super::super::log::{Counts, LOCKOUT};
use crate::clients::RunMode;
use crate::config::{Config, Offload, Pot};
use crate::quota::{Reading, Window};

/// A request that passes every gate of [`check_request`].
fn request() -> OffloadRequest {
    OffloadRequest {
        pot: None,
        profile: None,
        mode: RunMode::Write,
        task: "a task".to_string(),
        cwd: PathBuf::from("/"),
        timeout_secs: None,
        model: None,
        data_free: true,
        keep: false,
    }
}

/// The gate `request` is refused at, if any.
fn gate(
    offload: &Offload,
    request: &OffloadRequest,
    max: RunMode,
    allows: bool,
) -> Option<&'static str> {
    check_request(offload, request, max, allows)
        .err()
        .map(|(gate, _)| gate)
}

#[test]
fn a_plain_request_passes() {
    assert_eq!(
        gate(&Offload::default(), &request(), RunMode::Write, true),
        None
    );
    let named = OffloadRequest {
        pot: Some("claude-max".to_string()),
        model: Some("example-model".to_string()),
        mode: RunMode::Read,
        ..request()
    };
    assert_eq!(gate(&Offload::default(), &named, RunMode::Read, true), None);
}

#[test]
fn each_part_of_a_request_has_its_gate() {
    let offload = Offload::default();
    let cases = [
        (
            OffloadRequest {
                data_free: false,
                ..request()
            },
            "data_free",
        ),
        (
            OffloadRequest {
                profile: Some("work".to_string()),
                ..request()
            },
            "profile",
        ),
        (
            OffloadRequest {
                pot: Some("other".to_string()),
                ..request()
            },
            "pot",
        ),
        (
            OffloadRequest {
                mode: RunMode::Full,
                ..request()
            },
            "mode",
        ),
        (
            OffloadRequest {
                model: Some("--tools".to_string()),
                ..request()
            },
            "model",
        ),
    ];
    for (asked, expected) in cases {
        assert_eq!(gate(&offload, &asked, RunMode::Full, true), Some(expected));
    }
    assert_eq!(
        gate(&offload, &request(), RunMode::Write, false),
        Some("project")
    );
}

#[test]
fn the_mode_is_bounded_by_the_table_and_the_project() {
    let read_only = Offload {
        max_mode: RunMode::Read,
        ..Offload::default()
    };
    assert_eq!(
        gate(&read_only, &request(), RunMode::Full, true),
        Some("mode")
    );
    assert_eq!(
        gate(&Offload::default(), &request(), RunMode::Read, true),
        Some("mode")
    );
    let (_, message) = check_request(&read_only, &request(), RunMode::Full, true).unwrap_err();
    assert!(
        message.contains("write") && message.contains("read"),
        "{message}"
    );
}

#[test]
fn the_limits_are_the_lockout_the_runs_and_the_cost() {
    let offload = Offload::default();
    let fine = Counts::default();
    assert!(check_limits(&offload, &fine).is_ok());
    let cases = [
        (
            Counts {
                refusals_last_hour: 3,
                ..Counts::default()
            },
            LOCKOUT,
        ),
        (
            Counts {
                runs_today: 6,
                ..Counts::default()
            },
            "daily_runs",
        ),
        (
            Counts {
                cost_today: 5.0,
                ..Counts::default()
            },
            "daily_cost",
        ),
    ];
    for (counts, expected) in cases {
        assert_eq!(check_limits(&offload, &counts).unwrap_err().0, expected);
    }
    let almost = Counts {
        refusals_last_hour: 2,
        runs_today: 5,
        cost_today: 4.99,
        ..Counts::default()
    };
    assert!(check_limits(&offload, &almost).is_ok());
}

/// The private pot of the tests.
fn pot() -> Pot {
    let text = "version = 1\n[[profile]]\nname = \"private\"\n\
                [[pot]]\nid = \"claude-max\"\nclient = \"claude-code\"\nprofiles = [\"private\"]\n";
    Config::parse(text).unwrap().pots.remove(0)
}

/// The time of the tests.
const NOW: i64 = 1_800_000_000;

/// A reading taken `age` seconds ago, with windows of `used` shares, each
/// resetting at `reset`.
fn reading(age: i64, used: &[f64], reset: Option<i64>) -> Reading {
    Reading {
        pot: "claude-max".to_string(),
        observed_at: NOW - age,
        source: "statusline".to_string(),
        estimate: false,
        windows: used
            .iter()
            .map(|used| Window {
                name: "5h".to_string(),
                used: *used,
                resets_at: reset,
                length_secs: None,
                detail: None,
            })
            .collect(),
        note: None,
    }
}

/// What the quota check says.
fn quota(reading: Option<&Reading>, last_end: Option<i64>) -> Result<u8, String> {
    check_quota(&Offload::default(), &pot(), reading, last_end, NOW).map_err(|(_, why)| why)
}

#[test]
fn a_fresh_reading_above_the_floor_passes_with_the_least_left() {
    let fresh = reading(60, &[0.1, 0.7], Some(NOW + 3600));
    assert_eq!(quota(Some(&fresh), None), Ok(30));
    assert_eq!(quota(Some(&fresh), Some(NOW - 120)), Ok(30));
}

#[test]
fn no_reading_a_low_window_or_an_old_reading_is_refused() {
    assert!(quota(None, None).unwrap_err().contains("no reading"));
    assert!(
        quota(Some(&reading(60, &[], None)), None)
            .unwrap_err()
            .contains("no reading")
    );
    let low = reading(60, &[0.1, 0.76], Some(NOW + 3600));
    assert!(
        quota(Some(&low), None)
            .unwrap_err()
            .contains("less than 25%")
    );
    let nan = reading(60, &[f64::NAN], Some(NOW + 3600));
    assert!(quota(Some(&nan), None).is_err());
    let old = reading(12 * 3600 + 1, &[0.1], Some(NOW + 3600));
    assert!(
        quota(Some(&old), None)
            .unwrap_err()
            .contains("older than 12 hours")
    );
}

#[test]
fn a_reading_from_before_the_last_run_is_refused() {
    let fresh = reading(60, &[0.1], Some(NOW + 3600));
    let why = quota(Some(&fresh), Some(NOW - 60)).unwrap_err();
    assert!(why.contains("not newer than the last run"), "{why}");
    let relaxed = Offload {
        refresh_between_runs: false,
        ..Offload::default()
    };
    assert!(check_quota(&relaxed, &pot(), Some(&fresh), Some(NOW), NOW).is_ok());
}

#[test]
fn windows_that_all_reset_waive_the_age_checks() {
    let reset = reading(30 * 3600, &[0.99], Some(NOW - 1));
    assert_eq!(quota(Some(&reset), Some(NOW - 10)), Ok(100));
}

#[test]
fn a_reset_before_the_last_run_does_not_waive_a_fresh_reading() {
    // The window reset an hour ago, the last run was ten minutes ago, and the
    // reading is from before that run: the run's use is not in it.
    let stale = reading(30 * 60, &[0.1], Some(NOW - 3600));
    let refused = quota(Some(&stale), Some(NOW - 600)).unwrap_err();
    assert!(refused.contains("not newer than the last run"), "{refused}");
}

#[test]
fn a_reset_after_the_last_run_waives_a_fresh_reading() {
    let reset = reading(30 * 60, &[0.1], Some(NOW - 60));
    assert!(quota(Some(&reset), Some(NOW - 600)).is_ok());
}

#[test]
fn percent_is_the_whole_number_below() {
    assert_eq!(percent(30.0), 30);
    assert_eq!(percent(29.99), 29);
    assert_eq!(percent(-1.0), 0);
    assert_eq!(percent(f64::NAN), 0);
    assert_eq!(percent(250.0), 100);
}
