//! The variables that name an account, a session and a directory.

use super::*;

#[test]
fn the_account_variables_are_tokens_hosts_the_directory_and_the_provider() {
    let expected = [
        "COPILOT_GITHUB_TOKEN",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "COPILOT_HOME",
        "GH_HOST",
        "COPILOT_GH_HOST",
        "COPILOT_PROVIDER_BASE_URL",
        "COPILOT_PROVIDER_TYPE",
        "COPILOT_PROVIDER_API_KEY",
        "COPILOT_PROVIDER_API_KEY_COMMAND",
        "COPILOT_PROVIDER_BEARER_TOKEN",
        "COPILOT_PROVIDERS_CONFIG",
        "COPILOT_ALLOW_ALL",
    ];
    assert_eq!(Copilot.account_env(), expected);
}

#[test]
fn a_providers_file_chooses_the_provider_and_is_removed_like_the_provider_variables() {
    assert!(Copilot.account_env().contains(&"COPILOT_PROVIDERS_CONFIG"));
}

#[test]
fn a_task_does_not_inherit_the_permission_to_run_every_tool() {
    assert!(Copilot.account_env().contains(&"COPILOT_ALLOW_ALL"));
}

#[test]
fn a_command_inside_a_session_learns_the_session_from_the_agent_session_variable() {
    assert_eq!(Copilot.session_env(), Some("COPILOT_AGENT_SESSION_ID"));
}

/// An environment in which `COPILOT_HOME` has this value and nothing else
/// is set.
fn copilot_home(value: &'static str) -> impl Fn(&str) -> Option<String> {
    move |name| (name == "COPILOT_HOME").then(|| value.to_string())
}

/// An environment without any variable.
fn nothing_set(_: &str) -> Option<String> {
    None
}

#[test]
fn the_directory_variable_is_copilot_home() {
    assert_eq!(Copilot.dir_env(), Some("COPILOT_HOME"));
}

#[test]
fn a_session_without_the_variable_draws_from_the_pot_in_the_default_directory() {
    assert!(Copilot.owns_session(&pot(""), &nothing_set, home()));
    let elsewhere = pot("home = \"~/.copilot-work\"");
    assert!(!Copilot.owns_session(&elsewhere, &nothing_set, home()));
}

#[test]
fn a_session_draws_from_the_pot_whose_directory_the_variable_names() {
    let env = copilot_home("/home/example-user/.copilot-work");
    assert!(Copilot.owns_session(&pot("home = \"~/.copilot-work\""), &env, home()));
    assert!(!Copilot.owns_session(&pot(""), &env, home()));
}

#[test]
fn the_two_directories_are_compared_in_normalized_form() {
    let env = copilot_home("/home/example-user/./.copilot-work/");
    assert!(Copilot.owns_session(&pot("home = \"~/.copilot-work\""), &env, home()));
}

#[test]
fn an_empty_variable_counts_as_unset() {
    assert!(Copilot.owns_session(&pot(""), &copilot_home(""), home()));
}

#[test]
fn on_windows_two_directories_are_the_same_whatever_their_case() {
    let (one, other) = (
        Path::new("C:\\Users\\Example\\.copilot"),
        Path::new("c:/users/example/.COPILOT"),
    );
    assert!(same_dir(one, other, true));
}

#[test]
fn off_windows_case_tells_two_directories_apart() {
    let (one, other) = (
        Path::new("/home/example-user/.copilot"),
        Path::new("/home/example-user/.Copilot"),
    );
    assert!(!same_dir(one, other, false));
    assert!(same_dir(one, one, false));
}
