//! Planning the settings files that install writes and removes.

use super::*;

// install_plan: where

#[test]
fn without_a_claude_pot_the_default_directory_gets_the_plan() {
    let config = config(&pot_toml("kiro-work", "kiro", ""));
    let dirs = settings_dirs(&config, Path::new(HOME), false);
    assert_eq!(dirs, [Path::new(HOME).join(".claude")]);
}

#[test]
fn every_distinct_directory_of_the_claude_pots_gets_a_plan() {
    let home = TempDir::new().unwrap();
    let pots = [
        pot_toml("claude-work", "claude-code", "home = \"~/.claude-work\""),
        pot_toml("kiro-work", "kiro", "home = \"~/.kiro-work\""),
        pot_toml("claude-private", "claude-code", ""),
    ];
    let plans = Claude
        .install_plan(&config(&pots.concat()), Path::new(EXE), home.path(), false)
        .unwrap();
    let paths: Vec<PathBuf> = plans.into_iter().map(|plan| plan.path).collect();
    let expected = [
        home.path().join(".claude-work").join("settings.json"),
        home.path().join(".claude").join("settings.json"),
    ];
    assert_eq!(paths, expected);
}

#[test]
fn two_pots_in_one_directory_get_one_plan() {
    let pots = [
        pot_toml("claude-work", "claude-code", "home = \"~/.claude-work\""),
        pot_toml("claude-other", "claude-code", "home = \"~/.claude-work/\""),
    ];
    let dirs = settings_dirs(&config(&pots.concat()), Path::new(HOME), false);
    assert_eq!(dirs, [Path::new(HOME).join(".claude-work")]);
}

#[test]
fn on_windows_two_spellings_that_differ_in_case_are_one_directory() {
    let pots = [
        pot_toml("claude-work", "claude-code", "home = \"~/.claude-work\""),
        pot_toml("claude-other", "claude-code", "home = \"~/.Claude-Work\""),
    ];
    let config = config(&pots.concat());
    let home = Path::new("C:/Users/example-user");
    assert_eq!(settings_dirs(&config, home, true).len(), 1);
    assert_eq!(settings_dirs(&config, home, false).len(), 2);
}

// install_plan: the commands

#[test]
fn the_commands_are_quoted_for_a_posix_shell() {
    let commands = commands(Path::new("/opt/example tools/tokendealer"), false).unwrap();
    assert_eq!(
        (commands.hook.as_str(), commands.status.as_str()),
        (
            "'/opt/example tools/tokendealer' hook claude-code",
            "'/opt/example tools/tokendealer' statusline"
        )
    );
}

#[test]
fn on_windows_the_commands_are_quoted_for_cmd() {
    let exe = Path::new("C:\\Program Files\\tokendealer\\tokendealer.exe");
    let commands = commands(exe, true).unwrap();
    assert_eq!(
        (commands.hook.as_str(), commands.status.as_str()),
        (
            "\"C:\\Program Files\\tokendealer\\tokendealer.exe\" hook claude-code",
            "\"C:\\Program Files\\tokendealer\\tokendealer.exe\" statusline"
        )
    );
}

#[test]
fn a_program_path_that_cannot_be_written_down_is_refused_on_install() {
    let home = home_with(Some(ORIGINAL));
    let refused = Claude.install_plan(&config(""), Path::new(""), home.path(), false);
    assert_eq!(refused.unwrap_err().exit_code(), 2);
}

#[test]
fn removing_does_not_need_the_program_path() {
    let home = home_with(Some(&installed(ORIGINAL)));
    let plans = Claude.install_plan(&config(""), Path::new(""), home.path(), true);
    assert_eq!(plans.unwrap().remove(0).content, ORIGINAL);
}

// install_plan: install

#[test]
fn a_missing_settings_file_is_created_with_both_hooks_and_the_status_line() {
    let home = home_with(None);
    let plan = plan(home.path(), false);
    assert_eq!(plan.path, settings_path(home.path()));
    assert_eq!(plan.content, NEW_FILE);
}

#[test]
fn a_plan_for_a_missing_file_says_that_there_was_none() {
    let home = home_with(None);
    assert_eq!(plan(home.path(), false).before, None);
}

#[test]
fn a_plan_carries_the_text_the_file_held() {
    let home = home_with(Some(ORIGINAL));
    assert_eq!(plan(home.path(), false).before.as_deref(), Some(ORIGINAL));
}

#[test]
fn a_plan_asks_for_a_backup_and_says_in_one_line_what_the_file_is_for() {
    let home = home_with(Some(ORIGINAL));
    let plan = plan(home.path(), false);
    assert_eq!(
        (plan.backup, plan.what.as_str()),
        (true, "Claude Code hooks and status line")
    );
}

#[test]
fn a_file_on_one_line_has_no_indentation_to_keep_and_gets_two_spaces() {
    let home = home_with(Some(
        "{\"hooks\":{\"SessionStart\":[],\"UserPromptSubmit\":[]}}\n",
    ));
    assert_eq!(plan(home.path(), false).content, NEW_FILE);
}

#[test]
fn a_changed_file_keeps_its_indentation() {
    for unit in ["  ", "    ", "\t"] {
        let written = installed(&indented_by(ORIGINAL, unit));
        assert_eq!(written, indented_by(&installed(ORIGINAL), unit), "{unit:?}");
    }
}

#[test]
fn a_changed_file_keeps_its_line_ends() {
    let written = installed(&with_crlf(ORIGINAL));
    assert_eq!(written, with_crlf(&installed(ORIGINAL)));
}

#[test]
fn a_changed_file_that_ended_without_a_newline_still_ends_without_one() {
    let written = installed(ORIGINAL.trim_end());
    assert_eq!(written, installed(ORIGINAL).trim_end());
}

#[test]
fn the_one_line_of_others_that_install_changes_is_the_status_line_command() {
    // Four spaces: a file that is written again whole in two would lose
    // every line it has, and a preview would show them all as changed.
    let original = indented_by(ORIGINAL, "    ");
    let written = installed(&original);
    let is_kept = |line: &&str| written.lines().any(|kept| kept == *line);
    let lost: Vec<&str> = original.lines().filter(|line| !is_kept(line)).collect();
    let command: Vec<&str> = original
        .lines()
        .filter(|line| line.contains(FOREIGN_STATUS))
        .collect();
    assert_eq!(lost, command);
}

#[test]
fn the_keys_of_a_file_keep_their_order() {
    let settings = planned(
        "{\"zeta\":1,\"statusLine\":{},\"alpha\":2,\"model\":\"example-model\"}",
        false,
    );
    let keys: Vec<&String> = settings.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["zeta", "statusLine", "alpha", "model", "hooks"]);
}

#[test]
fn the_keys_and_hooks_of_others_stay_what_they_were() {
    let original: Value = serde_json::from_str(ORIGINAL).unwrap();
    let settings = planned(ORIGINAL, false);
    for pointer in [
        "/model",
        "/permissions",
        "/hooks/PreToolUse/0",
        "/hooks/SessionStart/0",
    ] {
        assert_eq!(
            settings.pointer(pointer),
            original.pointer(pointer),
            "{pointer}"
        );
    }
}

#[test]
fn each_hooked_event_gets_one_entry_of_ours_after_the_entries_of_others() {
    let original: Value = serde_json::from_str(ORIGINAL).unwrap();
    let settings = planned(ORIGINAL, false);
    let greeting = original["hooks"]["SessionStart"][0].clone();
    assert_eq!(
        settings["hooks"]["SessionStart"],
        json!([greeting, entry_for(HOOK)])
    );
    assert_eq!(
        settings["hooks"]["UserPromptSubmit"],
        json!([entry_for(HOOK)])
    );
}

#[test]
fn the_tool_hook_is_installed_whatever_the_settings_say() {
    let settings = planned("{}", false);
    let events: Vec<&String> = settings["hooks"].as_object().unwrap().keys().collect();
    assert_eq!(events, ["SessionStart", "UserPromptSubmit", "PreToolUse"]);
}

#[test]
fn an_earlier_entry_of_ours_is_replaced_where_it_stood() {
    let old = entry_for("/home/example-user/old/tokendealer hook claude-code");
    let greeting = json!({"hooks": [{"type": "command", "command": "example-greeting"}]});
    let before = json!({"hooks": {"SessionStart": [old, greeting]}});
    let settings = planned(&before.to_string(), false);
    assert_eq!(
        settings["hooks"]["SessionStart"],
        json!([entry_for(HOOK), greeting])
    );
}

#[test]
fn a_second_entry_of_ours_is_not_kept() {
    let old = entry_for("/home/example-user/old/tokendealer hook claude-code");
    let older = entry_for("tokendealer.exe hook claude-code");
    let before = json!({"hooks": {"UserPromptSubmit": [old, older]}});
    let settings = planned(&before.to_string(), false);
    assert_eq!(
        settings["hooks"]["UserPromptSubmit"],
        json!([entry_for(HOOK)])
    );
}

#[test]
fn an_entry_that_also_runs_a_command_of_others_keeps_that_command() {
    let theirs = json!({"type": "command", "command": "example-greeting"});
    let ours = json!({"type": "command", "command": "tokendealer hook claude-code"});
    let before =
        json!({"hooks": {"SessionStart": [{"matcher": "startup", "hooks": [ours, theirs]}]}});
    let settings = planned(&before.to_string(), false);
    let kept = json!({"matcher": "startup", "hooks": [theirs]});
    assert_eq!(
        settings["hooks"]["SessionStart"],
        json!([kept, entry_for(HOOK)])
    );
}

#[test]
fn a_hook_of_ours_on_another_event_is_not_touched_by_install() {
    let stop = json!([entry_for("tokendealer hook claude-code")]);
    let before = json!({"hooks": {"Stop": stop}});
    let settings = planned(&before.to_string(), false);
    assert_eq!(settings["hooks"]["Stop"], stop);
}

#[test]
fn a_status_line_command_of_others_is_carried_along_as_a_chain() {
    let settings = planned(ORIGINAL, false);
    let chain = install::b64_encode(FOREIGN_STATUS);
    assert_eq!(
        settings["statusLine"]["command"],
        format!("{STATUS} --chain-b64 {chain}")
    );
}

#[test]
fn the_other_keys_of_the_status_line_stay() {
    let settings = planned(ORIGINAL, false);
    let keys: Vec<&String> = settings["statusLine"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["type", "command", "padding"]);
    assert_eq!(settings["statusLine"]["padding"], 0);
}

#[test]
fn a_status_line_of_ours_keeps_the_chain_it_has() {
    let chain = install::b64_encode(FOREIGN_STATUS);
    let old = format!("/home/example-user/old/tokendealer statusline --chain-b64 {chain}");
    let before = json!({"statusLine": {"type": "command", "command": old}});
    let settings = planned(&before.to_string(), false);
    assert_eq!(
        settings["statusLine"]["command"],
        format!("{STATUS} --chain-b64 {chain}")
    );
}

#[test]
fn a_status_line_of_ours_without_a_chain_gets_none() {
    let old = "/home/example-user/old/tokendealer statusline";
    let before = json!({"statusLine": {"type": "command", "command": old}});
    let settings = planned(&before.to_string(), false);
    assert_eq!(settings["statusLine"]["command"], STATUS);
}

#[test]
fn a_status_line_without_a_command_gets_ours_without_a_chain() {
    let before = json!({"statusLine": {"type": "command", "command": "  ", "padding": 2}});
    let settings = planned(&before.to_string(), false);
    assert_eq!(
        settings["statusLine"],
        json!({"type": "command", "command": STATUS, "padding": 2})
    );
}

#[test]
fn planning_twice_gives_the_same_content_the_second_time() {
    for before in [Some(ORIGINAL), None] {
        let home = home_with(before);
        let first = plan(home.path(), false).content;
        write_settings(home.path(), &first);
        assert_eq!(plan(home.path(), false).content, first);
    }
}

#[test]
fn a_file_that_is_already_right_keeps_its_text_to_the_byte() {
    let right: Value = serde_json::from_str(&installed(ORIGINAL)).unwrap();
    // The same settings on one line, which is not how we would write them.
    let on_one_line = right.to_string();
    let home = home_with(Some(&on_one_line));
    assert_eq!(plan(home.path(), false).content, on_one_line);
}

// install_plan: remove

#[test]
fn install_followed_by_remove_gives_back_the_original_settings() {
    let home = home_with(Some(&installed(ORIGINAL)));
    assert_eq!(plan(home.path(), true).content, ORIGINAL);
}

#[test]
fn install_followed_by_remove_gives_back_a_file_of_every_form_byte_for_byte() {
    for original in forms_of(ORIGINAL) {
        let home = home_with(Some(&installed(&original)));
        assert_eq!(plan(home.path(), true).content, original);
    }
}

#[test]
fn removing_leaves_the_other_keys_of_a_status_line_that_had_no_command() {
    let before = "{\n  \"statusLine\": {\n    \"padding\": 3\n  }\n}\n";
    let home = home_with(Some(&installed(before)));
    assert_eq!(plan(home.path(), true).content, before);
}

#[test]
fn removing_takes_our_entry_out_and_leaves_the_entries_of_others() {
    let original: Value = serde_json::from_str(ORIGINAL).unwrap();
    let settings = planned(&installed(ORIGINAL), true);
    assert_eq!(
        settings["hooks"]["SessionStart"],
        original["hooks"]["SessionStart"]
    );
}

#[test]
fn an_event_list_that_removing_empties_is_removed() {
    let settings = planned(&installed(ORIGINAL), true);
    let events: Vec<&String> = settings["hooks"].as_object().unwrap().keys().collect();
    assert_eq!(events, ["PreToolUse", "SessionStart"]);
}

#[test]
fn a_hooks_object_that_removing_empties_is_removed() {
    let settings = planned(&installed("{\"model\":\"example-model\"}"), true);
    assert_eq!(settings, json!({"model": "example-model"}));
}

#[test]
fn our_commands_are_removed_from_every_event() {
    let ours = entry_for("tokendealer hook claude-code");
    let theirs = entry_for("example-guard");
    let before = json!({"hooks": {"Stop": [ours], "PreToolUse": [ours, theirs]}});
    let settings = planned(&before.to_string(), true);
    assert_eq!(settings, json!({"hooks": {"PreToolUse": [theirs]}}));
}

#[test]
fn what_was_empty_before_is_not_tidied_up_by_removing() {
    for before in ["{\"hooks\":{}}", "{\"hooks\":{\"Stop\":[]}}"] {
        let home = home_with(Some(before));
        assert_eq!(plan(home.path(), true).content, before);
    }
}

#[test]
fn removing_gives_the_chained_status_line_command_back() {
    let settings = planned(&installed(ORIGINAL), true);
    assert_eq!(
        settings["statusLine"],
        json!({"type": "command", "command": FOREIGN_STATUS, "padding": 0})
    );
}

#[test]
fn removing_takes_a_status_line_of_ours_without_a_chain_away() {
    let before =
        json!({"statusLine": {"type": "command", "command": STATUS}, "model": "example-model"});
    let settings = planned(&before.to_string(), true);
    assert_eq!(settings, json!({"model": "example-model"}));
}

#[test]
fn removing_leaves_a_file_without_anything_of_ours_as_it_is_to_the_byte() {
    // Four spaces, which is not how we would write the file.
    let before =
        "{\n    \"statusLine\": {\"type\": \"command\", \"command\": \"example-status\"}\n}";
    let home = home_with(Some(before));
    assert_eq!(plan(home.path(), true).content, before);
}

#[test]
fn removing_keeps_the_order_of_the_other_keys() {
    let before = json!({
        "hooks": {"SessionStart": [entry_for(HOOK)]},
        "statusLine": {"type": "command", "command": STATUS},
        "model": "example-model",
        "permissions": {},
        "env": {},
    });
    let settings = planned(&before.to_string(), true);
    let keys: Vec<&String> = settings.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["model", "permissions", "env"]);
}

#[test]
fn there_is_no_plan_to_remove_from_a_file_that_is_not_there() {
    let home = home_with(None);
    assert_eq!(plans(home.path(), true).unwrap(), []);
}

#[test]
fn removing_leaves_alone_what_is_no_entry_of_ours() {
    // An event whose value is no list, and a list entry without hooks.
    let before = "{\n  \"hooks\": {\n    \"Stop\": \"example\",\n    \"SessionStart\": [\n      {\n        \"matcher\": \"example\"\n      }\n    ]\n  }\n}\n";
    let home = home_with(Some(before));
    assert_eq!(plan(home.path(), true).content, before);
}
