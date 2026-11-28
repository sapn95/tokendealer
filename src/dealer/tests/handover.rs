//! The hand-over line of the brief.

use super::*;

#[test]
fn no_handover_is_offered_to_a_pot_whose_client_is_not_installed() {
    let lines = brief_lines(&machine(), Some("claude-work"), Vec::new());
    assert_eq!(lines.len(), 3);
}

#[test]
fn no_handover_is_offered_to_a_pot_whose_require_does_not_hold() {
    let pots = POTS.replacen(
        "profiles = [\"work\"]",
        "profiles = [\"work\"]\nrequire = [{ file = \"~/.example/account.json\" }]",
        1,
    );
    let mut machine = Machine::new("", &pots);
    machine.install_clients();
    let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
    assert_eq!(lines.len(), 3);
}

#[test]
fn a_handover_is_offered_to_a_pot_whose_require_holds() {
    let pots = POTS.replacen(
        "profiles = [\"work\"]",
        "profiles = [\"work\"]\nrequire = [{ file = \"~/.example/account.json\" }]",
        1,
    );
    let mut machine = Machine::new("", &pots);
    machine.install_clients();
    fs::write(machine.dir(".example").join("account.json"), "{}").unwrap();
    let lines = brief_lines(&machine, Some("claude-work"), Vec::new());
    assert_eq!(lines.last().map(String::as_str), Some(HANDOVER));
}

#[test]
fn no_handover_is_offered_to_a_pot_that_stands_behind_the_sessions_own() {
    // `kiro-work` takes no tasks, so a task would go to `copilot-work`;
    // the session is on `kiro-work`, which stands first.
    let pots = format!(
        "{}{COPILOT_POTS}",
        POTS.replacen(
            "profiles = [\"work\"]",
            "profiles = [\"work\"]\nexecutor = false",
            1
        )
    );
    let mut machine = Machine::new("", &pots);
    machine.install_clients();
    fs::write(machine.dir(".example").join("account.json"), "{}").unwrap();
    let lines = brief_lines(&machine, Some("kiro-work"), Vec::new());
    assert_eq!(lines.len(), 3);
}
