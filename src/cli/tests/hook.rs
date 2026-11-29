//! `hook`: what a client's hook is answered.

use std::path::Path;

use serde_json::json;

use super::support::{CONFIG, Rig, claude_payload};
use crate::cli::hook::answer;
use crate::cli::output::Output;
use crate::clients::ClientKind;
use crate::dealer;
use crate::error::Error;

/// What a Claude Code hook answers on `rig` for `event` in `cwd`.
fn claude_hook(rig: &Rig, event: &str, cwd: &Path) -> Output {
    let payload = claude_payload(event, cwd);
    rig.scene(cwd, |scene| {
        answer(scene, ClientKind::ClaudeCode, None, &payload)
    })
    .unwrap()
}

#[test]
fn a_hook_answers_nothing_while_there_is_no_configuration_file() {
    let rig = Rig::new(None);
    let cwd = rig.dir("elsewhere");
    assert_eq!(claude_hook(&rig, "SessionStart", &cwd), Output::default());
    // Not even the state directory is created for it.
    assert!(!rig.dir.path().join("state").exists());
}

#[test]
fn a_session_start_is_told_once_that_the_configuration_cannot_be_read() {
    let rig = Rig::new(Some("version = "));
    let cwd = rig.dir("elsewhere");
    let answer: serde_json::Value =
        serde_json::from_str(&claude_hook(&rig, "SessionStart", &cwd).stdout).unwrap();
    let expected = "[tokendealer] The configuration cannot be read, so no profile rules are \
                        applied. Run: tokendealer config check";
    assert_eq!(
        answer["hookSpecificOutput"]["additionalContext"],
        json!(expected)
    );
    assert_eq!(
        claude_hook(&rig, "UserPromptSubmit", &cwd),
        Output::default()
    );
}

#[test]
fn a_handed_over_task_hears_nothing_about_a_broken_configuration() {
    let mut rig = Rig::new(Some("version = "));
    rig.env
        .insert(dealer::DEPTH_ENV.to_string(), "1".to_string());
    let cwd = rig.dir("elsewhere");
    assert_eq!(claude_hook(&rig, "SessionStart", &cwd), Output::default());
}

#[test]
fn a_hook_passes_the_exit_code_of_the_adapter_on() {
    let config = CONFIG.replace(
        "version = 1",
        "version = 1\nsettings.unknown_profile = \"block\"",
    );
    let rig = Rig::new(Some(&config));
    let cwd = rig.dir("elsewhere");
    let payload = json!({ "hook_event_name": "PreToolUse", "cwd": cwd.to_string_lossy() });
    let answer = rig
        .scene(&cwd, |scene| {
            answer(scene, ClientKind::Kiro, None, &payload.to_string())
        })
        .unwrap();
    assert_eq!((answer.code, answer.stdout.as_str()), (2, ""));
    assert!(
        answer.stderr.starts_with("tokendealer: no profile is set"),
        "{answer:?}"
    );
}

#[test]
fn a_hook_payload_that_cannot_be_read_is_an_error_for_the_caller_to_swallow() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let answer = rig.scene(&cwd, |scene| {
        answer(scene, ClientKind::Copilot, None, "[1, 2]")
    });
    assert!(matches!(answer, Err(Error::Client(_))));
}

#[test]
fn an_override_word_in_the_prompt_itself_lifts_the_guard_and_nothing_else_does() {
    let config = CONFIG.replace(
        "version = 1",
        "version = 1\nsettings.on_mismatch = \"handover\"\nsettings.brief = false\n\
         settings.override_words = [\"überstüre\"]",
    );
    let rig = Rig::new(Some(&config));
    let cwd = rig.dir("work/example");
    let hook = |payload: serde_json::Value| {
        rig.scene(&cwd, |scene| {
            answer(scene, ClientKind::ClaudeCode, None, &payload.to_string())
        })
        .unwrap()
    };
    let write = json!({
        "session_id": "example-session-1",
        "hook_event_name": "PreToolUse",
        "cwd": cwd.to_string_lossy(),
        "tool_name": "Write",
        "tool_input": { "file_path": "überstüre", "content": "überstüre" },
    });
    assert!(hook(write.clone()).stdout.contains("\"deny\""));
    let elsewhere = json!({
        "session_id": "example-session-1",
        "hook_event_name": "UserPromptSubmit",
        "cwd": cwd.to_string_lossy(),
        "prompt": "go on",
        "transcript_path": "/tmp/überstüre",
    });
    assert!(!hook(elsewhere).stdout.contains("overridden"));
    assert!(hook(write.clone()).stdout.contains("\"deny\""));
    let asked = json!({
        "session_id": "example-session-1",
        "hook_event_name": "UserPromptSubmit",
        "cwd": cwd.to_string_lossy(),
        "prompt": "hook überstüre bitte",
    });
    let told = hook(asked).stdout;
    assert!(told.contains("overridden the guard"), "{told}");
    assert!(!told.contains("bitte"), "{told}");
    assert_eq!(hook(write).stdout, "");
}
