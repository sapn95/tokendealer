//! The line of the brief that offers the offload.

use super::*;

/// The pots and an `[offload]` table that lets work offload to the private
/// Claude Code pot, with these lines added to the table. A table whose
/// lines set `enabled` themselves is not turned on here.
fn offload_pots(extra: &str) -> String {
    let on = if extra.contains("enabled") {
        ""
    } else {
        "enabled = true\n"
    };
    format!("{POTS}\n[offload]\n{on}pot = \"claude-private\"\n{extra}\n")
}

/// A machine whose private pot has `used` of its one window gone, read
/// `age` seconds ago.
fn offloading(settings: &str, extra: &str, used: f64, age: i64) -> Machine {
    let machine = Machine::new(settings, &offload_pots(extra));
    let windows = vec![window("5h", used, 3_600)];
    machine
        .store
        .put_reading(&reading("claude-private", age, windows))
        .unwrap();
    machine
}

/// The offload line of the brief, if any, for a work session on `own`.
fn offload_line(machine: &Machine, own: Option<&str>) -> Option<String> {
    brief_lines(machine, own, Vec::new())
        .into_iter()
        .find(|line| line.contains("--offload"))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_work_session_is_offered_the_offload_with_what_the_pot_has_left() {
    let line = offload_line(&offloading("", "", 0.3, 60), Some("kiro-work")).unwrap();
    assert!(line.contains("claude-private"), "{line}");
    assert!(line.contains("70"), "{line}");
    assert!(
        line.contains("tokendealer run --offload --data-free"),
        "{line}"
    );
}

#[test]
fn no_offload_is_offered_while_the_table_is_off() {
    let machine = offloading("", "enabled = false", 0.3, 60);
    assert_eq!(offload_line(&machine, Some("kiro-work")), None);
}

#[test]
fn no_offload_is_offered_where_the_settings_turn_it_off() {
    let machine = offloading("offload = false", "", 0.3, 60);
    assert_eq!(offload_line(&machine, Some("kiro-work")), None);
}

#[test]
fn no_offload_is_offered_to_a_session_on_the_offloads_own_pot() {
    let machine = offloading("", "", 0.3, 60);
    assert_eq!(offload_line(&machine, Some("claude-private")), None);
}

#[test]
fn no_offload_is_offered_below_the_floor() {
    let machine = offloading("", "", 0.9, 60);
    assert_eq!(offload_line(&machine, Some("kiro-work")), None);
}

#[test]
fn no_offload_is_offered_without_a_reading() {
    let machine = Machine::new("", &offload_pots(""));
    assert_eq!(offload_line(&machine, Some("kiro-work")), None);
}

#[test]
fn no_offload_is_offered_once_the_runs_of_the_day_are_used() {
    let machine = offloading("", "max_runs_per_day = 1", 0.3, 60);
    let start = crate::offload::log::Entry::new("start", NOW - 10);
    crate::offload::log::write(&machine.store, &start).unwrap();
    assert_eq!(offload_line(&machine, Some("kiro-work")), None);
}
