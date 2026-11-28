//! The command and the environment a task is started with.

use super::*;

/// Pots whose variables exercise every part of the environment rule.
const ENV_POTS: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[pot.when_env]
EXAMPLE_BACKEND = "1"
EXAMPLE_REGION = ""
EXAMPLE_DIR = "~/.example-work"
EXAMPLE_SET_BY = "when_env"

[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
when_env = { EXAMPLE_CLOUD_REGION = "" }
env = { EXAMPLE_SET_BY = "pot", EXAMPLE_HOME = "~/.example-work" }
env_pass = ["EXAMPLE_KIRO_ACCOUNT", "EXAMPLE_CLOUD_*"]
args = ["--settings", "~/.example-work/settings.json"]
"#;

/// What the configuration of [`env_machine`] clears for every task.
const ENV_SETTINGS: &str = "env_clear = [\"EXAMPLE_CLOUD_*\", \"EXAMPLE_PROXY\"]";

/// A machine with the [`ENV_POTS`] and the [`ENV_SETTINGS`].
fn env_machine() -> Machine {
    Machine::new(ENV_SETTINGS, ENV_POTS)
}

/// The plan for handing `request` to the pot `pot_id`.
fn planned(machine: &Machine, pot_id: &str, request: &RunRequest) -> ExecPlan {
    machine.with(|world| {
        let chosen = Chosen {
            pot: world.config.pot(pot_id).unwrap(),
            profile: "work".to_string(),
        };
        plan_with(world, &chosen, request, covers)
    })
}

/// Whether `check_model` lets `model` through for the pot `pot_id`.
fn model_check(machine: &Machine, pot_id: &str, model: &str) -> Result<()> {
    let repo = machine.dir("work/repo");
    let request = RunRequest {
        model: Some(model.to_string()),
        ..request(&repo)
    };
    machine.with(|world| {
        let chosen = Chosen {
            pot: world.config.pot(pot_id).unwrap(),
            profile: "work".to_string(),
        };
        check_model(world, &chosen, &request)
    })
}

#[test]
fn a_model_goes_last_on_the_command_line() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let asked = RunRequest {
        model: Some("claude-sonnet-5.5".to_string()),
        ..request(&repo)
    };
    let plan = planned(&machine, "kiro-work", &asked);
    assert_eq!(
        plan.args[plan.args.len() - 2..],
        ["--model", "claude-sonnet-5.5"]
    );
    let without = planned(&machine, "kiro-work", &request(&repo));
    assert!(!without.args.iter().any(|arg| arg == "--model"));
}

#[test]
fn a_model_that_a_stored_list_does_not_name_is_refused() {
    let machine = machine();
    // Nothing stored yet: the pot's models are not known, so any name goes.
    assert!(model_check(&machine, "kiro-work", "example-model").is_ok());
    let list = ModelList {
        observed_at: 1,
        models: vec![Model {
            id: "auto".to_string(),
            note: Some("default".to_string()),
        }],
    };
    machine
        .store
        .write(&models_key("kiro-work"), &list)
        .unwrap();
    assert!(model_check(&machine, "kiro-work", "auto").is_ok());
    let refused = model_check(&machine, "kiro-work", "example-model").unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("kiro-work does not offer the model example-model; it offers auto"),
        "{refused}"
    );
    // Claude Code takes full names nothing lists, so only the form counts.
    assert!(model_check(&machine, "claude-work", "claude-example-9").is_ok());
    // A full name as Claude Code takes it on Vertex AI.
    assert!(model_check(&machine, "claude-work", "claude-example-4-5@20251001").is_ok());
}

#[test]
fn a_model_is_refused_for_a_pot_whose_args_pick_one() {
    let pots = POTS.replace(
        "reserve_percent = 10",
        "reserve_percent = 10\nargs = [\"--model\", \"auto\"]",
    );
    let machine = Machine::new("", &pots);
    let refused = model_check(&machine, "kiro-work", "auto").unwrap_err();
    assert!(
        refused.to_string().contains("picks its model in its args"),
        "{refused}"
    );
}

#[test]
fn a_model_name_with_characters_no_model_has_is_refused() {
    let machine = machine();
    for bad in [
        "",
        "a b",
        "x;rm",
        "--trust-all-tools",
        "-p",
        &"m".repeat(101),
    ] {
        let refused = model_check(&machine, "claude-work", bad).unwrap_err();
        assert_eq!(refused.exit_code(), 2, "{bad:?}");
    }
}

/// The plan for handing [`TASK`] to the pot `pot_id` of [`env_machine`].
fn env_plan(pot_id: &str) -> ExecPlan {
    let machine = env_machine();
    let repo = machine.dir("work/repo");
    planned(&machine, pot_id, &request(&repo))
}

/// Whether a plan removes this entry.
fn removes(plan: &ExecPlan, entry: &str) -> bool {
    plan.env_remove.iter().any(|removed| removed == entry)
}

/// The value a plan sets a variable to.
fn set_to<'a>(plan: &'a ExecPlan, name: &str) -> Option<&'a str> {
    plan.env.get(name).map(String::as_str)
}

#[test]
fn the_account_variables_of_every_client_are_removed() {
    let plan = env_plan("kiro-work");
    let accounts = [
        CLAUDE_ACCOUNT_ENV,
        CLAUDE_DIR_ENV,
        KIRO_ACCOUNT_ENV,
        COPILOT_ACCOUNT_ENV,
    ];
    assert!(accounts.iter().all(|name| removes(&plan, name)));
}

#[test]
fn the_session_variables_of_every_client_are_removed() {
    let plan = env_plan("kiro-work");
    assert!(removes(&plan, CLAUDE_SESSION_ENV));
    assert!(removes(&plan, KIRO_SESSION_ENV));
}

#[test]
fn what_the_configuration_clears_is_removed() {
    let plan = env_plan("kiro-work");
    assert!(removes(&plan, "EXAMPLE_CLOUD_*"));
    assert!(removes(&plan, "EXAMPLE_PROXY"));
}

#[test]
fn what_the_adapter_removes_stays_removed() {
    assert!(removes(&env_plan("kiro-work"), ADAPTER_REMOVES));
}

#[test]
fn no_entry_is_removed_twice() {
    let plan = env_plan("kiro-work");
    let mut unique = plan.env_remove.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(plan.env_remove.len(), unique.len());
}

/// Whether a plan keeps this entry.
fn keeps(plan: &ExecPlan, entry: &str) -> bool {
    plan.env_keep.iter().any(|kept| kept == entry)
}

#[test]
fn every_removal_is_planned_whatever_env_pass_says() {
    let plan = env_plan("claude-work");
    assert!(removes(&plan, KIRO_ACCOUNT_ENV));
    assert!(removes(&plan, "EXAMPLE_CLOUD_*"));
}

#[test]
fn what_a_session_hands_to_its_programs_is_removed_for_every_pot() {
    assert!(removes(&env_plan("claude-work"), CLAUDE_EXTRA_ENV));
    assert!(removes(&env_plan("kiro-work"), CLAUDE_EXTRA_ENV));
}

#[test]
fn an_env_pass_entry_is_kept() {
    assert!(keeps(&env_plan("claude-work"), KIRO_ACCOUNT_ENV));
}

#[test]
fn a_pot_without_env_pass_keeps_nothing() {
    assert_eq!(env_plan("kiro-work").env_keep, Vec::<String>::new());
}

/// A machine with default settings, which clear `AWS_*`, and one pot
/// with these lines of its own.
fn machine_with_pot(lines: &str) -> Machine {
    let pot =
        format!("[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n{lines}");
    Machine::new("", &pot)
}

/// The plan for handing [`TASK`] to the one pot of [`machine_with_pot`].
fn plan_of_pot(lines: &str) -> ExecPlan {
    let machine = machine_with_pot(lines);
    let repo = machine.dir("work/repo");
    planned(&machine, "kiro-work", &request(&repo))
}

#[test]
fn a_single_name_in_env_pass_is_kept_while_its_prefix_is_still_removed() {
    let plan = plan_of_pot("env_pass = [\"AWS_PROFILE\"]");
    assert!(removes(&plan, "AWS_*"));
    assert_eq!(plan.env_keep, ["AWS_PROFILE"]);
}

#[test]
fn an_env_pass_name_that_when_env_wants_unset_is_not_kept() {
    let plan = plan_of_pot(
        "env_pass = [\"AWS_PROFILE\", \"AWS_REGION\"]\nwhen_env = { AWS_PROFILE = \"\" }",
    );
    assert_eq!(plan.env_keep, ["AWS_REGION"]);
}

#[test]
fn an_env_pass_prefix_that_covers_what_when_env_wants_unset_is_not_kept() {
    let plan = env_plan("claude-work");
    assert!(!keeps(&plan, "EXAMPLE_CLOUD_*"));
}

#[test]
fn an_env_pass_entry_that_meets_what_the_adapter_removes_is_not_kept() {
    for pass in [
        ADAPTER_REMOVES,
        "EXAMPLE_REMOVED_*",
        "EXAMPLE_REMOVED_BY_ADAPTER*",
    ] {
        let plan = plan_of_pot(&format!("env_pass = [\"{pass}\", \"AWS_PROFILE\"]"));
        assert_eq!(plan.env_keep, ["AWS_PROFILE"], "{pass}");
    }
}

#[test]
fn an_env_pass_entry_that_only_shares_a_start_with_an_absent_variable_is_kept() {
    let plan = plan_of_pot("env_pass = [\"AWS_PROFILE_*\"]\nwhen_env = { AWS_PROFILE = \"\" }");
    assert_eq!(plan.env_keep, ["AWS_PROFILE_*"]);
}

#[test]
fn an_env_pass_entry_that_meets_a_session_or_mode_variable_is_not_kept() {
    for pass in [
        CLAUDE_EXTRA_ENV,
        CLAUDE_SESSION_ENV,
        KIRO_SESSION_ENV,
        COPILOT_ALLOW_ENV,
        "EXAMPLE_COPILOT_*",
    ] {
        let plan = plan_of_pot(&format!("env_pass = [\"{pass}\", \"AWS_PROFILE\"]"));
        assert_eq!(plan.env_keep, ["AWS_PROFILE"], "{pass}");
        assert!(pass.ends_with('*') || removes(&plan, pass), "{pass}");
    }
}

#[test]
fn an_env_pass_entry_is_kept_once() {
    let plan = plan_of_pot("env_pass = [\"AWS_PROFILE\", \"AWS_PROFILE\"]");
    assert_eq!(plan.env_keep, ["AWS_PROFILE"]);
}

#[test]
fn a_when_env_value_is_set_for_the_task() {
    assert_eq!(set_to(&env_plan("kiro-work"), "EXAMPLE_BACKEND"), Some("1"));
}

#[test]
fn an_empty_when_env_value_is_removed_and_not_set() {
    let plan = env_plan("kiro-work");
    assert!(removes(&plan, "EXAMPLE_REGION"));
    assert_eq!(set_to(&plan, "EXAMPLE_REGION"), None);
}

#[test]
fn an_empty_when_env_value_stays_removed_whatever_env_pass_says() {
    let plan = env_plan("claude-work");
    assert!(removes(&plan, "EXAMPLE_CLOUD_REGION"));
    let spared = |kept: &String| covers(kept, "EXAMPLE_CLOUD_REGION");
    assert!(!plan.env_keep.iter().any(spared));
}

#[test]
fn a_tilde_in_a_when_env_value_is_the_home_directory() {
    let machine = env_machine();
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "kiro-work", &request(&repo));
    let expected = machine.dirs.home.join(".example-work");
    assert_eq!(
        set_to(&plan, "EXAMPLE_DIR"),
        Some(&*expected.to_string_lossy())
    );
}

#[test]
fn a_tilde_in_a_value_of_the_pots_env_is_the_home_directory() {
    let machine = env_machine();
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "claude-work", &request(&repo));
    let expected = machine.dirs.home.join(".example-work");
    assert_eq!(
        set_to(&plan, "EXAMPLE_HOME"),
        Some(&*expected.to_string_lossy())
    );
}

#[test]
fn what_the_adapter_sets_goes_over_when_env() {
    assert_eq!(set_to(&env_plan("kiro-work"), ADAPTER_ENV), Some("adapter"));
}

#[test]
fn the_pots_env_goes_over_what_the_adapter_sets() {
    assert_eq!(set_to(&env_plan("claude-work"), ADAPTER_ENV), Some("pot"));
}

#[test]
fn the_depth_marker_is_set_last_and_to_one() {
    // The stand-in sets the marker to a value of its own.
    assert_eq!(set_to(&env_plan("kiro-work"), DEPTH_ENV), Some("1"));
}

#[test]
fn program_and_arguments_are_those_of_the_adapter() {
    let machine = env_machine();
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "claude-work", &request(&repo));
    let settings = machine.dirs.home.join(".example-work/settings.json");
    let args = ["--mode=Read", "--settings", &*settings.to_string_lossy()];
    assert_eq!(plan.program, "example-claude");
    assert_eq!(plan.args, args);
}

/// The default template around `task`, for a task in `cwd` that is told
/// `access`.
fn wrapped(task: &str, cwd: &Path, access: &str) -> String {
    let cwd = dealer::resolved_dir(cwd);
    // The task goes in last, so that braces in it are not read again.
    config::DEFAULT_TEMPLATE
        .replace("{cwd}", &cwd.to_string_lossy())
        .replace("{access}", access)
        .replace("{task}", task)
}

#[test]
fn the_task_is_wrapped_in_the_template() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "kiro-work", &request(&repo));
    let expected = wrapped(TASK, &repo, config::TEXT_ACCESS_READ);
    assert_eq!(plan.stdin, Some(expected));
}

#[test]
fn placeholders_inside_the_task_arrive_as_they_were_written() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let task = "Explain what {cwd} and {access} stand for in a {task} template.";
    let literal = RunRequest {
        task: task.to_string(),
        ..request(&repo)
    };
    let plan = planned(&machine, "kiro-work", &literal);
    let expected = wrapped(task, &repo, config::TEXT_ACCESS_READ);
    assert_eq!(plan.stdin, Some(expected));
}

#[test]
fn the_directory_in_the_template_is_the_resolved_one() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    let roundabout = repo.join("../repo");
    let plan = planned(&machine, "kiro-work", &request(&roundabout));
    let line = format!(
        "Working directory: {}\n",
        dealer::resolved_dir(&repo).display()
    );
    assert!(plan.stdin.unwrap().contains(&line));
}

/// The line of the default template that tells a task of `mode` its
/// access, on a machine with these settings.
fn access_line(settings: &str, mode: RunMode) -> String {
    let machine = Machine::new(settings, POTS);
    let repo = machine.dir("work/repo");
    let request = RunRequest {
        mode,
        ..request(&repo)
    };
    let prompt = planned(&machine, "kiro-work", &request).stdin.unwrap();
    let line = prompt.lines().find(|line| line.starts_with("Access: "));
    line.unwrap().to_string()
}

#[test]
fn a_reading_task_is_told_that_it_may_only_read() {
    let expected = "Access: read-only. Do not change files and do not run commands.";
    assert_eq!(access_line("", RunMode::Read), expected);
}

#[test]
fn a_writing_task_is_told_that_it_may_edit_files() {
    let expected = "Access: you may create and edit files here. Do not delete files and do \
                        not run commands.";
    assert_eq!(access_line("", RunMode::Write), expected);
}

#[test]
fn a_task_without_limits_is_told_so() {
    let expected = "Access: full. You may change files and run commands.";
    assert_eq!(access_line("", RunMode::Full), expected);
}

#[test]
fn changed_access_texts_are_used() {
    let settings = "texts = { access_read = \"look\", access_write = \"edit\", access_full \
                        = \"anything\" }";
    let lines =
        [RunMode::Read, RunMode::Write, RunMode::Full].map(|mode| access_line(settings, mode));
    assert_eq!(lines, ["Access: look", "Access: edit", "Access: anything"]);
}

/// A layer of variables for [`merge_env`].
fn layer(entries: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    let owned = |(name, value): &(&str, &str)| (name.to_string(), value.to_string());
    entries.iter().map(owned).collect()
}

#[test]
fn on_windows_a_later_layer_replaces_a_name_that_differs_in_case_only() {
    let mut env = layer(&[("example_mode", "when_env"), ("EXAMPLE_KEEP", "1")]);
    merge_env(&mut env, layer(&[("EXAMPLE_MODE", "pot")]), true);
    assert_eq!(
        env,
        layer(&[("EXAMPLE_KEEP", "1"), ("EXAMPLE_MODE", "pot")])
    );
}

#[test]
fn off_windows_names_that_differ_in_case_are_two_variables() {
    let mut env = layer(&[("example_mode", "when_env")]);
    merge_env(&mut env, layer(&[("EXAMPLE_MODE", "pot")]), false);
    let both = layer(&[("example_mode", "when_env"), ("EXAMPLE_MODE", "pot")]);
    assert_eq!(env, both);
}

#[test]
fn the_entries_a_task_keeps_are_the_ones_the_plan_keeps() {
    let machine = env_machine();
    let repo = machine.dir("work/repo");
    for id in ["kiro-work", "claude-work"] {
        let plan = planned(&machine, id, &request(&repo));
        let kept = machine.with(|world| passed(world, world.config.pot(id).unwrap()));
        assert_eq!(kept, plan.env_keep, "{id}");
    }
}

#[test]
fn a_changed_template_is_used() {
    let machine = Machine::new("template = \"{access} | {task}\"", POTS);
    let repo = machine.dir("work/repo");
    let plan = planned(&machine, "kiro-work", &request(&repo));
    let expected = format!("{} | {TASK}", config::TEXT_ACCESS_READ);
    assert_eq!(plan.stdin, Some(expected));
}
