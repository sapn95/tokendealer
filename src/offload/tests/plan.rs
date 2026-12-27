//! The command line of an offloaded run.

use std::path::Path;

use super::super::plan::{
    DENIED_TOOLS, Inputs, OFFLOAD_ENV, REQUIRED_FLAGS, SETTINGS, SYSTEM_PROMPT, WRITE_TOOLS,
    offload_plan, valid_model,
};
use crate::clients::RunMode;

/// The inputs of a run of `task`, with or without a model.
fn inputs<'a>(task: &'a str, model: Option<&'a str>) -> Inputs<'a> {
    Inputs {
        program: Path::new("/opt/claude"),
        settings: Path::new("/scratch/run/settings.json"),
        task,
        budget_usd: 2.0,
        model,
    }
}

/// The value after `flag` in `args`.
fn after<'a>(args: &'a [String], flag: &str) -> &'a str {
    let at = args.iter().position(|arg| arg == flag).unwrap();
    &args[at + 1]
}

#[test]
fn a_write_run_may_edit_files_and_nothing_else() {
    let plan = offload_plan(RunMode::Write, &inputs("Zebrafinch", None));
    assert_eq!(plan.program, "/opt/claude");
    assert_eq!(after(&plan.args, "--permission-mode"), "acceptEdits");
    assert_eq!(after(&plan.args, "--tools"), WRITE_TOOLS);
    assert_eq!(
        after(&plan.args, "--settings"),
        "/scratch/run/settings.json"
    );
    assert_eq!(after(&plan.args, "--system-prompt"), SYSTEM_PROMPT);
    assert_eq!(after(&plan.args, "--max-budget-usd"), "2.00");
    assert_eq!(after(&plan.args, "--permission-prompts"), "none");
    assert!(!plan.args.iter().any(|arg| arg == "--model"));
    assert_eq!(plan.stdin.as_deref(), Some("Zebrafinch"));
    assert!(!plan.args.iter().any(|arg| arg.contains("Zebrafinch")));
}

#[test]
fn a_read_run_has_no_tools() {
    for mode in [RunMode::Read, RunMode::Full] {
        let plan = offload_plan(mode, &inputs("x", Some("example-model-1")));
        assert_eq!(after(&plan.args, "--permission-mode"), "dontAsk");
        assert_eq!(after(&plan.args, "--tools"), "");
        assert_eq!(after(&plan.args, "--model"), "example-model-1");
    }
}

#[test]
fn every_isolating_flag_and_every_denied_tool_is_passed() {
    let plan = offload_plan(RunMode::Write, &inputs("x", None));
    for flag in REQUIRED_FLAGS {
        assert!(plan.args.iter().any(|arg| arg == flag), "{flag}");
    }
    let at = plan
        .args
        .iter()
        .position(|arg| arg == "--disallowedTools")
        .unwrap();
    assert_eq!(plan.args[at + 1..at + 1 + DENIED_TOOLS.len()], DENIED_TOOLS);
    for (name, value) in OFFLOAD_ENV {
        assert_eq!(
            plan.env.get(name).map(String::as_str),
            Some(value),
            "{name}"
        );
    }
}

#[test]
fn the_settings_keep_the_client_in_its_directory() {
    let settings: serde_json::Value = serde_json::from_str(SETTINGS).unwrap();
    assert_eq!(settings["blockReadsOutsideWorkingDirectories"], true);
    assert_eq!(settings["blockWritesOutsideWorkingDirectories"], true);
    assert_eq!(
        settings["permissions"]["additionalDirectories"],
        serde_json::json!([])
    );
    assert_eq!(
        settings["permissions"]["disableBypassPermissionsMode"],
        "disable"
    );
    let denied = settings["permissions"]["deny"].as_array().unwrap();
    for tool in ["Bash", "WebFetch", "WebSearch"] {
        assert!(denied.iter().any(|entry| entry == tool), "{tool}");
    }
}

#[test]
fn only_plain_model_names_are_valid() {
    for model in ["opus", "example-model-1", "a.b_c"] {
        assert!(valid_model(model), "{model}");
    }
    for model in ["", "-x", "--tools", "a b", "a/b", &"m".repeat(65)] {
        assert!(!valid_model(model), "{model}");
    }
}
