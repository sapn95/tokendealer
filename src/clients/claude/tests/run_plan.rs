//! Handing a task over without a terminal.

use super::*;

// exec_plan

#[test]
fn a_task_is_handed_to_the_program_claude() {
    let plan = Claude.exec_plan(&pot(""), RunMode::Read, PROMPT, Path::new(HOME));
    assert_eq!(plan.program, "claude");
}

#[test]
fn a_read_task_gets_the_read_tools_and_no_way_to_be_asked_for_more() {
    let plan = Claude.exec_plan(&pot(""), RunMode::Read, PROMPT, Path::new(HOME));
    assert_eq!(plan.args, words(READ_ARGS));
}

#[test]
fn a_write_task_may_also_edit_and_write_files() {
    let plan = Claude.exec_plan(&pot(""), RunMode::Write, PROMPT, Path::new(HOME));
    let expected = "-p --output-format text --restricted --safe-mode --strict-mcp-config \
            --permission-prompts none --permission-mode acceptEdits \
            --tools Read,Grep,Glob,Edit,Write";
    assert_eq!(plan.args, words(expected));
}

#[test]
fn a_full_task_adds_nothing_so_that_the_clients_own_settings_apply() {
    let plan = Claude.exec_plan(&pot(""), RunMode::Full, PROMPT, Path::new(HOME));
    assert_eq!(plan.args, words("-p --output-format text"));
}

#[test]
fn the_pots_own_arguments_come_last_with_the_home_directory_filled_in() {
    let pot = pot("args = [\"--model\", \"example-model\", \"--settings\", \"~/shared\"]");
    let plan = Claude.exec_plan(&pot, RunMode::Read, PROMPT, Path::new(HOME));
    let shared = Path::new(HOME).join("shared");
    let mut expected = words(READ_ARGS);
    expected.extend(words("--model example-model --settings"));
    expected.push(shared.to_string_lossy().into_owned());
    assert_eq!(plan.args, expected);
}

#[test]
fn the_prompt_goes_to_standard_input() {
    let plan = Claude.exec_plan(&pot(""), RunMode::Read, PROMPT, Path::new(HOME));
    assert_eq!(plan.stdin.as_deref(), Some(PROMPT));
}

#[test]
fn the_prompt_is_no_argument_in_any_mode() {
    for mode in [RunMode::Read, RunMode::Write, RunMode::Full] {
        let plan = Claude.exec_plan(&pot(""), mode, PROMPT, Path::new(HOME));
        assert!(
            !plan.args.iter().any(|arg| arg.contains(PROMPT)),
            "{mode:?}"
        );
    }
}

#[test]
fn a_pot_with_a_home_points_the_client_at_it() {
    let pot = pot("home = \"~/.claude-work\"");
    let plan = Claude.exec_plan(&pot, RunMode::Read, PROMPT, Path::new(HOME));
    let dir = Path::new(HOME).join(".claude-work");
    let expected = [(
        "CLAUDE_CONFIG_DIR".to_string(),
        dir.to_string_lossy().into_owned(),
    )];
    assert_eq!(plan.env, BTreeMap::from(expected));
}

#[test]
fn a_pot_without_a_home_sets_no_variable() {
    let plan = Claude.exec_plan(&pot(""), RunMode::Read, PROMPT, Path::new(HOME));
    assert_eq!(plan.env, BTreeMap::new());
}

#[test]
fn the_variables_to_remove_are_left_to_the_caller() {
    let pot = pot("home = \"~/.claude-work\"");
    let plan = Claude.exec_plan(&pot, RunMode::Read, PROMPT, Path::new(HOME));
    assert_eq!(plan.env_remove, Vec::<String>::new());
}

#[test]
fn the_models_are_the_aliases_the_help_names_and_no_command_lists_more() {
    let known = Claude.known_models();
    let ids: Vec<&str> = known.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["fable", "opus", "sonnet"]);
    assert!(
        known
            .iter()
            .all(|model| model.note.as_deref() == Some("alias"))
    );
    assert_eq!(Claude.models_command(&pot(""), Path::new(HOME)), None);
    assert!(Claude.parse_models("opus\nsonnet").is_empty());
}
