//! What a dry run shows.

use super::*;

/// A plan as an adapter and [`plan`] would leave it, with a prompt and
/// values that must not be shown.
fn plan_to_describe() -> ExecPlan {
    let env = [
        ("EXAMPLE_HOME", "/home/example-user/.example-work"),
        (DEPTH_ENV, "1"),
    ];
    ExecPlan {
        program: "example-kiro".to_string(),
        args: ["chat", "--trust-tools=fs_read", "two words", ""]
            .map(str::to_string)
            .to_vec(),
        stdin: Some(TASK.to_string()),
        env: env
            .into_iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        env_remove: vec!["EXAMPLE_CLOUD_*".to_string(), KIRO_ACCOUNT_ENV.to_string()],
        env_keep: Vec::new(),
    }
}

/// What `run --dry-run` prints for `plan` on its way to `kiro-work`.
fn described(plan: &ExecPlan) -> String {
    let machine = machine();
    let chosen = Chosen {
        pot: machine.config.pot("kiro-work").unwrap(),
        profile: "work".to_string(),
    };
    describe(&chosen, plan)
}

#[test]
fn a_dry_run_shows_pot_profile_command_and_the_names_of_the_variables() {
    let expected = "\
pot: kiro-work (profile work)
runs: example-kiro chat --trust-tools=fs_read \"two words\" \"\"
sets: EXAMPLE_HOME, TOKENDEALER_DEPTH
removes: EXAMPLE_CLOUD_*, EXAMPLE_KIRO_ACCOUNT";
    assert_eq!(described(&plan_to_describe()), expected);
}

#[test]
fn a_dry_run_names_what_the_plan_keeps_on_a_line_of_its_own() {
    let plan = ExecPlan {
        env_keep: vec![
            "EXAMPLE_CLOUD_PROFILE".to_string(),
            "EXAMPLE_PROXY_*".to_string(),
        ],
        ..plan_to_describe()
    };
    let expected = format!(
        "{}\nkeeps: EXAMPLE_CLOUD_PROFILE, EXAMPLE_PROXY_*",
        described(&plan_to_describe())
    );
    assert_eq!(described(&plan), expected);
}

#[test]
fn a_dry_run_never_shows_the_prompt() {
    assert!(!described(&plan_to_describe()).contains(TASK));
}

#[test]
fn a_dry_run_never_shows_the_value_of_a_variable() {
    assert!(!described(&plan_to_describe()).contains(".example-work"));
}

#[test]
fn a_dry_run_says_so_when_no_variable_is_set_or_removed() {
    let bare = ExecPlan {
        program: "example-kiro".to_string(),
        ..ExecPlan::default()
    };
    let expected = "pot: kiro-work (profile work)\nruns: example-kiro\nsets: none\nremoves: none";
    assert_eq!(described(&bare), expected);
}
