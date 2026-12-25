//! The hook before every tool call, which is written whatever the settings say.

use super::*;

/// A configuration whose `on_mismatch` is this.
fn on_mismatch(mode: &str) -> Config {
    config(&format!("[settings]\non_mismatch = \"{mode}\"\n"))
}

/// The one plan for the default directory, for this configuration, and the
/// settings it would write.
fn planned_for(config: &Config, home: &Path, remove: bool) -> (FilePlan, Value) {
    let mut plans = Claude
        .install_plan(config, Path::new(EXE), home, remove)
        .unwrap();
    let plan = plans.remove(0);
    let settings = serde_json::from_str(&plan.content).unwrap();
    (plan, settings)
}

/// The commands of the entries of one event.
fn commands_of(settings: &Value, event: &str) -> Vec<String> {
    let entries = settings["hooks"][event].as_array().unwrap();
    let hooks = entries
        .iter()
        .flat_map(|entry| entry["hooks"].as_array().unwrap());
    hooks
        .map(|hook| hook["command"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn every_mode_adds_a_hook_before_every_tool_call() {
    // A project file can tighten any of these to a refusal, and the hook
    // decides from the settings of the directory it runs in.
    for mode in ["handover", "warn", "block", "ignore"] {
        let home = home_with(None);
        let (_, settings) = planned_for(&on_mismatch(mode), home.path(), false);
        let events: Vec<&String> = settings["hooks"].as_object().unwrap().keys().collect();
        assert_eq!(
            events,
            ["SessionStart", "UserPromptSubmit", "PreToolUse"],
            "{mode}"
        );
        assert_eq!(commands_of(&settings, "PreToolUse"), [HOOK], "{mode}");
    }
}

#[test]
fn the_default_settings_add_the_tool_hook_too() {
    let home = home_with(None);
    let (_, settings) = planned_for(&config(""), home.path(), false);
    assert_eq!(commands_of(&settings, "PreToolUse"), [HOOK]);
}

#[test]
fn the_tool_hook_has_the_entry_the_other_hooks_have() {
    let home = home_with(None);
    let (_, settings) = planned_for(&on_mismatch("handover"), home.path(), false);
    assert_eq!(settings["hooks"]["PreToolUse"], json!([entry_for(HOOK)]));
}

#[test]
fn the_tool_hook_comes_after_the_tool_hooks_of_others() {
    let home = home_with(Some(ORIGINAL));
    let (_, settings) = planned_for(&on_mismatch("handover"), home.path(), false);
    let commands = commands_of(&settings, "PreToolUse");
    assert_eq!(
        commands,
        [
            "/home/example-user/bin/example-guard.sh".to_string(),
            HOOK.to_string()
        ]
    );
}

#[test]
fn planning_the_tool_hook_twice_gives_the_same_content() {
    let home = home_with(Some(ORIGINAL));
    let config = on_mismatch("handover");
    let (first, _) = planned_for(&config, home.path(), false);
    write_settings(home.path(), &first.content);
    let (second, _) = planned_for(&config, home.path(), false);
    assert_eq!(second.content, first.content);
    assert_eq!(second.before.as_deref(), Some(first.content.as_str()));
}

#[test]
fn a_tool_list_that_is_no_list_is_refused_like_any_other_event() {
    let before = r#"{"hooks": {"PreToolUse": "example"}}"#;
    let home = home_with(Some(before));
    let error = Claude
        .install_plan(&on_mismatch("warn"), Path::new(EXE), home.path(), false)
        .unwrap_err();
    assert!(error.to_string().contains("hooks.PreToolUse"), "{error}");
}

#[test]
fn removing_takes_the_tool_hook_out_with_the_others() {
    let home = home_with(Some(ORIGINAL));
    let (with, _) = planned_for(&on_mismatch("handover"), home.path(), false);
    write_settings(home.path(), &with.content);
    let (removed, _) = planned_for(&on_mismatch("handover"), home.path(), true);
    assert_eq!(removed.content, ORIGINAL);
}

#[test]
fn asking_adds_hooks_after_every_tool_call() {
    let home = home_with(None);
    let asking = config("[settings]\noverride_by_asking = true\n");
    let (_, settings) = planned_for(&asking, home.path(), false);
    let events: Vec<&String> = settings["hooks"].as_object().unwrap().keys().collect();
    assert_eq!(
        events,
        [
            "SessionStart",
            "UserPromptSubmit",
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure"
        ]
    );
    assert_eq!(settings["hooks"]["PostToolUse"], json!([entry_for(HOOK)]));
    assert_eq!(commands_of(&settings, "PostToolUseFailure"), [HOOK]);
}

#[test]
fn without_asking_our_hooks_after_tool_calls_are_taken_out() {
    let home = home_with(None);
    let asking = config("[settings]\noverride_by_asking = true\n");
    let (plan, _) = planned_for(&asking, home.path(), false);
    fs::create_dir_all(plan.path.parent().unwrap()).unwrap();
    fs::write(&plan.path, &plan.content).unwrap();
    let (_, settings) = planned_for(&config(""), home.path(), false);
    let events: Vec<&String> = settings["hooks"].as_object().unwrap().keys().collect();
    assert_eq!(events, ["SessionStart", "UserPromptSubmit", "PreToolUse"]);
}

#[test]
fn without_asking_the_hooks_of_others_after_tool_calls_stay() {
    let other =
        json!([{"hooks": [{"type": "command", "command": "/home/example-user/bin/after.sh"}]}]);
    let before = json!({"hooks": {"PostToolUse": other}}).to_string();
    let home = home_with(Some(&before));
    let (_, settings) = planned_for(&config(""), home.path(), false);
    assert_eq!(settings["hooks"]["PostToolUse"], other);
}
