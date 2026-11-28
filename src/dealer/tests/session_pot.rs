//! Which pot a session draws from, and which session is calling.

use super::*;

#[test]
fn a_client_without_pots_has_no_pots() {
    assert_eq!(pot_name(&machine(), ClientKind::Copilot), "no pots");
}

#[test]
fn a_session_draws_from_the_pot_whose_when_env_holds() {
    let mut machine = machine();
    machine.set(BACKEND, "1");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-work");
}

#[test]
fn an_empty_when_env_value_holds_while_the_variable_is_unset() {
    assert_eq!(
        pot_name(&machine(), ClientKind::ClaudeCode),
        "claude-private"
    );
}

#[test]
fn an_empty_when_env_value_holds_while_the_variable_is_empty() {
    let mut machine = machine();
    machine.set(BACKEND, "");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-private");
}

#[test]
fn a_session_that_fits_no_pot_of_its_client_is_unidentified() {
    let mut machine = machine();
    machine.set(BACKEND, "2");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "unidentified");
}

#[test]
fn a_pot_the_adapter_does_not_own_the_session_of_does_not_qualify() {
    let mut machine = machine();
    // Both pots of the client live in its default directory.
    machine.set(CLAUDE_DIR_ENV, "/opt/example/another-claude");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "unidentified");
}

#[test]
fn the_adapter_tells_two_pots_apart_that_have_no_when_env() {
    let pots = r#"
[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
home = "~/.example-claude-work"
"#;
    let mut machine = Machine::new("", pots);
    let work_dir = machine.dirs.home.join(".example-claude-work");
    machine.set(CLAUDE_DIR_ENV, &work_dir.to_string_lossy());
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-work");
}

#[test]
fn among_fitting_pots_the_one_with_the_most_when_env_entries_wins() {
    let pots = r#"
[[pot]]
id = "claude-any-region"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_BACKEND = "1" }

[[pot]]
id = "claude-one-region"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_BACKEND = "1", EXAMPLE_REGION = "example-region" }
"#;
    let mut machine = Machine::new("", pots);
    machine.set(BACKEND, "1");
    machine.set("EXAMPLE_REGION", "example-region");
    assert_eq!(
        pot_name(&machine, ClientKind::ClaudeCode),
        "claude-one-region"
    );
}

#[test]
fn among_equally_fitting_pots_the_one_written_first_wins() {
    let pots = r#"
[[pot]]
id = "claude-first"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_REGION = "example-region" }

[[pot]]
id = "claude-second"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_BACKEND = "1" }
"#;
    let mut machine = Machine::new("", pots);
    machine.set(BACKEND, "1");
    machine.set("EXAMPLE_REGION", "example-region");
    assert_eq!(pot_name(&machine, ClientKind::ClaudeCode), "claude-first");
}

#[test]
fn a_plain_when_env_value_must_be_equal() {
    let home = Path::new(HOME);
    assert!(env_holds("Example", "Example", home, false));
    assert!(!env_holds("Example", "Example-2", home, false));
}

#[test]
fn a_plain_when_env_value_keeps_its_case_on_windows_too() {
    assert!(!env_holds("Example", "example", Path::new(HOME), true));
}

#[test]
fn a_when_env_value_that_starts_with_a_tilde_is_a_directory_below_home() {
    let actual = format!("{HOME}/.example-work");
    assert!(env_holds(
        "~/.example-work",
        &actual,
        Path::new(HOME),
        false
    ));
}

#[test]
fn a_when_env_directory_is_compared_in_normalized_form() {
    let home = Path::new(HOME);
    assert!(env_holds("/opt/example/", "/opt/./example", home, false));
}

#[test]
fn a_tilde_in_the_variable_itself_is_not_the_home_directory() {
    // Only our own file gives `~` a meaning; a client would look for a
    // directory of that name.
    assert!(!env_holds(
        "~/.example-work",
        "~/.example-work",
        Path::new(HOME),
        false
    ));
}

#[test]
fn a_drive_path_in_when_env_is_a_directory_on_windows_only() {
    let home = Path::new(HOME);
    let (expected, actual) = ("C:\\Example\\Dir", "C:/Example/Dir/");
    assert!(env_holds(expected, actual, home, true));
    assert!(!env_holds(expected, actual, home, false));
}

#[test]
fn a_when_env_directory_ignores_case_on_windows_only() {
    let home = Path::new(HOME);
    assert!(env_holds("/opt/Example", "/opt/example", home, true));
    assert!(!env_holds("/opt/Example", "/opt/example", home, false));
}

#[test]
fn without_a_session_variable_there_is_no_calling_session() {
    assert_eq!(machine().with(calling_session), None);
}

#[test]
fn a_set_session_variable_names_the_calling_session() {
    let mut machine = machine();
    machine.set(KIRO_SESSION_ENV, SESSION);
    let expected = Some((ClientKind::Kiro, SESSION.to_string()));
    assert_eq!(machine.with(calling_session), expected);
}

#[test]
fn of_two_calling_sessions_the_first_client_in_the_fixed_order_wins() {
    let mut machine = machine();
    machine.set(KIRO_SESSION_ENV, "example-kiro-session");
    machine.set(CLAUDE_SESSION_ENV, "example-claude-session");
    let expected = Some((ClientKind::ClaudeCode, "example-claude-session".to_string()));
    assert_eq!(machine.with(calling_session), expected);
}

#[test]
fn an_empty_session_variable_is_no_calling_session() {
    let mut machine = machine();
    machine.set(CLAUDE_SESSION_ENV, "");
    machine.set(KIRO_SESSION_ENV, SESSION);
    let expected = Some((ClientKind::Kiro, SESSION.to_string()));
    assert_eq!(machine.with(calling_session), expected);
}
