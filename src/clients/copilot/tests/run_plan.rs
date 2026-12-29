//! Handing a task over without a terminal, and the model list.

use super::*;

#[test]
fn the_model_list_is_read_from_the_entry_for_model_in_the_config_help() {
    // As `copilot help config` printed it on 1.0.117, shortened.
    let output = "Configuration settings:\n\n  `model`: AI model to use for Copilot CLI, including custom and local models.\n    - \"claude-sonnet-5.5\"\n    - \"gpt-6.2-sol\"\n  `modelProviderId`: Provider owning the selected model.\n    - \"not-a-model\"\n";
    let ids: Vec<String> = Copilot
        .parse_models(output)
        .into_iter()
        .map(|model| model.id)
        .collect();
    assert_eq!(ids, ["claude-sonnet-5.5", "gpt-6.2-sol"]);
    assert!(Copilot.parse_models("no such entry").is_empty());
}

#[test]
fn the_client_has_no_usage_command() {
    let home = Path::new("/home/example-user");
    assert_eq!(Copilot.usage_command(&credit_pot(), home), None);
}

#[test]
fn output_of_a_usage_command_holds_no_usage() {
    let machine = Machine::new();
    let ctx = SourceCtx {
        store: &machine.store,
        home: &machine.home(),
        now: now(),
        max_bytes: None,
    };
    let absorbed = Copilot.absorb_usage(&credit_pot(), "Example output", &ctx);
    assert_eq!(absorbed.unwrap(), None);
}

#[test]
fn a_task_goes_to_the_program_copilot() {
    assert_eq!(Copilot.program(), "copilot");
    let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    assert_eq!(plan.program, "copilot");
}

#[test]
fn the_prompt_is_handed_over_on_standard_input_and_not_as_an_argument() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    assert_eq!(plan.stdin.as_deref(), Some(PROMPT));
    assert!(!plan.args.iter().any(|arg| arg.contains(PROMPT)));
}

#[test]
fn a_reading_task_may_neither_run_commands_nor_write() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    assert_eq!(
        plan.args,
        [
            "--no-ask-user",
            "-s",
            "--deny-tool=shell",
            "--deny-tool=write"
        ]
    );
}

#[test]
fn a_writing_task_may_write_and_not_run_commands() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Write, PROMPT, home());
    assert_eq!(
        plan.args,
        [
            "--no-ask-user",
            "-s",
            "--allow-tool=write",
            "--deny-tool=shell"
        ]
    );
}

#[test]
fn a_full_task_may_use_every_tool() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Full, PROMPT, home());
    assert_eq!(plan.args, ["--no-ask-user", "-s", "--allow-all-tools"]);
}

#[test]
fn the_arguments_of_the_pot_come_last_with_the_home_directory_filled_in() {
    let pot = pot("args = [\"--model\", \"example-model\", \"--agent\", \"~/shared\"]");
    let plan = Copilot.exec_plan(&pot, RunMode::Full, PROMPT, home());
    let shared = home().join("shared").to_string_lossy().into_owned();
    let tail: Vec<&str> = plan.args.iter().skip(3).map(String::as_str).collect();
    assert_eq!(tail, ["--model", "example-model", "--agent", &shared]);
}

#[test]
fn a_task_always_gets_the_directory_of_its_pot() {
    let own = Copilot.exec_plan(
        &pot("home = \"~/.copilot-work\""),
        RunMode::Read,
        PROMPT,
        home(),
    );
    let default = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    let variable = |dir: &str| {
        let dir = home().join(dir).to_string_lossy().into_owned();
        BTreeMap::from([("COPILOT_HOME".to_string(), dir)])
    };
    assert_eq!(own.env, variable(".copilot-work"));
    assert_eq!(default.env, variable(DEFAULT_HOME));
}

#[test]
fn a_plan_removes_no_variable_itself() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    assert_eq!(plan.env_remove, Vec::<String>::new());
}

#[test]
fn the_models_are_asked_of_the_config_help_without_input() {
    let plan = Copilot.models_command(&credit_pot(), home());
    let expected = ExecPlan {
        program: "copilot".to_string(),
        args: ["help", "config"].map(String::from).to_vec(),
        ..ExecPlan::default()
    };
    assert_eq!(plan, Some(expected));
}

#[test]
fn a_run_gets_its_session_and_its_limit_in_whole_credits() {
    let args = Copilot.run_args(&credit_pot(), SESSION, 95.7);
    assert_eq!(args, ["--session-id", SESSION, "--max-ai-credits", "95"]);
}

#[test]
fn the_limit_of_a_run_is_never_below_the_least_the_client_takes() {
    let args = Copilot.run_args(&credit_pot(), SESSION, 12.0);
    assert_eq!(args[2..], ["--max-ai-credits", "30"]);
}

#[test]
fn a_run_on_a_pot_counted_in_requests_gets_no_limit_in_credits() {
    let args = Copilot.run_args(&request_pot(), SESSION, 12.0);
    assert_eq!(args, ["--session-id", SESSION]);
}
