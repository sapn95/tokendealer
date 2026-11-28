//! Variable names and the variables that are cleared by default.

use super::*;

#[test]
fn a_template_without_the_task_is_refused() {
    let line = "template = \"Work in {cwd} with {access}.\"";
    let message = refusal(&with("warn_at = [80, 95]", line));
    assert_eq!(message, "settings.template does not contain {task}");
}

#[test]
fn the_default_template_has_a_place_for_task_directory_and_access() {
    for placeholder in ["{task}", "{cwd}", "{access}"] {
        assert!(DEFAULT_TEMPLATE.contains(placeholder), "{placeholder}");
    }
}

#[test]
fn a_variable_name_may_not_be_empty() {
    assert!(!valid_variable(""));
}

#[test]
fn a_variable_name_may_not_hold_an_equals_sign() {
    assert!(!valid_variable("EXAMPLE=1"));
}

#[test]
fn a_variable_name_may_not_hold_a_nul() {
    assert!(!valid_variable("EXAMPLE\0HOME"));
}

#[test]
fn an_ordinary_variable_name_is_accepted() {
    assert!(valid_variable("EXAMPLE_HOME"));
}

#[test]
fn a_bad_variable_name_in_when_env_is_refused_by_pot_and_table() {
    let line = "when_env = { \"EXAMPLE=1\" = \"\" }";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": when_env has one variable name with = in it,";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_bad_variable_name_in_env_is_refused_by_pot_and_table() {
    let line = "env = { \"\" = \"x\" }";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env has the variable name \"\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_bad_entry_in_env_pass_is_refused_by_pot_and_entry() {
    let line = "env_pass = [\"EXAMPLE_HOME\", \"EXAMPLE\\u0000HOME\"]";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env_pass has the entry \"EXAMPLE\\0HOME\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_star_in_the_middle_of_an_env_pass_entry_is_refused() {
    let line = "env_pass = [\"EXAMPLE_*_HOME\"]";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env_pass has the entry \"EXAMPLE_*_HOME\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_prefix_with_a_star_is_accepted_in_env_pass() {
    let pot = first_pot(&with(
        "limit = { amount = 1000 }",
        "env_pass = [\"EXAMPLE_*\"]",
    ));
    assert_eq!(pot.env_pass, ["EXAMPLE_*"]);
}

#[test]
fn a_bad_entry_in_env_clear_is_refused_by_setting_and_entry() {
    let line = "env_clear = [\"EXAMPLE_*\", \"*_TOKEN\"]";
    let message = refusal(&with("warn_at = [80, 95]", line));
    let expected = "settings.env_clear has the entry \"*_TOKEN\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn an_entry_may_be_a_name_or_the_start_of_one_followed_by_a_star() {
    assert!(valid_pattern("EXAMPLE_TOKEN"));
    assert!(valid_pattern("EXAMPLE_*"));
}

#[test]
fn an_entry_may_hold_a_star_at_its_end_only() {
    for entry in ["*_TOKEN", "EXAMPLE_*_TOKEN", "EXAMPLE_**"] {
        assert!(!valid_pattern(entry), "{entry:?}");
    }
}

#[test]
fn an_entry_may_not_be_empty() {
    assert!(!valid_pattern(""));
}

#[test]
fn an_entry_of_a_star_alone_is_refused() {
    assert!(!valid_pattern("*"));
}

#[test]
fn an_entry_may_not_hold_an_equals_sign_or_a_nul() {
    for entry in ["EXAMPLE=1", "EXAMPLE=*", "EXAMPLE\0", "EXAMPLE\0*"] {
        assert!(!valid_pattern(entry), "{entry:?}");
    }
}

#[test]
fn every_default_env_clear_entry_is_a_valid_entry() {
    for entry in DEFAULT_ENV_CLEAR {
        assert!(valid_pattern(entry), "{entry:?}");
    }
}

/// Whether the default `env_clear` takes `variable` away, by the rule the
/// hand-over itself applies.
fn cleared_by_default(variable: &str) -> bool {
    let mut entries = DEFAULT_ENV_CLEAR.iter();
    entries.any(|entry| crate::process::covers(entry, variable))
}

#[test]
fn the_default_clears_what_selects_an_account_on_each_backend() {
    let selectors = [
        // Amazon Bedrock.
        "AWS_PROFILE",
        "AWS_ACCESS_KEY_ID",
        "AWS_CONFIG_FILE",
        // The clients' own backend switches and keys.
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_VERTEX_PROJECT_ID",
        "CLAUDE_CODE_USE_FOUNDRY",
        // Google Vertex.
        "GOOGLE_APPLICATION_CREDENTIALS",
        "GOOGLE_CLOUD_PROJECT",
        "GCLOUD_PROJECT",
        "CLOUDSDK_CONFIG",
        // Microsoft Foundry.
        "AZURE_TENANT_ID",
        "AZURE_CLIENT_ID",
        "AZURE_CLIENT_SECRET",
        "AZURE_CONFIG_DIR",
        // The GitHub command line.
        "GH_CONFIG_DIR",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
    ];
    for variable in selectors {
        assert!(cleared_by_default(variable), "{variable}");
    }
}

#[test]
fn the_default_leaves_what_says_where_a_task_runs_and_not_as_whom() {
    let kept = [
        "PATH",
        "HOME",
        "GITHUB_ACTIONS",
        "GITHUB_WORKSPACE",
        "GITHUB_REPOSITORY",
        "GCLOUD_PROJECT_OTHER",
        "CLOUD_ML_REGION",
    ];
    for variable in kept {
        assert!(!cleared_by_default(variable), "{variable}");
    }
}

#[test]
fn a_pot_may_not_select_on_one_of_tokendealers_own_variables() {
    let line = "when_env = { TOKENDEALER_DEPTH = \"\" }";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": when_env names \"TOKENDEALER_DEPTH\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_pot_may_not_set_one_of_tokendealers_own_variables() {
    let line = "env = { TOKENDEALER_CONFIG = \"~/example.toml\" }";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env names \"TOKENDEALER_CONFIG\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_pot_may_not_pass_on_one_of_tokendealers_own_variables() {
    let line = "env_pass = [\"TOKENDEALER_*\"]";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env_pass names \"TOKENDEALER_*\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_pot_may_not_pass_on_a_prefix_that_covers_tokendealers_own_variables() {
    for entry in ["TOKEN*", "T*", "token*", "TOKENDEALER*"] {
        let line = format!("env_pass = [\"{entry}\"]");
        let message = refusal(&with("limit = { amount = 1000 }", &line));
        let expected = format!("pot \"kiro-work\": env_pass names \"{entry}\";");
        assert!(message.starts_with(&expected), "{message}");
    }
}

#[test]
fn a_prefix_that_does_not_reach_tokendealers_own_variables_is_kept() {
    for entry in ["TOKENS*", "TOKENDEALERS*", "TOKEN", "AWS_*"] {
        let line = format!("env_pass = [\"{entry}\"]");
        let pot = first_pot(&with("limit = { amount = 1000 }", &line));
        assert_eq!(pot.env_pass, [entry], "{entry}");
    }
}

#[test]
fn tokendealers_own_variables_are_known_in_any_case() {
    assert!(is_own("TOKENDEALER_STATE"));
    assert!(is_own("tokendealer_state"));
    assert!(is_own("TokenDealer_"));
}

#[test]
fn a_variable_that_only_resembles_tokendealers_own_is_not_one() {
    for name in [
        "TOKENDEALER",
        "TOKEN",
        "EXAMPLE_TOKENDEALER_MODE",
        "TOKENDEALERS_MODE",
        "T\u{f6}KENDEALER_",
    ] {
        assert!(!is_own(name), "{name:?}");
    }
}

#[test]
fn good_variable_names_are_kept_in_all_three_tables() {
    let lines = "when_env = { EXAMPLE_MODE = \"\" }\nenv = { EXAMPLE_HOME = \"~/x\" }\n\
                     env_pass = [\"EXAMPLE_REGION\"]";
    let pot = first_pot(&with("limit = { amount = 1000 }", lines));
    assert_eq!(
        pot.when_env.get("EXAMPLE_MODE").map(String::as_str),
        Some("")
    );
    assert_eq!(pot.env.get("EXAMPLE_HOME").map(String::as_str), Some("~/x"));
    assert_eq!(pot.env_pass, ["EXAMPLE_REGION"]);
}
