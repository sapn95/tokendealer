//! The variables that name an account, a session and a directory.

use super::*;

// account_env, session_env, owns_session

#[test]
fn the_account_variables_are_the_ones_that_choose_an_account_or_a_backend() {
    let documented = "ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN ANTHROPIC_BASE_URL \
            CLAUDE_CODE_OAUTH_TOKEN CLAUDE_CODE_USE_BEDROCK CLAUDE_CODE_USE_VERTEX \
            CLAUDE_CODE_USE_FOUNDRY CLAUDE_CONFIG_DIR";
    assert_eq!(Claude.account_env(), words(documented));
}

#[test]
fn a_command_inside_a_session_learns_the_session_from_its_variable() {
    assert_eq!(Claude.session_env(), Some("CLAUDE_CODE_SESSION_ID"));
}

#[test]
fn a_session_hands_its_identity_and_its_control_channel_on_in_further_variables() {
    let seen = "CLAUDE_CODE_BRIDGE_SESSION_ID CLAUDE_CODE_CHILD_SESSION \
            CLAUDE_CODE_CHILD_NOTES_DIR CLAUDE_CODE_MESSAGING_SOCKET \
            CLAUDE_CODE_MESSAGING_TOKEN CLAUDE_CODE_ENTRYPOINT CLAUDE_PID";
    assert_eq!(Claude.session_extras(), words(seen));
}

#[test]
fn a_setting_the_user_chose_is_cleared_by_no_list_of_the_adapter() {
    let settings = [
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
        "CLAUDE_CODE_SUBAGENT_MODEL",
        "CLAUDE_EFFORT",
    ];
    let cleared = [Claude.account_env(), Claude.session_extras()].concat();
    for name in settings {
        assert!(!cleared.contains(&name), "{name}");
    }
}

#[test]
fn the_variable_that_names_the_session_is_not_listed_a_second_time() {
    let named = Claude.session_env().unwrap();
    assert!(!Claude.session_extras().contains(&named));
}

#[test]
fn a_pot_without_a_home_owns_a_session_in_the_default_directory() {
    let env = env_with(None);
    assert!(Claude.owns_session(&pot(""), &env, Path::new(HOME)));
}

#[test]
fn a_pot_with_a_home_owns_the_session_whose_variable_names_that_home() {
    let env = env_with(Some("/home/example-user/.claude-work"));
    let pot = pot("home = \"~/.claude-work\"");
    assert!(Claude.owns_session(&pot, &env, Path::new(HOME)));
}

#[test]
fn a_pot_with_a_home_does_not_own_a_session_in_the_default_directory() {
    let env = env_with(None);
    let pot = pot("home = \"~/.claude-work\"");
    assert!(!Claude.owns_session(&pot, &env, Path::new(HOME)));
}

#[test]
fn the_directory_variable_is_claude_config_dir() {
    assert_eq!(Claude.dir_env(), Some("CLAUDE_CONFIG_DIR"));
}

#[test]
fn a_pot_without_a_home_does_not_own_a_session_in_another_directory() {
    let env = env_with(Some("/home/example-user/.claude-work"));
    assert!(!Claude.owns_session(&pot(""), &env, Path::new(HOME)));
}

#[test]
fn a_directory_variable_that_names_the_default_directory_is_the_default_pot() {
    let env = env_with(Some("/home/example-user/.claude"));
    assert!(Claude.owns_session(&pot(""), &env, Path::new(HOME)));
}

#[test]
fn an_empty_directory_variable_counts_as_unset() {
    let env = env_with(Some(""));
    assert!(Claude.owns_session(&pot(""), &env, Path::new(HOME)));
}

#[test]
fn two_spellings_of_one_directory_own_the_same_session() {
    let env = env_with(Some("/home/example-user/./.claude-work/"));
    let pot = pot("home = \"~/.claude-work\"");
    assert!(Claude.owns_session(&pot, &env, Path::new(HOME)));
}

#[test]
fn on_windows_directories_are_compared_without_regard_to_case() {
    let written = Path::new("C:\\Users\\example-user\\.claude-work");
    let reported = Path::new("c:/users/Example-User/.Claude-Work");
    assert!(same_dir(written, reported, true));
}

#[test]
fn off_windows_a_difference_in_case_is_another_directory() {
    let lower = Path::new("/home/example-user/.claude-work");
    let upper = Path::new("/home/example-user/.Claude-Work");
    assert!(!same_dir(lower, upper, false));
}

#[test]
fn on_windows_two_different_directories_stay_different() {
    let work = Path::new("C:\\Users\\example-user\\.claude-work");
    let private = Path::new("C:\\Users\\example-user\\.claude");
    assert!(!same_dir(work, private, true));
}

// read_usage, usage_command, absorb_usage

#[test]
fn no_usage_is_read_from_files() {
    let state = TempDir::new().unwrap();
    let store = Store::open(state.path()).unwrap();
    let ctx = SourceCtx {
        store: &store,
        home: Path::new(HOME),
        now: NOW,
        max_bytes: None,
    };
    assert_eq!(Claude.read_usage(&pot(""), &ctx).unwrap(), None);
}

#[test]
fn there_is_no_command_that_prints_usage() {
    assert_eq!(Claude.usage_command(&pot(""), Path::new(HOME)), None);
}

#[test]
fn no_usage_is_taken_from_printed_text() {
    let state = TempDir::new().unwrap();
    let store = Store::open(state.path()).unwrap();
    let ctx = SourceCtx {
        store: &store,
        home: Path::new(HOME),
        now: NOW,
        max_bytes: None,
    };
    let printed = "Current session 34% used\nCurrent week 61% used\n";
    assert_eq!(Claude.absorb_usage(&pot(""), printed, &ctx).unwrap(), None);
}
