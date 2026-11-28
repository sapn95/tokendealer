
use std::fs;

use tempfile::TempDir;

use super::*;
use crate::store::Store;

/// The moment the tests look at a reading: before every reset time in the
/// fixtures, so that no window counts as started afresh.
const NOW: Unix = 1_795_800_000;

/// A session id as the client makes them up.
const SESSION: &str = "0a1b2c3d-0000-4000-8000-000000000001";

/// The home directory of the machine the fixtures describe.
const HOME: &str = "/home/example-user";

/// The directory the session in the fixtures works in.
const PROJECT: &str = "/home/example-user/src/example";

/// What the user typed. It must never show up anywhere.
const PROMPT: &str = "Example prompt text";

/// Where tokendealer is installed on the machine of the fixtures.
const EXE: &str = "/opt/example/bin/tokendealer";

/// The hook command `install` writes for [`EXE`].
const HOOK: &str = "/opt/example/bin/tokendealer hook claude-code";

/// The status line command `install` writes for [`EXE`], without a chain.
const STATUS: &str = "/opt/example/bin/tokendealer statusline";

/// A status line command of the user's own.
const FOREIGN_STATUS: &str = "/home/example-user/bin/example-status.sh --short";

/// A settings file with hooks and a status line of other tools, in the
/// layout `install` writes, so that a text can be compared with it.
const ORIGINAL: &str = r#"{
  "model": "example-model",
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "/home/example-user/bin/example-guard.sh"
          }
        ]
      }
    ],
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/home/example-user/bin/example-greeting.sh",
            "timeout": 10
          }
        ]
      }
    ]
  },
  "statusLine": {
    "type": "command",
    "command": "/home/example-user/bin/example-status.sh --short",
    "padding": 0
  },
  "permissions": {
    "allow": [
      "Bash(ls:*)"
    ]
  }
}
"#;

/// What `install` writes where there was no settings file.
const NEW_FILE: &str = r#"{
  "hooks": {
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/opt/example/bin/tokendealer hook claude-code",
            "timeout": 5
          }
        ]
      }
    ],
    "UserPromptSubmit": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "/opt/example/bin/tokendealer hook claude-code",
            "timeout": 5
          }
        ]
      }
    ]
  },
  "statusLine": {
    "type": "command",
    "command": "/opt/example/bin/tokendealer statusline"
  }
}
"#;

// Fixtures

/// A configuration with the profiles `work` and `private` and these pots,
/// written as TOML.
fn config(pots: &str) -> Config {
    let profiles = "version = 1\n[[profile]]\nname = \"work\"\n[[profile]]\nname = \"private\"\n";
    Config::parse(&format!("{profiles}{pots}")).unwrap()
}

/// The TOML of one pot of the profile `work`, with further keys in `more`.
fn pot_toml(id: &str, client: &str, more: &str) -> String {
    format!("[[pot]]\nid = \"{id}\"\nclient = \"{client}\"\nprofiles = [\"work\"]\n{more}\n")
}

/// A Claude Code pot with further keys in `more`, as the configuration
/// reads it.
fn pot(more: &str) -> Pot {
    config(&pot_toml("claude-work", "claude-code", more))
        .pots
        .remove(0)
}

/// The environment of a session: `CLAUDE_CONFIG_DIR` with this value, or
/// without the variable.
fn env_with(config_dir: Option<&str>) -> impl Fn(&str) -> Option<String> + use<> {
    let config_dir = config_dir.map(str::to_string);
    move |name| config_dir.clone().filter(|_| name == "CLAUDE_CONFIG_DIR")
}

/// A hook payload as the client sends it for a prompt.
fn prompt_payload() -> Value {
    json!({
        "session_id": SESSION,
        "transcript_path": "/home/example-user/.claude/projects/example/0a1b2c3d.jsonl",
        "cwd": PROJECT,
        "permission_mode": "default",
        "hook_event_name": "UserPromptSubmit",
        "prompt": PROMPT,
    })
}

/// A hook payload for the event of this name, without a prompt.
fn payload_named(event: &str) -> String {
    let mut payload = prompt_payload();
    payload["hook_event_name"] = Value::from(event);
    payload.as_object_mut().unwrap().shift_remove("prompt");
    payload.to_string()
}

/// The message of the client error that `result` must be.
fn client_error(result: Result<Event>) -> String {
    match result {
        Err(Error::Client(message)) => message,
        other => panic!("expected a client error, got {other:?}"),
    }
}

/// An event of this kind in the session of the fixtures.
fn event(kind: EventKind) -> Event {
    Event {
        client: ClientKind::ClaudeCode,
        kind,
        session_id: Some(SESSION.to_string()),
        cwd: Some(PathBuf::from(PROJECT)),
    }
}

/// A decision with this refusal and this context.
fn decision(block: Option<&str>, context: Option<&str>) -> Decision {
    Decision {
        block: block.map(str::to_string),
        context: context.map(str::to_string),
    }
}

/// What the adapter writes to standard output for a decision on an event.
fn stdout(kind: EventKind, decision: &Decision) -> String {
    Claude.render(&event(kind), decision).stdout
}

/// Every kind of event there is.
const KINDS: [EventKind; 6] = [
    EventKind::SessionStart,
    EventKind::PromptSubmit,
    EventKind::PreToolUse,
    EventKind::Stop,
    EventKind::SessionEnd,
    EventKind::Other,
];

/// The status line JSON of a subscription account with these limits.
fn status_json(rate_limits: Value) -> Value {
    json!({
        "hook_event_name": "Status",
        "session_id": SESSION,
        "cwd": PROJECT,
        "model": {"id": "example-model", "display_name": "Example"},
        "workspace": {"current_dir": PROJECT, "project_dir": PROJECT},
        "version": "2.1.0",
        "rate_limits": rate_limits,
    })
}

/// The limits of an account that has used a third of its five hours, most
/// of its week and a little of one model's week.
fn usual_limits() -> Value {
    json!({
        "five_hour": {"used_percentage": 34.5, "resets_at": 1_795_830_000},
        "seven_day": {"used_percentage": 61, "resets_at": 1_796_200_000},
        "seven_day_opus": {"used_percentage": 10, "resets_at": 1_796_200_000},
    })
}

/// What the status line with these limits is read as.
fn parsed(rate_limits: Value) -> StatusInput {
    parse_statusline(&status_json(rate_limits).to_string())
}

/// An input in which nothing was found.
fn empty_input() -> StatusInput {
    StatusInput {
        session_id: None,
        cwd: None,
        windows: Vec::new(),
        extras: Vec::new(),
    }
}

/// The names of the windows of an input, in their order.
fn window_names(input: &StatusInput) -> Vec<&str> {
    input.windows.iter().map(|w| w.name.as_str()).collect()
}

/// Text split into the arguments it lists.
fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

/// The arguments of a read task, as the contract lists them.
const READ_ARGS: &str = "-p --output-format text --restricted --safe-mode --strict-mcp-config \
        --permission-prompts none --permission-mode manual --tools Read,Grep,Glob";

/// The settings file of the default client directory below `home`.
fn settings_path(home: &Path) -> PathBuf {
    home.join(".claude").join("settings.json")
}

/// A home directory whose default client directory holds this settings
/// file, or none.
fn home_with(settings: Option<&str>) -> TempDir {
    let home = TempDir::new().unwrap();
    if let Some(text) = settings {
        write_settings(home.path(), text);
    }
    home
}

/// Write the settings file of the default client directory below `home`.
fn write_settings(home: &Path, text: &str) {
    let path = settings_path(home);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// The plans for a machine without configured Claude pots.
fn plans(home: &Path, remove: bool) -> Result<Vec<FilePlan>> {
    Claude.install_plan(&config(""), Path::new(EXE), home, remove)
}

/// The one plan for the default client directory below `home`.
fn plan(home: &Path, remove: bool) -> FilePlan {
    let mut plans = plans(home, remove).unwrap();
    assert_eq!(plans.len(), 1);
    plans.remove(0)
}

/// The settings a plan for this file would write, as JSON.
fn planned(settings: &str, remove: bool) -> Value {
    let home = home_with(Some(settings));
    serde_json::from_str(&plan(home.path(), remove).content).unwrap()
}

/// The settings file after `install` was applied to this one.
fn installed(settings: &str) -> String {
    let home = home_with(Some(settings));
    plan(home.path(), false).content
}

/// The hook entry `install` writes for a command.
fn entry_for(command: &str) -> Value {
    json!({"hooks": [{"type": "command", "command": command, "timeout": 5}]})
}

/// `text`, which is indented by two spaces a level, indented by `unit`
/// a level instead.
fn indented_by(text: &str, unit: &str) -> String {
    let line = |line: &str| {
        let body = line.trim_start_matches(' ');
        let depth = (line.len() - body.len()) / 2;
        format!("{}{body}", unit.repeat(depth))
    };
    text.split_inclusive('\n').map(line).collect()
}

/// `text` with the line ends Windows editors write.
fn with_crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

/// `text` in every form `install` keeps: indented by two spaces, four
/// spaces and tabs, each with both line ends, each with and without a
/// final newline.
fn forms_of(text: &str) -> Vec<String> {
    let mut forms = Vec::new();
    for unit in ["  ", "    ", "\t"] {
        let indented = indented_by(text, unit);
        for ended in [indented.clone(), indented.trim_end().to_string()] {
            forms.extend([with_crlf(&ended), ended]);
        }
    }
    forms
}

/// The message of the configuration error that `result` must be.
fn config_error(result: Result<Vec<FilePlan>>) -> String {
    match result {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    }
}

// parse_event

#[test]
fn a_prompt_payload_becomes_a_prompt_event_with_its_session_and_directory() {
    let parsed = Claude.parse_event(None, &prompt_payload().to_string());
    assert_eq!(parsed.unwrap(), event(EventKind::PromptSubmit));
}

#[test]
fn a_session_start_payload_becomes_a_session_start_event() {
    let mut payload: Value = serde_json::from_str(&payload_named("SessionStart")).unwrap();
    payload["source"] = Value::from("startup");
    let parsed = Claude.parse_event(None, &payload.to_string());
    assert_eq!(parsed.unwrap(), event(EventKind::SessionStart));
}

#[test]
fn every_event_name_the_client_documents_has_its_own_kind() {
    let kinds = [
        ("SessionStart", EventKind::SessionStart),
        ("UserPromptSubmit", EventKind::PromptSubmit),
        ("PreToolUse", EventKind::PreToolUse),
        ("Stop", EventKind::Stop),
        ("SessionEnd", EventKind::SessionEnd),
    ];
    for (name, kind) in kinds {
        let parsed = Claude.parse_event(None, &payload_named(name)).unwrap();
        assert_eq!(parsed.kind, kind, "{name}");
    }
}

#[test]
fn an_event_name_that_is_not_acted_on_is_other() {
    for name in ["PostToolUse", "Notification", "sessionstart"] {
        let parsed = Claude.parse_event(None, &payload_named(name)).unwrap();
        assert_eq!(parsed.kind, EventKind::Other, "{name}");
    }
}

#[test]
fn the_event_name_in_the_payload_wins_over_the_argument() {
    let parsed = Claude.parse_event(Some("Stop"), &payload_named("SessionStart"));
    assert_eq!(parsed.unwrap().kind, EventKind::SessionStart);
}

#[test]
fn the_argument_names_the_event_when_the_payload_does_not() {
    let payload = json!({"session_id": SESSION, "cwd": PROJECT}).to_string();
    let parsed = Claude.parse_event(Some("SessionEnd"), &payload);
    assert_eq!(parsed.unwrap().kind, EventKind::SessionEnd);
}

#[test]
fn an_event_that_nothing_names_is_other() {
    let payload = json!({"session_id": SESSION, "cwd": PROJECT}).to_string();
    let parsed = Claude.parse_event(None, &payload);
    assert_eq!(parsed.unwrap().kind, EventKind::Other);
}

#[test]
fn a_member_of_the_wrong_type_counts_as_absent() {
    let payload = json!({
        "session_id": 7,
        "cwd": ["/home/example-user"],
        "hook_event_name": {"name": "Stop"},
    });
    let parsed = Claude.parse_event(Some("PreToolUse"), &payload.to_string());
    let expected = Event {
        session_id: None,
        cwd: None,
        ..event(EventKind::PreToolUse)
    };
    assert_eq!(parsed.unwrap(), expected);
}

#[test]
fn a_member_that_is_null_counts_as_absent() {
    let payload = json!({"session_id": null, "cwd": null, "hook_event_name": null});
    let parsed = Claude.parse_event(Some("Stop"), &payload.to_string());
    let expected = Event {
        session_id: None,
        cwd: None,
        ..event(EventKind::Stop)
    };
    assert_eq!(parsed.unwrap(), expected);
}

#[test]
fn a_member_that_is_empty_text_counts_as_absent() {
    let payload = json!({"session_id": "", "cwd": "", "hook_event_name": ""});
    let parsed = Claude.parse_event(Some("Stop"), &payload.to_string());
    let expected = Event {
        session_id: None,
        cwd: None,
        ..event(EventKind::Stop)
    };
    assert_eq!(parsed.unwrap(), expected);
}

#[test]
fn an_empty_object_is_an_event_about_which_nothing_is_known() {
    let expected = Event {
        session_id: None,
        cwd: None,
        ..event(EventKind::Other)
    };
    assert_eq!(Claude.parse_event(None, " {} ").unwrap(), expected);
}

#[test]
fn a_json_array_is_not_a_hook_payload() {
    // Three texts in a row are what a struct of three texts is made of,
    // so only the rule about the object can refuse this.
    let payload = json!([SESSION, PROJECT, "Stop"]).to_string();
    let error = Claude.parse_event(None, &payload).unwrap_err();
    assert_eq!(error.exit_code(), 5);
}

#[test]
fn text_that_does_not_start_an_object_is_a_client_error() {
    for payload in ["", "not json", "42", "\"Stop\"", "null"] {
        client_error(Claude.parse_event(Some("Stop"), payload));
    }
}

#[test]
fn an_object_that_is_not_valid_json_is_a_client_error() {
    for payload in ["{", "{\"session_id\":", "{} trailing", "{session_id}"] {
        client_error(Claude.parse_event(Some("Stop"), payload));
    }
}

#[test]
fn the_debug_form_of_an_event_does_not_hold_the_prompt() {
    let parsed = Claude.parse_event(None, &prompt_payload().to_string());
    assert!(!format!("{:?}", parsed.unwrap()).contains(PROMPT));
}

#[test]
fn no_error_holds_the_text_of_the_prompt() {
    let whole = prompt_payload().to_string();
    let cut_off = whole.trim_end_matches('}');
    let payloads = [
        json!(PROMPT).to_string(),
        json!([PROMPT]).to_string(),
        cut_off.to_string(),
        format!("{whole}{PROMPT}"),
        format!("{{\"prompt\":{PROMPT}}}"),
    ];
    for payload in payloads {
        let error = Claude.parse_event(None, &payload).unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(PROMPT), "{shown}");
    }
}

// can_block and render

#[test]
fn prompts_and_tool_calls_can_be_refused_and_nothing_else() {
    let refusable: Vec<EventKind> = KINDS
        .into_iter()
        .filter(|kind| Claude.can_block(*kind))
        .collect();
    assert_eq!(refusable, [EventKind::PromptSubmit, EventKind::PreToolUse]);
}

#[test]
fn a_decision_that_changes_nothing_is_empty_output_and_exit_code_zero() {
    for kind in KINDS {
        let output = Claude.render(&event(kind), &Decision::nothing());
        assert_eq!(output, HookOutput::default(), "{kind:?}");
    }
}

#[test]
fn context_on_session_start_is_additional_context() {
    let said = decision(None, Some("Example context"));
    assert_eq!(
        stdout(EventKind::SessionStart, &said),
        r#"{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"Example context"}}"#
    );
}

#[test]
fn context_on_a_prompt_is_additional_context() {
    let said = decision(None, Some("Example context"));
    assert_eq!(
        stdout(EventKind::PromptSubmit, &said),
        r#"{"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":"Example context"}}"#
    );
}

#[test]
fn a_block_on_a_prompt_is_a_block_decision_with_its_reason() {
    let refused = decision(Some("Example reason"), None);
    assert_eq!(
        stdout(EventKind::PromptSubmit, &refused),
        r#"{"decision":"block","reason":"Example reason"}"#
    );
}

#[test]
fn a_block_on_a_prompt_wins_over_context_given_with_it() {
    let both = decision(Some("Example reason"), Some("Example context"));
    let refused = decision(Some("Example reason"), None);
    assert_eq!(
        stdout(EventKind::PromptSubmit, &both),
        stdout(EventKind::PromptSubmit, &refused)
    );
}

#[test]
fn a_block_on_a_tool_call_is_a_denied_permission() {
    let refused = decision(Some("Example reason"), None);
    assert_eq!(
        stdout(EventKind::PreToolUse, &refused),
        r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"Example reason"}}"#
    );
}

#[test]
fn context_for_a_tool_call_is_dropped() {
    let said = decision(None, Some("Example context"));
    assert_eq!(stdout(EventKind::PreToolUse, &said), "");
}

#[test]
fn a_block_on_a_tool_call_drops_context_given_with_it() {
    let both = decision(Some("Example reason"), Some("Example context"));
    let refused = decision(Some("Example reason"), None);
    assert_eq!(
        stdout(EventKind::PreToolUse, &both),
        stdout(EventKind::PreToolUse, &refused)
    );
}

#[test]
fn a_block_on_session_start_is_said_as_context() {
    let refused = decision(Some("Example reason"), None);
    let said = decision(None, Some("Example reason"));
    assert_eq!(
        stdout(EventKind::SessionStart, &refused),
        stdout(EventKind::SessionStart, &said)
    );
}

#[test]
fn a_block_on_session_start_stands_on_a_line_before_context_given_with_it() {
    let both = decision(Some("Example reason"), Some("Example context"));
    let said = decision(None, Some("Example reason\nExample context"));
    assert_eq!(
        stdout(EventKind::SessionStart, &both),
        stdout(EventKind::SessionStart, &said)
    );
}

#[test]
fn an_event_that_takes_no_answer_gets_none_whatever_the_decision() {
    let both = decision(Some("Example reason"), Some("Example context"));
    for kind in [EventKind::Stop, EventKind::SessionEnd, EventKind::Other] {
        let output = Claude.render(&event(kind), &both);
        assert_eq!(output, HookOutput::default(), "{kind:?}");
    }
}

#[test]
fn every_answer_exits_with_code_zero_and_writes_no_error() {
    let both = decision(Some("Example reason"), Some("Example context"));
    for kind in KINDS {
        let output = Claude.render(&event(kind), &both);
        assert_eq!((output.exit, output.stderr.as_str()), (0, ""), "{kind:?}");
    }
}

#[test]
fn an_answer_is_valid_json_whatever_the_text_holds() {
    let text = "a \"quoted\" word, a back\\slash,\na new line and a tab\t</script>";
    let both = decision(Some(text), Some(text));
    let pointers = [
        (
            EventKind::SessionStart,
            "/hookSpecificOutput/additionalContext",
            format!("{text}\n{text}"),
        ),
        (EventKind::PromptSubmit, "/reason", text.to_string()),
        (
            EventKind::PreToolUse,
            "/hookSpecificOutput/permissionDecisionReason",
            text.to_string(),
        ),
    ];
    for (kind, pointer, expected) in pointers {
        let answer: Value = serde_json::from_str(&stdout(kind, &both)).unwrap();
        assert_eq!(answer.pointer(pointer), Some(&Value::from(expected)));
    }
}

// parse_statusline

#[test]
fn the_five_hour_member_becomes_the_window_5h() {
    let expected = Window {
        name: "5h".to_string(),
        used: 34.5 / 100.0,
        resets_at: Some(1_795_830_000),
        length_secs: Some(18_000),
        detail: None,
    };
    assert_eq!(parsed(usual_limits()).windows.first(), Some(&expected));
}

#[test]
fn the_seven_day_member_becomes_the_window_7d() {
    let expected = Window {
        name: "7d".to_string(),
        used: 61.0 / 100.0,
        resets_at: Some(1_796_200_000),
        length_secs: Some(604_800),
        detail: None,
    };
    assert_eq!(parsed(usual_limits()).windows.get(1), Some(&expected));
}

#[test]
fn the_windows_come_as_5h_then_7d_whatever_order_the_client_wrote() {
    let limits = json!({
        "seven_day": {"used_percentage": 61},
        "five_hour": {"used_percentage": 34.5},
    });
    assert_eq!(window_names(&parsed(limits)), ["5h", "7d"]);
}

#[test]
fn any_other_member_with_a_share_is_an_extra_and_not_a_window() {
    let input = parsed(usual_limits());
    assert_eq!(window_names(&input), ["5h", "7d"]);
    assert_eq!(input.extras, [("seven_day_opus".to_string(), 10.0 / 100.0)]);
}

#[test]
fn extras_are_sorted_by_name() {
    let limits = json!({
        "seven_day_sonnet": {"used_percentage": 25},
        "seven_day_opus": {"used_percentage": 100},
        "example_window": {"used_percentage": 5},
    });
    let names: Vec<String> = parsed(limits).extras.into_iter().map(|e| e.0).collect();
    assert_eq!(
        names,
        ["example_window", "seven_day_opus", "seven_day_sonnet"]
    );
}

#[test]
fn the_session_id_of_the_status_line_is_kept() {
    let input = parsed(usual_limits());
    assert_eq!(input.session_id.as_deref(), Some(SESSION));
}

#[test]
fn the_session_directory_is_the_one_of_the_workspace_rather_than_cwd() {
    let mut status = status_json(usual_limits());
    status["workspace"]["current_dir"] = Value::from("/home/example-user/src/example/docs");
    let input = parse_statusline(&status.to_string());
    let expected = PathBuf::from("/home/example-user/src/example/docs");
    assert_eq!(input.cwd, Some(expected));
}

#[test]
fn without_a_workspace_directory_cwd_is_the_session_directory() {
    let mut status = status_json(usual_limits());
    status["workspace"] = json!({"project_dir": "/home/example-user/src"});
    let input = parse_statusline(&status.to_string());
    assert_eq!(input.cwd, Some(PathBuf::from(PROJECT)));
}

#[test]
fn a_status_line_without_rate_limits_has_neither_window_nor_extra() {
    let mut status = status_json(Value::Null);
    status.as_object_mut().unwrap().shift_remove("rate_limits");
    let expected = StatusInput {
        session_id: Some(SESSION.to_string()),
        cwd: Some(PathBuf::from(PROJECT)),
        ..empty_input()
    };
    assert_eq!(parse_statusline(&status.to_string()), expected);
}

#[test]
fn rate_limits_of_another_shape_give_neither_window_nor_extra() {
    let shapes = [json!(null), json!([]), json!("five_hour"), json!(34.5)];
    for shape in shapes {
        let input = parsed(shape.clone());
        assert_eq!((input.windows.len(), input.extras.len()), (0, 0), "{shape}");
    }
}

#[test]
fn a_member_that_is_null_is_skipped() {
    let limits = json!({
        "five_hour": null,
        "seven_day": {"used_percentage": 61},
        "seven_day_opus": null,
    });
    let input = parsed(limits);
    assert_eq!(window_names(&input), ["7d"]);
    assert_eq!(input.extras, []);
}

#[test]
fn a_member_without_a_numeric_percentage_is_skipped() {
    let limits = json!({
        "five_hour": {"used_percentage": "34.5"},
        "seven_day": {"resets_at": 1_796_200_000},
        "seven_day_opus": {"used_percentage": true},
        "seven_day_sonnet": 25,
    });
    let input = parsed(limits);
    assert_eq!((input.windows.len(), input.extras.len()), (0, 0));
}

#[test]
fn a_reset_time_that_is_not_a_number_is_left_out_and_the_window_stays() {
    let limits = json!({
        "five_hour": {"used_percentage": 34.5, "resets_at": "2026-11-28T12:00:00Z"},
        "seven_day": {"used_percentage": 61},
    });
    let resets: Vec<Option<Unix>> = parsed(limits).windows.iter().map(|w| w.resets_at).collect();
    assert_eq!(resets, [None, None]);
}

#[test]
fn a_reset_time_with_a_fraction_is_cut_to_its_second() {
    let limits = json!({"five_hour": {"used_percentage": 34.5, "resets_at": 1_795_830_000.75}});
    let window = parsed(limits).windows.remove(0);
    assert_eq!(window.resets_at, Some(1_795_830_000));
}

#[test]
fn a_reset_time_no_clock_can_hold_is_left_out() {
    let limits = json!({"five_hour": {"used_percentage": 34.5, "resets_at": 1e30}});
    let window = parsed(limits).windows.remove(0);
    assert_eq!(window.resets_at, None);
}

#[test]
fn text_that_is_not_a_json_object_gives_an_input_with_nothing_in_it() {
    for payload in ["", "not json", "[]", "42", "null", "\"five_hour\"", "{"] {
        assert_eq!(parse_statusline(payload), empty_input(), "{payload}");
    }
}

#[test]
fn a_session_id_and_a_directory_of_the_wrong_type_count_as_absent() {
    let status = json!({
        "session_id": 7,
        "cwd": {"dir": PROJECT},
        "workspace": "/home/example-user",
    });
    assert_eq!(parse_statusline(&status.to_string()), empty_input());
}

#[test]
fn a_session_id_and_a_directory_that_are_empty_count_as_absent() {
    let status = json!({"session_id": "", "cwd": "", "workspace": {"current_dir": ""}});
    assert_eq!(parse_statusline(&status.to_string()), empty_input());
}

#[test]
fn an_empty_workspace_directory_gives_way_to_cwd() {
    let mut status = status_json(usual_limits());
    status["workspace"]["current_dir"] = Value::from("");
    let input = parse_statusline(&status.to_string());
    assert_eq!(input.cwd, Some(PathBuf::from(PROJECT)));
}

#[test]
fn at_most_eight_extras_are_kept_the_first_by_name() {
    let mut limits = Map::new();
    // Written last name first, so that neither the order of the file nor
    // the cut can stand in for the sorting.
    for number in (0..12).rev() {
        limits.insert(
            format!("example_{number:02}"),
            json!({"used_percentage": 1}),
        );
    }
    let names: Vec<String> = parsed(Value::Object(limits))
        .extras
        .into_iter()
        .map(|extra| extra.0)
        .collect();
    let expected: Vec<String> = (0..8)
        .map(|number| format!("example_{number:02}"))
        .collect();
    assert_eq!(names, expected);
}

#[test]
fn an_extra_whose_name_is_too_long_to_show_is_skipped() {
    let (fits, too_long) = ("a".repeat(40), "b".repeat(41));
    let mut limits = Map::new();
    limits.insert(fits.clone(), json!({"used_percentage": 1}));
    limits.insert(too_long, json!({"used_percentage": 2}));
    assert_eq!(parsed(Value::Object(limits)).extras, [(fits, 1.0 / 100.0)]);
}

#[test]
fn an_extra_without_a_name_is_skipped() {
    let limits = json!({"": {"used_percentage": 50}});
    assert_eq!(parsed(limits).extras, []);
}

// reading

#[test]
fn a_reading_names_its_pot_its_time_and_the_status_line_as_its_source() {
    let reading = reading(&pot(""), &parsed(usual_limits()), NOW).unwrap();
    assert_eq!(
        (
            reading.pot.as_str(),
            reading.observed_at,
            reading.source.as_str()
        ),
        ("claude-work", NOW, "claude-statusline")
    );
}

#[test]
fn a_reading_from_the_status_line_is_not_an_estimate() {
    let reading = reading(&pot(""), &parsed(usual_limits()), NOW).unwrap();
    assert!(!reading.estimate);
}

#[test]
fn the_windows_of_a_reading_are_the_parsed_ones() {
    let input = parsed(usual_limits());
    let reading = reading(&pot(""), &input, NOW).unwrap();
    assert_eq!(reading.windows, input.windows);
}

#[test]
fn the_windows_of_a_reading_carry_no_detail() {
    let mut input = parsed(usual_limits());
    for window in &mut input.windows {
        window.detail = Some("34.5 of 100 percent".to_string());
    }
    let reading = reading(&pot(""), &input, NOW).unwrap();
    let details: Vec<Option<String>> = reading.windows.into_iter().map(|w| w.detail).collect();
    assert_eq!(details, [None, None]);
}

#[test]
fn there_is_no_reading_without_a_window() {
    let only_an_extra = json!({"seven_day_opus": {"used_percentage": 100}});
    let input = parsed(only_an_extra);
    assert_eq!(input.extras.len(), 1);
    assert_eq!(reading(&pot(""), &input, NOW), None);
}

#[test]
fn an_extra_is_said_in_the_note_of_the_reading() {
    let mut limits = usual_limits();
    limits["seven_day_opus"]["used_percentage"] = Value::from(100);
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    assert_eq!(reading.note.as_deref(), Some("seven_day_opus 100% used"));
}

#[test]
fn several_extras_are_joined_with_a_comma() {
    let mut limits = usual_limits();
    limits["seven_day_sonnet"] = json!({"used_percentage": 25});
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    assert_eq!(
        reading.note.as_deref(),
        Some("seven_day_opus 10% used, seven_day_sonnet 25% used")
    );
}

#[test]
fn a_reading_without_extras_has_no_note() {
    let limits = json!({"five_hour": {"used_percentage": 34.5}});
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    assert_eq!(reading.note, None);
}

#[test]
fn a_model_window_at_its_limit_does_not_make_the_pot_look_empty() {
    let mut limits = usual_limits();
    limits["seven_day_opus"]["used_percentage"] = Value::from(100);
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    // The week is the emptiest of the two real windows.
    assert_eq!(reading.left(NOW), Some(1.0 - 61.0 / 100.0));
}

// account_env, session_env, owns_session

#[test]
fn the_account_variables_are_the_ones_that_choose_an_account_or_a_backend() {
    let documented = "ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN ANTHROPIC_BASE_URL \
            CLAUDE_CODE_OAUTH_TOKEN CLAUDE_CODE_USE_BEDROCK CLAUDE_CODE_USE_VERTEX \
            CLAUDE_CODE_USE_FOUNDRY CLAUDE_CONFIG_DIR";
    assert_eq!(Claude.account_env(), words(documented));
}

#[test]
fn a_command_inside_a_session_learns_the_session_from_its_variable() {
    assert_eq!(Claude.session_env(), Some("CLAUDE_CODE_SESSION_ID"));
}

#[test]
fn a_session_hands_its_identity_and_its_control_channel_on_in_further_variables() {
    let seen = "CLAUDE_CODE_BRIDGE_SESSION_ID CLAUDE_CODE_CHILD_SESSION \
            CLAUDE_CODE_CHILD_NOTES_DIR CLAUDE_CODE_MESSAGING_SOCKET \
            CLAUDE_CODE_MESSAGING_TOKEN CLAUDE_CODE_ENTRYPOINT CLAUDE_PID";
    assert_eq!(Claude.session_extras(), words(seen));
}

#[test]
fn a_setting_the_user_chose_is_cleared_by_no_list_of_the_adapter() {
    let settings = [
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
        "CLAUDE_CODE_SUBAGENT_MODEL",
        "CLAUDE_EFFORT",
    ];
    let cleared = [Claude.account_env(), Claude.session_extras()].concat();
    for name in settings {
        assert!(!cleared.contains(&name), "{name}");
    }
}

#[test]
fn the_variable_that_names_the_session_is_not_listed_a_second_time() {
    let named = Claude.session_env().unwrap();
    assert!(!Claude.session_extras().contains(&named));
}

#[test]
fn a_pot_without_a_home_owns_a_session_in_the_default_directory() {
    let env = env_with(None);
    assert!(Claude.owns_session(&pot(""), &env, Path::new(HOME)));
}

#[test]
fn a_pot_with_a_home_owns_the_session_whose_variable_names_that_home() {
    let env = env_with(Some("/home/example-user/.claude-work"));
    let pot = pot("home = \"~/.claude-work\"");
    assert!(Claude.owns_session(&pot, &env, Path::new(HOME)));
}

#[test]
fn a_pot_with_a_home_does_not_own_a_session_in_the_default_directory() {
    let env = env_with(None);
    let pot = pot("home = \"~/.claude-work\"");
    assert!(!Claude.owns_session(&pot, &env, Path::new(HOME)));
}

#[test]
fn the_directory_variable_is_claude_config_dir() {
    assert_eq!(Claude.dir_env(), Some("CLAUDE_CONFIG_DIR"));
}

#[test]
fn a_pot_without_a_home_does_not_own_a_session_in_another_directory() {
    let env = env_with(Some("/home/example-user/.claude-work"));
    assert!(!Claude.owns_session(&pot(""), &env, Path::new(HOME)));
}

#[test]
fn a_directory_variable_that_names_the_default_directory_is_the_default_pot() {
    let env = env_with(Some("/home/example-user/.claude"));
    assert!(Claude.owns_session(&pot(""), &env, Path::new(HOME)));
}

#[test]
fn an_empty_directory_variable_counts_as_unset() {
    let env = env_with(Some(""));
    assert!(Claude.owns_session(&pot(""), &env, Path::new(HOME)));
}

#[test]
fn two_spellings_of_one_directory_own_the_same_session() {
    let env = env_with(Some("/home/example-user/./.claude-work/"));
    let pot = pot("home = \"~/.claude-work\"");
    assert!(Claude.owns_session(&pot, &env, Path::new(HOME)));
}

#[test]
fn on_windows_directories_are_compared_without_regard_to_case() {
    let written = Path::new("C:\\Users\\example-user\\.claude-work");
    let reported = Path::new("c:/users/Example-User/.Claude-Work");
    assert!(same_dir(written, reported, true));
}

#[test]
fn off_windows_a_difference_in_case_is_another_directory() {
    let lower = Path::new("/home/example-user/.claude-work");
    let upper = Path::new("/home/example-user/.Claude-Work");
    assert!(!same_dir(lower, upper, false));
}

#[test]
fn on_windows_two_different_directories_stay_different() {
    let work = Path::new("C:\\Users\\example-user\\.claude-work");
    let private = Path::new("C:\\Users\\example-user\\.claude");
    assert!(!same_dir(work, private, true));
}

// read_usage, usage_command, absorb_usage

#[test]
fn no_usage_is_read_from_files() {
    let state = TempDir::new().unwrap();
    let store = Store::open(state.path()).unwrap();
    let ctx = SourceCtx {
        store: &store,
        home: Path::new(HOME),
        now: NOW,
        max_bytes: None,
    };
    assert_eq!(Claude.read_usage(&pot(""), &ctx).unwrap(), None);
}

#[test]
fn there_is_no_command_that_prints_usage() {
    assert_eq!(Claude.usage_command(&pot(""), Path::new(HOME)), None);
}

#[test]
fn no_usage_is_taken_from_printed_text() {
    let state = TempDir::new().unwrap();
    let store = Store::open(state.path()).unwrap();
    let ctx = SourceCtx {
        store: &store,
        home: Path::new(HOME),
        now: NOW,
        max_bytes: None,
    };
    let printed = "Current session 34% used\nCurrent week 61% used\n";
    assert_eq!(Claude.absorb_usage(&pot(""), printed, &ctx).unwrap(), None);
}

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
        "/hooks/PreToolUse",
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
fn no_tool_hook_is_installed() {
    let settings = planned("{}", false);
    let events: Vec<&String> = settings["hooks"].as_object().unwrap().keys().collect();
    assert_eq!(events, ["SessionStart", "UserPromptSubmit"]);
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

// install_plan: files that cannot be planned for

#[test]
fn a_settings_file_that_is_not_a_json_object_is_a_configuration_error() {
    for text in ["[]", "\"example\"", "", "{\"model\": ", "{} {}"] {
        for remove in [false, true] {
            let home = home_with(Some(text));
            config_error(plans(home.path(), remove));
        }
    }
}

#[test]
fn the_error_for_a_settings_file_names_the_file_and_does_not_quote_it() {
    for text in ["[\"Example content\"]", "{\"model\": Example content}"] {
        let home = home_with(Some(text));
        let message = config_error(plans(home.path(), false));
        let path = settings_path(home.path());
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(!message.contains("Example content"), "{message}");
    }
}

#[test]
fn a_settings_file_with_comments_is_refused_with_a_message_that_says_so() {
    let files = [
        "{\n  // Example content\n  \"model\": \"example-model\"\n}\n",
        "{\n  \"model\": /* Example content */ \"example-model\"\n}\n",
    ];
    for text in files {
        for remove in [false, true] {
            let home = home_with(Some(text));
            let message = config_error(plans(home.path(), remove));
            assert!(message.contains("JSON with comments"), "{message}");
            assert!(!message.contains("Example content"), "{message}");
        }
    }
}

#[test]
fn a_settings_file_with_a_trailing_comma_is_refused_with_a_message_that_says_so() {
    let files = [
        "{\n  \"model\": \"example-model\",\n}\n",
        "{\"permissions\": {\"allow\": [\"Bash(ls:*)\", ]}}",
    ];
    for text in files {
        let home = home_with(Some(text));
        let message = config_error(plans(home.path(), false));
        assert!(message.contains("a trailing comma"), "{message}");
    }
}

#[test]
fn slashes_and_commas_inside_a_text_are_neither_comment_nor_trailing_comma() {
    // Taken for a comment or a trailing comma, the texts would be cut,
    // and the file would be no object even without its one comment.
    let text = r#"{
  // Example content
  "EXAMPLE_URL": "https://example.com/a,]",
  "EXAMPLE_NOTE": "/* kept \" // kept, }"
}
"#;
    let home = home_with(Some(text));
    let message = config_error(plans(home.path(), false));
    assert!(message.contains("JSON with comments"), "{message}");
}

#[test]
fn a_line_comment_is_taken_out_up_to_its_line_break() {
    let text = "{ // Example content\n\"model\": 1 }";
    assert_eq!(without_comments(text), "{ \n\"model\": 1 }");
}

#[test]
fn a_block_comment_is_taken_out_with_its_two_ends() {
    let text = "{ /* Example\ncontent */\"model\": /**/ 1 }";
    assert_eq!(without_comments(text), "{ \"model\":  1 }");
}

#[test]
fn a_comma_in_front_of_a_closing_bracket_is_taken_out_and_no_other() {
    let text = "{\"allow\": [1, 2, ],\n\"model\": 1,\n}";
    let plain = "{\"allow\": [1, 2 ],\n\"model\": 1\n}";
    assert_eq!(without_trailing_commas(text), plain);
}

#[test]
fn a_file_that_is_no_json_without_its_comments_either_is_not_called_json_with_comments() {
    let home = home_with(Some("{\n  // Example content\n  \"model\": \n}\n"));
    let message = config_error(plans(home.path(), false));
    assert!(message.contains("does not hold a JSON object"), "{message}");
}

#[test]
fn a_comment_that_never_ends_is_not_a_file_that_can_be_called_json_with_comments() {
    let home = home_with(Some("{\"model\": \"example-model\"} /* Example content"));
    let message = config_error(plans(home.path(), false));
    assert!(message.contains("does not hold a JSON object"), "{message}");
}

#[test]
fn a_status_line_of_another_type_is_refused_and_not_overwritten() {
    let text = "{\"statusLine\": {\"type\": \"static\", \"text\": \"Example content\"}}";
    let home = home_with(Some(text));
    let message = config_error(plans(home.path(), false));
    assert!(message.contains("`statusLine`"), "{message}");
    assert!(!message.contains("Example content"), "{message}");
}

#[test]
fn removing_leaves_a_status_line_of_another_type_alone() {
    let before = "{\"statusLine\": {\"type\": \"static\", \"text\": \"Example content\"}}";
    let home = home_with(Some(before));
    assert_eq!(plan(home.path(), true).content, before);
}

#[test]
fn a_member_that_cannot_take_our_entries_is_a_configuration_error() {
    let files = [
        ("{\"hooks\": []}", "`hooks`"),
        (
            "{\"hooks\": {\"SessionStart\": {}}}",
            "`hooks.SessionStart`",
        ),
        (
            "{\"hooks\": {\"UserPromptSubmit\": \"example\"}}",
            "`hooks.UserPromptSubmit`",
        ),
        ("{\"statusLine\": \"example-status\"}", "`statusLine`"),
    ];
    for (text, member) in files {
        let home = home_with(Some(text));
        let message = config_error(plans(home.path(), false));
        assert!(message.contains(member), "{message}");
    }
}

#[test]
fn removing_leaves_a_member_of_another_type_alone() {
    let before = "{\"hooks\": [], \"statusLine\": \"example-status\"}";
    let home = home_with(Some(before));
    assert_eq!(plan(home.path(), true).content, before);
}
