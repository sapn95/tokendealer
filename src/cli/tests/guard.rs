//! The deadline of the guarded commands and the watchdog that keeps it.

use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::support::args;
use crate::cli::guard::{AtDeadline, HOOK_DEADLINE_MS, at_deadline, deadline_from, is_guarded};

#[test]
fn the_first_argument_alone_decides_whether_a_command_is_guarded() {
    assert!(is_guarded(&args(&["tokendealer", "hook"])));
    assert!(is_guarded(&args(&[
        "tokendealer",
        "statusline",
        "--example"
    ])));
    assert!(!is_guarded(&args(&["tokendealer", "status", "hook"])));
    assert!(!is_guarded(&args(&["tokendealer", "--help", "hook"])));
    assert!(!is_guarded(&args(&["tokendealer"])));
}

#[test]
fn without_the_test_variable_the_deadline_is_the_promised_one() {
    assert_eq!(deadline_from(None), HOOK_DEADLINE_MS);
    for no_number in ["", "soon", "-1"] {
        assert_eq!(deadline_from(Some(no_number)), HOOK_DEADLINE_MS);
    }
}

#[test]
fn the_test_variable_can_only_lengthen_the_deadline_and_only_in_a_debug_build() {
    assert_eq!(deadline_from(Some("10")), HOOK_DEADLINE_MS);
    let expected = if cfg!(debug_assertions) {
        30_000
    } else {
        HOOK_DEADLINE_MS
    };
    assert_eq!(deadline_from(Some("30000")), expected);
}

#[test]
fn at_the_deadline_the_watchdog_waits_for_an_answer_that_is_being_written() {
    let emitted = Mutex::new(false);
    let writing = Duration::from_millis(300);
    let (taken, waited) = (mpsc::channel(), Instant::now());
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut guard = emitted.lock().unwrap();
            taken.0.send(()).unwrap();
            thread::sleep(writing);
            *guard = true;
        });
        taken.1.recv().unwrap();
        let found = at_deadline(&emitted, Duration::from_secs(30));
        assert!(matches!(found, AtDeadline::Written), "{found:?}");
    });
    assert!(waited.elapsed() >= writing);
}

#[test]
fn at_the_deadline_the_watchdog_keeps_an_answer_from_being_started() {
    let emitted = Mutex::new(false);
    let found = at_deadline(&emitted, Duration::from_secs(30));
    assert!(matches!(found, AtDeadline::Unwritten(_)), "{found:?}");
    assert!(emitted.try_lock().is_err());
}

#[test]
fn at_the_deadline_the_watchdog_waits_no_longer_than_its_patience() {
    let emitted = Mutex::new(false);
    let _writing = emitted.lock().unwrap();
    let found = at_deadline(&emitted, Duration::from_millis(50));
    assert!(matches!(found, AtDeadline::Stuck), "{found:?}");
}
