//! The usage and model commands, and handing a task over.

use super::*;

#[test]
fn the_usage_command_is_the_v2_usage_page_without_input() {
    let plan = Kiro.usage_command(&pot(), Path::new("/home/example-user"));
    let expected = ExecPlan {
        program: "kiro-cli".to_string(),
        args: ["chat", "--v2", "--no-interactive", "/usage"]
            .map(String::from)
            .to_vec(),
        ..ExecPlan::default()
    };
    assert_eq!(plan, Some(expected));
}

#[test]
fn the_model_list_names_each_model_with_its_multiplier_and_the_default() {
    // As kiro-cli 3.6.2 printed it, shortened to three models.
    let output = r#"{"models":[{"model_name":"auto","description":"Models chosen by task","model_id":"auto","context_window_tokens":1000000,"rate_multiplier":1.0,"rate_unit":"Credit"},{"model_name":"claude-sonnet-5.5","model_id":"claude-sonnet-5.5","rate_multiplier":1.3,"rate_unit":"Credit"},{"model_name":"no id"}],"default_model":"auto"}"#;
    let models = Kiro.parse_models(output);
    let named: Vec<(&str, Option<&str>)> = models
        .iter()
        .map(|model| (model.id.as_str(), model.note.as_deref()))
        .collect();
    assert_eq!(
        named,
        [
            ("auto", Some("default, 1x credits")),
            ("claude-sonnet-5.5", Some("1.3x credits"))
        ]
    );
    assert!(Kiro.parse_models("not json").is_empty());
    let trailing = format!("{output}\nSome line the client adds.\n");
    assert_eq!(Kiro.parse_models(&trailing).len(), 2);
}

#[test]
fn the_model_list_is_asked_for_as_json_without_a_prompt() {
    let plan = Kiro.models_command(&pot(), Path::new("/home/x")).unwrap();
    assert_eq!(plan.args, ["chat", "--list-models", "--format", "json"]);
    assert_eq!(plan.stdin, None);
}

#[test]
fn a_read_task_trusts_the_tools_that_read() {
    let plan = Kiro.exec_plan(&pot(), RunMode::Read, PROMPT, Path::new("/home/x"));
    let expected = [
        "chat",
        "--agent-engine",
        "v2",
        "--no-interactive",
        "--wrap",
        "never",
        "--trust-tools=fs_read,grep,glob",
    ];
    assert_eq!(
        (plan.program.as_str(), plan.args),
        ("kiro-cli", expected.map(String::from).to_vec())
    );
}

#[test]
fn a_write_task_also_trusts_the_tool_that_writes() {
    let plan = Kiro.exec_plan(&pot(), RunMode::Write, PROMPT, Path::new("/home/x"));
    assert_eq!(
        plan.args.last().map(String::as_str),
        Some("--trust-tools=fs_read,fs_write,grep,glob")
    );
}

#[test]
fn the_read_tools_of_a_pot_are_trusted_in_read_and_write_mode() {
    let pot =
        pot_with("read_tools = [\"@example-tracker/get_issue\", \"@example-tracker/search\"]");
    let home = Path::new("/home/x");
    let read = Kiro.exec_plan(&pot, RunMode::Read, PROMPT, home);
    assert!(
        read.args.contains(
            &"--trust-tools=fs_read,grep,glob,@example-tracker/get_issue,@example-tracker/search"
                .to_string()
        )
    );
    let write = Kiro.exec_plan(&pot, RunMode::Write, PROMPT, home);
    assert!(write.args.contains(
            &"--trust-tools=fs_read,fs_write,grep,glob,@example-tracker/get_issue,@example-tracker/search"
                .to_string()
        ));
    let full = Kiro.exec_plan(&pot, RunMode::Full, PROMPT, home);
    assert!(full.args.contains(&"--trust-all-tools".to_string()));
}

#[test]
fn a_full_task_trusts_every_tool() {
    let plan = Kiro.exec_plan(&pot(), RunMode::Full, PROMPT, Path::new("/home/x"));
    assert_eq!(
        plan.args.last().map(String::as_str),
        Some("--trust-all-tools")
    );
}

#[test]
fn the_prompt_of_a_task_goes_to_standard_input_and_nowhere_else() {
    let plan = Kiro.exec_plan(&pot(), RunMode::Read, PROMPT, Path::new("/home/x"));
    assert_eq!(plan.stdin.as_deref(), Some(PROMPT));
    assert!(!plan.args.iter().any(|arg| arg.contains(PROMPT)));
}

#[test]
fn the_arguments_of_the_pot_follow_the_trust_flag_with_the_home_filled_in() {
    let home = Path::new("/home/example-user");
    let with_args = pot_with("args = [\"--agent\", \"~/agents/example.json\"]");
    let plan = Kiro.exec_plan(&with_args, RunMode::Read, PROMPT, home);
    let agent = home
        .join("agents/example.json")
        .to_string_lossy()
        .into_owned();
    let trust = trust_flag(RunMode::Read, &[]);
    let expected = [trust.as_str(), "--agent", agent.as_str()];
    assert_eq!(plan.args[6..], expected.map(String::from));
}

#[test]
fn a_task_sets_and_removes_no_variable() {
    let with_env = pot_with("env = { EXAMPLE_VARIABLE = \"1\" }");
    let plan = Kiro.exec_plan(&with_env, RunMode::Full, PROMPT, Path::new("/home/x"));
    assert!(plan.env.is_empty() && plan.env_remove.is_empty());
}

#[test]
fn text_that_is_not_a_model_list_gives_no_models() {
    let outputs = [
        "",
        "no list here",
        "{not json",
        r#"{"default_model":"auto"}"#,
        r#"{"models":"auto"}"#,
    ];
    for output in outputs {
        assert!(Kiro.parse_models(output).is_empty(), "{output}");
    }
}

#[test]
fn a_model_without_a_multiplier_or_a_unit_says_only_what_it_has() {
    let output = r#"{"models":[{"model_id":"auto"},{"model_id":"plain"},{"model_id":"rated","rate_multiplier":2.5}],"default_model":"auto"}"#;
    let models = Kiro.parse_models(output);
    let named: Vec<(&str, Option<&str>)> = models
        .iter()
        .map(|model| (model.id.as_str(), model.note.as_deref()))
        .collect();
    assert_eq!(
        named,
        [
            ("auto", Some("default")),
            ("plain", None),
            ("rated", Some("2.5x"))
        ]
    );
}

#[test]
fn the_client_names_no_models_without_asking_for_them() {
    assert!(Kiro.known_models().is_empty());
}
