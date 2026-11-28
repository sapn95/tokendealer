//! The status line: its segment, its chained command and its fault handling.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use super::support::{NOW, Rig, reading};
use crate::cli::HOOK_DEADLINE_MS;
use crate::cli::output::Output;
use crate::cli::statusline::{
    CHAIN_RESERVE_MS, CHAIN_TIMEOUT_MS, answer, chain_limit, joined, status_segment,
};
use crate::clients::claude;

#[test]
fn a_chained_command_can_get_all_of_the_time_it_is_said_to_have() {
    assert_eq!(
        chain_limit(Duration::ZERO, HOOK_DEADLINE_MS),
        Duration::from_millis(CHAIN_TIMEOUT_MS)
    );
}

#[test]
fn a_longer_deadline_gives_a_chained_command_longer_and_keeps_the_reserve() {
    let limit = chain_limit(Duration::ZERO, 10_000);
    assert_eq!(limit, Duration::from_millis(10_000 - CHAIN_RESERVE_MS));
}

#[test]
fn the_time_of_a_chained_command_ends_a_reserve_before_the_deadline() {
    assert_eq!(CHAIN_TIMEOUT_MS + CHAIN_RESERVE_MS, HOOK_DEADLINE_MS);
}

#[test]
fn a_chained_command_gets_what_the_deadline_leaves_after_the_reserve() {
    let usable = HOOK_DEADLINE_MS - CHAIN_RESERVE_MS;
    for elapsed in [0, 1, 250, usable - 1] {
        let expected = usable - elapsed;
        assert_eq!(
            chain_limit(Duration::from_millis(elapsed), HOOK_DEADLINE_MS),
            Duration::from_millis(expected),
            "{elapsed}"
        );
    }
}

#[test]
fn a_chained_command_gets_no_time_once_the_reserve_is_reached() {
    let usable = HOOK_DEADLINE_MS - CHAIN_RESERVE_MS;
    for elapsed in [usable, usable + 1, HOOK_DEADLINE_MS * 10] {
        assert_eq!(
            chain_limit(Duration::from_millis(elapsed), HOOK_DEADLINE_MS),
            Duration::ZERO
        );
    }
}

#[test]
fn our_segment_is_joined_onto_the_last_line_of_the_chained_output() {
    assert_eq!(
        joined(Some("first\nsecond\n"), Some("private")),
        "first\nsecond | private\n"
    );
}

#[test]
fn a_status_line_of_one_part_is_that_part() {
    assert_eq!(joined(Some("chained\n\n"), None), "chained\n");
    assert_eq!(joined(None, Some("private")), "private\n");
    assert_eq!(joined(Some("  \n"), Some("private")), "private\n");
}

#[test]
fn a_status_line_of_no_part_is_nothing_at_all() {
    assert_eq!(joined(None, None), "");
    assert_eq!(joined(Some("\n"), None), "");
}

/// The JSON of a status line for a session in `cwd`, when it names one,
/// whose five-hour window is `used_percent` used.
fn status_payload(cwd: Option<&Path>, used_percent: u32) -> String {
    json!({
        "session_id": "example-session-1",
        "cwd": cwd.map(Path::to_string_lossy),
        "rate_limits": { "five_hour": { "used_percentage": used_percent } },
    })
    .to_string()
}

#[test]
fn the_status_line_stores_the_reading_under_the_pot_of_the_session() {
    let rig = Rig::configured();
    let cwd = rig.dir("src/example");
    let payload = status_payload(Some(&cwd), 25);
    let stored = rig.world(&cwd, |world| {
        status_segment(world, &cwd, &payload);
        world.store.reading("claude-private").unwrap().unwrap()
    });
    assert_eq!((stored.observed_at, stored.windows[0].used), (NOW, 0.25));
    assert_eq!(stored.source, claude::SOURCE);
}

#[test]
fn a_status_line_that_names_no_directory_is_judged_where_it_was_started() {
    let rig = Rig::configured();
    let cwd = rig.dir("src/example");
    let payload = status_payload(None, 25);
    let segment = rig.world(&cwd, |world| status_segment(world, &cwd, &payload));
    assert_eq!(segment, "private | claude-private 5h 75% left");
}

#[test]
fn the_status_line_ranks_on_stored_readings_and_asks_no_client() {
    let rig = Rig::configured();
    let cwd = rig.dir("work/example");
    // A log the Kiro adapter would count if it were asked.
    let log = rig
        .dir(".kiro/sessions/workspace-a/sess_1")
        .join("messages.jsonl");
    fs::write(log, "").unwrap();
    let payload = status_payload(Some(&cwd), 25);
    let segment = rig.world(&cwd, |world| {
        world.store.put_reading(&reading("kiro-work", 0.5)).unwrap();
        status_segment(world, &cwd, &payload)
    });
    let expected = "!! work on claude-private | claude-private 5h 75% left | next kiro-work 50%";
    assert_eq!(segment, expected);
    assert!(!rig.dir.path().join("state/kiro").exists());
}

/// What the status line prints for a session in `below_home` on a
/// machine whose state cannot be read: a file stands where the state
/// directory should be, so nothing below it can be read or written.
fn status_line_without_state(below_home: &str) -> Output {
    let rig = Rig::configured();
    fs::write(rig.dir.path().join("state"), "").unwrap();
    let cwd = rig.dir(below_home);
    rig.scene(&cwd, |scene| {
        answer(scene, None, &status_payload(Some(&cwd), 25), Instant::now())
    })
}

#[test]
fn a_state_directory_that_cannot_be_used_shows_as_no_profile_where_no_rule_answers() {
    let output = status_line_without_state("elsewhere");
    assert_eq!(output, Output::text("?\n".to_string()));
}

#[test]
fn the_status_line_shows_the_profile_a_rule_gives_while_the_state_cannot_be_read() {
    let output = status_line_without_state("src/example");
    assert_eq!(output, Output::text("private\n".to_string()));
}

#[test]
fn the_status_line_warns_of_a_mismatch_by_a_rule_while_the_state_cannot_be_read() {
    let output = status_line_without_state("work/example");
    let expected = "!! work on claude-private | next kiro-work\n";
    assert_eq!(output, Output::text(expected.to_string()));
}
