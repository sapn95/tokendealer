//! What a pot may pass to its client and where it may live.

use super::*;

#[test]
fn read_tools_take_one_named_mcp_tool_each_and_only_on_a_kiro_pot() {
    let pot = |client: &str, tools: &str| {
        format!(
            "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"/srv/work/*\"]\n\
                 [[pot]]\nid = \"p\"\nclient = \"{client}\"\nprofiles = [\"work\"]\n\
                 read_tools = [{tools}]\n"
        )
    };
    let ok = Config::parse(&pot("kiro", "\"@example-tracker/get_issue\"")).unwrap();
    assert_eq!(ok.pots[0].read_tools, ["@example-tracker/get_issue"]);
    let bad_entries = [
        "\"@example-tracker\"",
        "\"@example-tracker/*\"",
        "\"jira_get_issue\"",
        "\"@a/b,c\"",
        "\"@a/ b\"",
        "\"@a/\"",
        "\"@/b\"",
        "\"@a/b/c\"",
        "\"@a/b=c\"",
        "\"\"",
        "\"@a/é\"",
        "\"@a/b\\n\"",
    ];
    for bad in bad_entries {
        let error = Config::parse(&pot("kiro", bad)).unwrap_err().to_string();
        assert!(error.contains("read_tools has"), "{bad}: {error}");
    }
    let with_args = |args: &str| {
        pot("kiro", "\"@example-tracker/get_issue\"")
            .replace("read_tools", &format!("args = [{args}]\nread_tools"))
    };
    for flag in [
        "\"--v3\"",
        "\"--agent-engine=v3\"",
        "\"--trust-all-tools\"",
        "\"--trust-tools=fs_write\"",
    ] {
        let error = Config::parse(&with_args(flag)).unwrap_err().to_string();
        assert!(error.contains("args has"), "{flag}: {error}");
    }
    assert!(Config::parse(&with_args("\"--agent\", \"example\"")).is_ok());
    let error = Config::parse(&pot("copilot", "\"@example-tracker/get_issue\""))
        .unwrap_err()
        .to_string();
    assert!(error.contains("only a kiro pot takes it"), "{error}");
}

/// A configuration with one pot of `client` for the profile `work`, with
/// these lines of its own.
fn one_pot(client: &str, lines: &str) -> String {
    format!(
        "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"/srv/work/*\"]\n\
             [[pot]]\nid = \"p\"\nclient = \"{client}\"\nprofiles = [\"work\"]\n{lines}\n"
    )
}

/// The refusal of a pot of `client` whose `args` are these TOML strings.
fn args_refusal(client: &str, args: &str) -> String {
    let text = one_pot(client, &format!("args = [{args}]"));
    Config::parse(&text).unwrap_err().to_string()
}

/// Whether a pot of `client` with these `args` is accepted.
fn args_accepted(client: &str, args: &str) -> bool {
    Config::parse(&one_pot(client, &format!("args = [{args}]"))).is_ok()
}

#[test]
fn a_claude_code_pot_may_only_pass_a_model_a_fallback_model_and_a_settings_file() {
    for flag in [
        "--dangerously-skip-permissions",
        "--permission-mode",
        "--allowedTools",
        "--add-dir",
        "--mcp-config",
        "--plugin-dir",
        "--agents",
        "--permission-prompt-tool",
    ] {
        let error = args_refusal("claude-code", &format!("\"{flag}\", \"x\""));
        let expected = format!("args has the flag \"{flag}\"; args may only carry");
        assert!(error.contains(&expected), "{flag}: {error}");
    }
    let error = args_refusal("claude-code", "\"--permission-mode=bypassPermissions\"");
    assert!(error.contains("the flag \"--permission-mode\";"), "{error}");
    assert!(!error.contains("bypassPermissions"), "{error}");
    assert!(args_accepted(
        "claude-code",
        "\"--model\", \"example-model\", \"--fallback-model=example-small\", \
             \"--settings\", \"~/example.json\""
    ));
}

#[test]
fn claude_code_settings_from_a_relative_path_are_refused() {
    let pot = |path: &str| {
        format!(
            "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"/srv/work/*\"]\n\
                 [[pot]]\nid = \"p\"\nclient = \"claude-code\"\nprofiles = [\"work\"]\n\
                 args = [\"--settings\", \"{path}\"]\n"
        )
    };
    for relative in ["settings.json", "./settings.json", "../x/settings.json"] {
        let error = Config::parse(&pot(relative)).unwrap_err().to_string();
        assert!(error.contains("relative path"), "{relative}: {error}");
    }
    assert!(Config::parse(&pot("~/.claude/settings.work.json")).is_ok());
}

#[test]
fn claude_code_settings_after_an_equals_sign_may_not_start_at_the_home_directory() {
    // `~` is expanded in a separate argument only, so the joined form would
    // reach the client as a path that starts with a literal `~`.
    let error = args_refusal("claude-code", "\"--settings=~/example.json\"");
    assert!(error.contains("two entries"), "{error}");
    // An absolute path in the joined form is fine; what counts as absolute
    // depends on the system.
    let absolute = if cfg!(windows) {
        "C:\\\\srv\\\\example.json"
    } else {
        "/srv/example.json"
    };
    assert!(args_accepted(
        "claude-code",
        &format!("\"--settings={absolute}\", \"--settings\", \"~/example.json\"")
    ));
}

#[test]
fn claude_code_settings_given_as_inline_json_are_refused() {
    for args in [
        "\"--settings\", \"{\\\"permissions\\\": {}}\"",
        "\"--settings={}\"",
        "\"--settings\", \" {}\"",
    ] {
        let error = args_refusal("claude-code", args);
        assert!(error.contains("inline JSON"), "{args}: {error}");
    }
}

#[test]
fn a_copilot_pot_may_only_pass_a_model_and_an_agent() {
    for flag in [
        "--add-dir",
        "--additional-mcp-config",
        "--plugin-dir",
        "--allow-all-urls",
        "--allow-url=example.com",
        "--available-tools=shell",
        "--no-sandbox",
        "--trust-folder",
        "--enable-all-github-mcp-tools",
        "--mode=autopilot",
        "--config-dir",
        "--allow-all-tools",
        "--yolo",
    ] {
        let error = args_refusal("copilot", &format!("\"{flag}\""));
        assert!(error.contains("args has the flag"), "{flag}: {error}");
    }
    assert!(args_accepted(
        "copilot",
        "\"--model\", \"example-model\", \"--agent=example\""
    ));
}

#[test]
fn a_kiro_pot_may_only_pass_an_agent_and_a_model() {
    for flag in ["-a", "--trust-all-tools", "--v3", "--agent-engine=v3", "-m"] {
        let error = args_refusal("kiro", &format!("\"{flag}\""));
        assert!(error.contains("args has the flag"), "{flag}: {error}");
    }
    assert!(args_accepted(
        "kiro",
        "\"--agent\", \"~/agents/example.json\", \"--model=auto\""
    ));
}

#[test]
fn a_flag_of_args_needs_a_value_that_is_no_flag() {
    for args in [
        "\"--model\"",
        "\"--model=\"",
        "\"--model\", \"--agent\", \"x\"",
        "\"--model\", \"-a\"",
        "\"--model=-a\"",
    ] {
        let error = args_refusal("kiro", args);
        assert!(error.contains("without a value"), "{args}: {error}");
    }
}

#[test]
fn a_word_in_args_that_is_no_value_of_a_flag_is_refused() {
    for args in ["\"example\"", "\"--model\", \"auto\", \"example\""] {
        let error = args_refusal("kiro", args);
        assert!(
            error.contains("which is no value of a flag before it"),
            "{args}: {error}"
        );
    }
    assert!(args_accepted("kiro", ""));
}

#[test]
fn a_pot_may_not_set_or_pass_a_variable_that_lifts_a_mode_or_names_a_session() {
    let lines = [
        "env = { COPILOT_ALLOW_ALL = \"true\" }",
        "env = { copilot_allow_all = \"true\" }",
        "when_env = { COPILOT_ALLOW_ALL = \"true\" }",
        "env_pass = [\"COPILOT_ALLOW_ALL\"]",
        "env_pass = [\"COPILOT_*\"]",
        "env_pass = [\"COPILOT_AGENT_SESSION_ID\"]",
        "env_pass = [\"CLAUDE_CODE_SESSION_ID\"]",
        "env_pass = [\"CLAUDE_CODE_*\"]",
        "env_pass = [\"claude_pid\"]",
        "env = { KIRO_SESSION_ID = \"example\" }",
        "env_pass = [\"KIRO_*\"]",
    ];
    for line in lines {
        let error = Config::parse(&one_pot("kiro", line))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("a handed-over task always starts without it"),
            "{line}: {error}"
        );
    }
    for line in [
        "env_pass = [\"COPILOT_ALLOW\"]",
        "env_pass = [\"KIRO_SESSION_IDS\"]",
        "env = { CLAUDE_CODE_SESSION = \"x\" }",
    ] {
        assert!(Config::parse(&one_pot("kiro", line)).is_ok(), "{line}");
    }
}

#[test]
fn a_pot_home_that_is_not_absolute_is_refused() {
    for home in [
        "example-home",
        ".claude-work",
        "~example-user/.claude",
        "./x",
    ] {
        let text = one_pot("claude-code", &format!("home = \"{home}\""));
        let error = Config::parse(&text).unwrap_err().to_string();
        assert!(
            error.contains("which is not an absolute path"),
            "{home}: {error}"
        );
    }
    let absolute = if cfg!(windows) {
        "C:\\\\Users\\\\example-user\\\\.claude-work"
    } else {
        "/srv/example/.claude-work"
    };
    for home in ["~", "~/.claude-work", absolute] {
        let text = one_pot("claude-code", &format!("home = \"{home}\""));
        assert!(Config::parse(&text).is_ok(), "{home}");
    }
    // `~\` names the home directory on Windows only; elsewhere the
    // backslash is part of a name and the path would be relative.
    let text = one_pot("claude-code", "home = \"~\\\\.claude-work\"");
    assert_eq!(Config::parse(&text).is_ok(), cfg!(windows));
}
