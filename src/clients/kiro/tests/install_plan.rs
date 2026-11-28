//! Planning the hook file that install writes and removes.

use super::*;

#[test]
fn hook_commands_are_written_for_a_posix_shell_and_for_cmd_on_windows() {
    assert_eq!(platform_shell(false), Shell::Posix);
    assert_eq!(platform_shell(true), Shell::Cmd);
}

#[test]
fn without_a_kiro_pot_the_hook_file_goes_to_the_default_directory() {
    let home = tempfile::tempdir().unwrap();
    let planned = plans(&config("", ""), home.path(), false);
    let paths: Vec<_> = planned.iter().map(|plan| plan.path.clone()).collect();
    assert_eq!(paths, [home.path().join(".kiro/hooks/tokendealer.json")]);
}

#[test]
fn each_distinct_directory_of_the_kiro_pots_gets_one_hook_file() {
    let home = tempfile::tempdir().unwrap();
    let pots = [
        pot_text("kiro-work", "when_env = { EXAMPLE_ACCOUNT = \"work\" }"),
        pot_text("kiro-other", "home = \"~/.kiro-other\""),
        pot_text("kiro-private", "when_env = { EXAMPLE_ACCOUNT = \"\" }"),
    ];
    let planned = plans(&config("", &pots.concat()), home.path(), false);
    let paths: Vec<_> = planned.iter().map(|plan| plan.path.clone()).collect();
    let expected =
        [".kiro", ".kiro-other"].map(|dir| home.path().join(dir).join(HOOKS_DIR).join(HOOK_FILE));
    assert_eq!(paths, expected);
}

#[test]
fn on_windows_two_spellings_of_one_directory_are_one_directory() {
    let pots = [
        pot_text(
            "kiro-work",
            "home = \"~/.kiro-work\"\nwhen_env = { EXAMPLE_ACCOUNT = \"work\" }",
        ),
        pot_text(
            "kiro-again",
            "home = \"~/.Kiro-Work\"\nwhen_env = { EXAMPLE_ACCOUNT = \"\" }",
        ),
    ];
    let config = config("", &pots.concat());
    let home = Path::new("/home/example-user");
    assert_eq!(client_dirs(&config, home, true), [home.join(".kiro-work")]);
    assert_eq!(client_dirs(&config, home, false).len(), 2);
}

#[test]
fn the_hook_file_holds_a_session_start_and_a_prompt_hook_as_pretty_json() {
    let home = tempfile::tempdir().unwrap();
    let planned = plans(&config("", ""), home.path(), false);
    let expected = r#"{
  "version": "v1",
  "hooks": [
    {
      "name": "tokendealer: session start",
      "trigger": "SessionStart",
      "action": {
        "type": "command",
        "command": "/usr/local/bin/tokendealer hook kiro"
      }
    },
    {
      "name": "tokendealer: prompt",
      "trigger": "UserPromptSubmit",
      "action": {
        "type": "command",
        "command": "/usr/local/bin/tokendealer hook kiro"
      }
    }
  ]
}
"#;
    assert_eq!(planned[0].content, expected);
}

#[test]
fn the_command_reads_back_from_the_file_as_the_shell_has_to_get_it() {
    let home = tempfile::tempdir().unwrap();
    let exe = Path::new("/home/example-user/my tools/tokendealer");
    let planned = Kiro
        .install_plan(&config("", ""), exe, home.path(), false)
        .unwrap();
    let file: serde_json::Value = serde_json::from_str(&planned[0].content).unwrap();
    let shell = platform_shell(cfg!(windows));
    let expected = install::hook_command(exe, shell, ClientKind::Kiro, None).unwrap();
    for hook in file["hooks"].as_array().unwrap() {
        assert_eq!(hook["action"]["command"], expected.as_str());
    }
}

#[test]
fn settings_that_never_refuse_get_no_tool_hook() {
    let home = tempfile::tempdir().unwrap();
    let settings = "unknown_profile = \"ask\"\non_mismatch = \"warn\"";
    let planned = plans(&config(settings, ""), home.path(), false);
    assert_eq!(triggers(&planned[0]), ["SessionStart", "UserPromptSubmit"]);
}

#[test]
fn blocking_an_unknown_profile_adds_the_tool_hook() {
    let home = tempfile::tempdir().unwrap();
    let settings = "unknown_profile = \"block\"\non_mismatch = \"ignore\"";
    let planned = plans(&config(settings, ""), home.path(), false);
    let expected = ["SessionStart", "UserPromptSubmit", "PreToolUse"];
    assert_eq!(triggers(&planned[0]), expected);
}

#[test]
fn blocking_a_mismatch_adds_the_tool_hook() {
    let home = tempfile::tempdir().unwrap();
    let settings = "unknown_profile = \"ignore\"\non_mismatch = \"block\"";
    let planned = plans(&config(settings, ""), home.path(), false);
    let expected = ["SessionStart", "UserPromptSubmit", "PreToolUse"];
    assert_eq!(triggers(&planned[0]), expected);
}

#[test]
fn handing_over_on_a_mismatch_adds_the_tool_hook() {
    let home = tempfile::tempdir().unwrap();
    let settings = "unknown_profile = \"ignore\"\non_mismatch = \"handover\"";
    let planned = plans(&config(settings, ""), home.path(), false);
    let expected = ["SessionStart", "UserPromptSubmit", "PreToolUse"];
    assert_eq!(triggers(&planned[0]), expected);
}

#[test]
fn the_tool_hook_is_named_and_runs_the_same_command() {
    let content = hook_file("tokendealer hook kiro", true);
    let file: serde_json::Value = serde_json::from_str(&content).unwrap();
    let expected = json!({
        "name": "tokendealer: tool use",
        "trigger": "PreToolUse",
        "action": {"type": "command", "command": "tokendealer hook kiro"},
    });
    assert_eq!(file["hooks"][2], expected);
}

#[test]
fn a_plan_for_a_missing_file_has_nothing_before_and_asks_for_no_backup() {
    let home = tempfile::tempdir().unwrap();
    let planned = plans(&config("", ""), home.path(), false);
    assert_eq!((&planned[0].before, planned[0].backup), (&None, false));
}

#[test]
fn a_plan_carries_the_content_the_file_has() {
    let home = tempfile::tempdir().unwrap();
    let hooks = home.path().join(DEFAULT_HOME).join(HOOKS_DIR);
    fs::create_dir_all(&hooks).unwrap();
    fs::write(hooks.join(HOOK_FILE), "{\"version\":\"v1\",\"hooks\":[]}\n").unwrap();
    let planned = plans(&config("", ""), home.path(), false);
    let before = planned[0].before.as_deref();
    assert_eq!(before, Some("{\"version\":\"v1\",\"hooks\":[]}\n"));
}

#[test]
fn what_a_plan_is_for_is_said_in_one_line() {
    let home = tempfile::tempdir().unwrap();
    let planned = plans(&config("", ""), home.path(), false);
    assert!(!planned[0].what.is_empty() && !planned[0].what.contains('\n'));
}

#[test]
fn an_applied_plan_is_planned_unchanged_the_next_time() {
    let home = tempfile::tempdir().unwrap();
    let first = plans(&config("", ""), home.path(), false);
    assert!(install::apply(&first[0], now()).unwrap().changed);
    let second = plans(&config("", ""), home.path(), false);
    assert_eq!(second[0].before.as_ref(), Some(&second[0].content));
    assert_eq!(second[0].content, first[0].content);
}

#[test]
fn removing_plans_an_empty_file_which_apply_deletes() {
    let home = tempfile::tempdir().unwrap();
    let installed = plans(&config("", ""), home.path(), false);
    install::apply(&installed[0], now()).unwrap();
    let removal = plans(&config("", ""), home.path(), true);
    assert_eq!(
        (removal[0].content.as_str(), removal[0].backup),
        ("", false)
    );
    assert_eq!(removal[0].before.as_ref(), Some(&installed[0].content));
    assert!(install::apply(&removal[0], now()).unwrap().changed);
    assert!(!installed[0].path.exists());
}

#[test]
fn removing_where_no_hook_file_is_plans_nothing() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(plans(&config("", ""), home.path(), true), []);
}
