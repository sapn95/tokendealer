//! Removing records nobody touched.

use super::*;

/// Write a session record of `client` under `id` whose file was last
/// touched `age_secs` ago, the way time passing would leave it.
fn aged_record(machine: &Machine, client: ClientKind, id: &str, age_secs: i64) {
    machine
        .store
        .update_session(client, id, |record| record.last_seen = NOW)
        .unwrap();
    let file = machine.dirs.state_dir.join(store::session_key(client, id));
    let age = std::time::Duration::from_secs(u64::try_from(age_secs).unwrap());
    let handle = fs::File::options().write(true).open(file).unwrap();
    handle
        .set_modified(std::time::SystemTime::now() - age)
        .unwrap();
}

/// The seconds after which a session record is removed.
const TTL_SECS: i64 = store::SESSION_TTL_DAYS * 86_400;

#[test]
fn a_session_start_removes_the_records_of_its_client_nobody_touched_within_the_ttl() {
    let machine = machine_with("brief = false");
    aged_record(&machine, ClientKind::Kiro, "example-old", TTL_SECS + 60);
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert!(!has_record(&machine, ClientKind::Kiro, "example-old"));
}

#[test]
fn a_session_start_keeps_the_old_record_of_its_own_session() {
    // A resumed session: its pin is in a record nobody touched for longer
    // than the time to live, and nothing writes to it before the sweep.
    let machine = machine_with("brief = false");
    aged_record(&machine, ClientKind::Kiro, SESSION, TTL_SECS + 60);
    machine
        .store
        .update_session(ClientKind::Kiro, SESSION, |record| {
            record.pinned_profile = Some("work".to_string());
        })
        .unwrap();
    let file = machine
        .dirs
        .state_dir
        .join(store::session_key(ClientKind::Kiro, SESSION));
    let age = std::time::Duration::from_secs(u64::try_from(TTL_SECS + 60).unwrap());
    let handle = fs::File::options().write(true).open(file).unwrap();
    handle
        .set_modified(std::time::SystemTime::now() - age)
        .unwrap();
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    let record = machine
        .store
        .session(ClientKind::Kiro, SESSION)
        .unwrap()
        .expect("the record of the starting session was swept");
    assert_eq!(record.pinned_profile.as_deref(), Some("work"));
}

#[test]
fn a_session_start_keeps_the_records_touched_within_the_ttl() {
    let machine = machine_with("brief = false");
    aged_record(&machine, ClientKind::Kiro, "example-young", TTL_SECS - 60);
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert!(has_record(&machine, ClientKind::Kiro, "example-young"));
}

#[test]
fn a_session_start_leaves_the_records_of_other_clients_alone() {
    let machine = machine_with("brief = false");
    aged_record(
        &machine,
        ClientKind::ClaudeCode,
        "example-old",
        TTL_SECS + 60,
    );
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert!(has_record(&machine, ClientKind::ClaudeCode, "example-old"));
}

#[test]
fn only_a_session_start_removes_old_records() {
    let machine = machine_with("brief = false");
    aged_record(&machine, ClientKind::Kiro, "example-old", TTL_SECS + 60);
    kiro_prompt(&machine);
    assert!(has_record(&machine, ClientKind::Kiro, "example-old"));
}

#[test]
fn a_session_start_removes_a_temporary_file_a_killed_writer_left_behind() {
    let machine = machine_with("brief = false");
    aged_record(&machine, ClientKind::Kiro, "example-young", 60);
    let dir = machine
        .dirs
        .state_dir
        .join(store::sessions_dir(ClientKind::Kiro));
    let left = dir.join("example-young.json.1.0.1.tmp");
    fs::write(&left, "{").unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3_600);
    let handle = fs::File::options().write(true).open(&left).unwrap();
    handle.set_modified(long_ago).unwrap();
    let repo = machine.dir("work/repo");
    answer(
        &machine,
        &event(ClientKind::Kiro, EventKind::SessionStart, &repo),
    );
    assert!(!left.exists());
}

#[test]
fn records_that_cannot_be_removed_do_not_change_the_answer_of_a_session_start() {
    let machine = machine();
    // A file where the records of the client belong: nothing can be
    // listed there.
    let sessions = machine.dirs.state_dir.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    fs::write(sessions.join("kiro"), "not a directory").unwrap();
    let repo = machine.dir("work/repo");
    let start = without_id(event(ClientKind::Kiro, EventKind::SessionStart, &repo));
    assert_eq!(answer(&machine, &start), says(KIRO_BRIEF));
}
