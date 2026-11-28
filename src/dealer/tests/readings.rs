//! Stored and fresh readings.

use super::*;

#[test]
fn a_young_stored_reading_is_used_without_asking_the_client() {
    let machine = machine();
    let stored = kiro_reading(PROMPT_MAX_AGE_SECS - 1, 0.25);
    machine.store.put_reading(&stored).unwrap();
    machine.client_says("kiro-work", &kiro_reading(0, 0.5));
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&stored));
    assert_eq!(machine.asked("kiro-work"), None);
}

#[test]
fn a_stored_reading_as_old_as_the_limit_is_replaced_by_what_the_client_says() {
    let machine = machine();
    machine
        .store
        .put_reading(&kiro_reading(PROMPT_MAX_AGE_SECS, 0.25))
        .unwrap();
    let fresh = kiro_reading(0, 0.5);
    machine.client_says("kiro-work", &fresh);
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&fresh));
}

#[test]
fn a_stored_reading_from_the_future_is_not_young() {
    let machine = machine();
    machine.store.put_reading(&kiro_reading(-30, 0.25)).unwrap();
    let fresh = kiro_reading(0, 0.5);
    machine.client_says("kiro-work", &fresh);
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&fresh));
}

#[test]
fn what_the_client_says_is_stored() {
    let machine = machine();
    let fresh = kiro_reading(0, 0.5);
    machine.client_says("kiro-work", &fresh);
    read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(machine.store.reading("kiro-work").unwrap(), Some(fresh));
}

/// A status line reading of `claude-work` whose five-hour window has
/// used `used` and resets `resets_in` seconds after [`NOW`].
fn status_reading(used: f64, resets_in: i64) -> Reading {
    reading("claude-work", 0, vec![window("5h", used, resets_in)])
}

#[test]
fn an_idle_sessions_status_line_does_not_overwrite_a_newer_count() {
    let machine = machine();
    let pot = |world: &World| world.config.pot("claude-work").unwrap().clone();
    let busy = status_reading(0.6, 3_600);
    machine.with(|world| keep_status_reading(world, &pot(world), busy.clone()));
    let idle = status_reading(0.4, 3_600);
    let kept = machine.with(|world| keep_status_reading(world, &pot(world), idle));
    assert_eq!(kept, busy);
    assert_eq!(machine.store.reading("claude-work").unwrap(), Some(busy));
}

#[test]
fn a_status_line_of_the_next_window_replaces_the_stored_one() {
    let machine = machine();
    let pot = |world: &World| world.config.pot("claude-work").unwrap().clone();
    let ended = status_reading(0.9, 3_600);
    machine.with(|world| keep_status_reading(world, &pot(world), ended));
    let next = status_reading(0.1, 3_600 + 5 * 3_600);
    machine.with(|world| keep_status_reading(world, &pot(world), next.clone()));
    assert_eq!(machine.store.reading("claude-work").unwrap(), Some(next));
}

#[test]
fn a_reading_is_filed_under_the_pot_it_was_asked_for() {
    let machine = machine();
    let misnamed = Reading {
        pot: "claude-private".to_string(),
        ..kiro_reading(0, 0.5)
    };
    machine.client_says("kiro-work", &misnamed);
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&kiro_reading(0, 0.5)));
    assert_eq!(machine.store.reading("claude-private").unwrap(), None);
}

#[test]
fn where_the_client_says_nothing_the_stored_reading_is_used_whatever_its_age() {
    let machine = machine();
    let old = kiro_reading(30 * 86_400, 0.25);
    machine.store.put_reading(&old).unwrap();
    let found = read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.get("kiro-work"), Some(&old));
    assert!(machine.asked("kiro-work").is_some());
}

#[test]
fn a_pot_whose_usage_cannot_be_read_and_was_never_read_is_left_out_and_the_rest_stays() {
    let machine = machine();
    machine.client_fails("kiro-work");
    let other = reading("claude-work", 0, vec![window("month", 0.5, IN_3D_2H)]);
    machine.client_says("claude-work", &other);
    let found = read(&machine, &["kiro-work", "claude-work"], PROMPT_MAX_AGE_SECS);
    assert_eq!(found.keys().collect::<Vec<_>>(), ["claude-work"]);
}

#[test]
fn the_client_is_allowed_as_many_bytes_as_the_world_says() {
    let mut machine = machine();
    machine.max_bytes = Some(HOOK_MAX_BYTES);
    read(&machine, &["kiro-work"], PROMPT_MAX_AGE_SECS);
    let allowed = format!("{:?}", Some(HOOK_MAX_BYTES));
    assert_eq!(machine.asked("kiro-work"), Some(allowed));
}
