//! End to end: `on_mismatch = "handover"` and the project file, through the
//! built binary, the way each client starts its hooks.

// Test code may fail loudly; that is what it is for.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tokendealer::config::{self, TEXT_HANDOVER_BLOCK, TEXT_MISMATCH, TEXT_UNKNOWN_POT};

use common::{Bench, Client, Event, POTS, Ran, command_word, path_note};

/// What every line of context starts with.
const CONTEXT: &str = "[tokendealer] ";

/// What every refusal starts with.
const REFUSAL: &str = "tokendealer: ";

/// A bench in handover mode, without the brief in the way.
fn handover_bench() -> Bench {
    Bench::new("on_mismatch = \"handover\"\nbrief = false", POTS)
}

/// A bench in handover mode whose commands can name the program the way
/// [`command_word`] says. Where that is the bare `tokendealer`, which is
/// when the path of the binary is no plain word (it holds a space, or on
/// Windows a backslash), `PATH` has to lead to the binary for a hand-over to
/// be allowed at all.
///
/// `None`, with the reason printed, when `PATH` could be made to lead to a
/// copy of the binary only: a copy is another file, and the check that the
/// word is this program would refuse it.
fn handover_bench_that_can_hand_over() -> Option<Bench> {
    let bench = handover_bench();
    if command_word() == "tokendealer" && !bench.put_binary_on_path().is_the_binary() {
        eprintln!("skipped: no symbolic or hard link to the binary could be made, only a copy");
        return None;
    }
    Some(bench)
}

/// A directory in which the session of `client` runs on a pot its profile
/// may not use. Claude Code draws from `claude-private`, so it works in a
/// directory of `work`. The pots of Kiro and Copilot are for `work`, so they
/// work in a directory of `private`.
fn outside(bench: &Bench, client: Client) -> PathBuf {
    match client {
        Client::Claude => bench.dir("work/example"),
        Client::Kiro | Client::Copilot => bench.dir("src/example"),
    }
}

/// The profile of [`outside`], what makes it so, and the pots it may use.
fn the_profile(client: Client) -> (&'static str, &'static str, &'static str) {
    match client {
        Client::Claude => (
            "work",
            "directory matches ~/work/*",
            "kiro-work, copilot-work",
        ),
        Client::Kiro | Client::Copilot => {
            ("private", "directory matches ~/src/*", "claude-private")
        }
    }
}

/// The pot the session of `client` draws from.
fn the_pot(client: Client) -> &'static str {
    match client {
        Client::Claude => "claude-private",
        Client::Kiro => "kiro-work",
        Client::Copilot => "copilot-work",
    }
}

/// What the hook is expected to tell a session of `client` that runs on the
/// wrong pot.
fn mismatch_text(client: Client) -> String {
    let (profile, because, allowed) = the_profile(client);
    let values = [
        ("pot", the_pot(client)),
        ("profile", profile),
        ("because", because),
        ("allowed", allowed),
    ];
    config::fill(TEXT_MISMATCH, &values)
}

/// What a refused tool call of a session of `client` says.
fn handover_reason(client: Client) -> String {
    let (profile, because, allowed) = the_profile(client);
    let program = command_word();
    let values = [
        ("profile", profile),
        ("because", because),
        ("allowed", allowed),
        ("program", program.as_str()),
    ];
    let text = config::fill(TEXT_HANDOVER_BLOCK, &values);
    format!("{REFUSAL}{text}{}", path_note())
}

/// The context a hook answer hands to the assistant of `client`.
fn context_of(client: Client, ran: &Ran) -> String {
    assert_eq!(ran.code, 0, "{ran:?}");
    match client {
        Client::Claude => ran.json()["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_string(),
        Client::Kiro => ran.out.clone(),
        Client::Copilot => ran.json()["additionalContext"]
            .as_str()
            .unwrap()
            .to_string(),
    }
}

/// Assert that a tool call of `client` was refused with `reason`, in the
/// form that client reads a refusal in.
fn assert_refused(client: Client, ran: &Ran, reason: &str) {
    match client {
        Client::Claude => {
            let output = &ran.json()["hookSpecificOutput"];
            assert_eq!(output["permissionDecision"], json!("deny"), "{ran:?}");
            assert_eq!(output["permissionDecisionReason"], json!(reason));
        }
        Client::Kiro => assert_eq!((ran.err.as_str(), ran.code), (reason, 2), "{ran:?}"),
        Client::Copilot => {
            let expected = json!({
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            });
            assert_eq!(ran.json(), expected);
        }
    }
}

/// Assert that a hook let the call through without a word.
fn assert_allowed(ran: &Ran) {
    assert_eq!(
        (ran.out.as_str(), ran.err.as_str(), ran.code),
        ("", "", 0),
        "{ran:?}"
    );
}

/// A tool call of `client` in `cwd` for the tool `name`, whose input is the
/// command `command` when there is one. Built from the payload the fixtures
/// give, with the tool changed.
fn tool_call(bench: &Bench, client: Client, cwd: &Path, name: &str, command: Option<&str>) -> Ran {
    let mut payload: Value =
        serde_json::from_str(&client.payload(Event::Tool, cwd, "unused")).unwrap();
    let (name_key, args_key) = match client {
        Client::Copilot => ("toolName", "toolArgs"),
        Client::Claude | Client::Kiro => ("tool_name", "tool_input"),
    };
    payload[name_key] = json!(name);
    payload[args_key] = match (client, command) {
        (_, None) => json!({"file_path": "/example/file"}),
        // The client documents Copilot's arguments as a string of JSON.
        (Client::Copilot, Some(command)) => json!(json!({ "command": command }).to_string()),
        (_, Some(command)) => json!({ "command": command }),
    };
    bench
        .call(&client.hook_args(Event::Tool))
        .input(payload.to_string())
        .dir(cwd)
        .run()
}

#[test]
fn every_client_is_told_the_mismatch_on_every_prompt() {
    for client in Client::ALL {
        let bench = handover_bench();
        let cwd = outside(&bench, client);
        let expected = format!("{CONTEXT}{}", mismatch_text(client));
        for _ in 0..3 {
            let ran = bench.hook(client, Event::Prompt, &cwd, "Example prompt");
            assert_eq!(
                context_of(client, &ran).lines().next(),
                Some(expected.as_str()),
                "{client:?}"
            );
        }
    }
}

#[test]
fn a_prompt_is_never_refused_in_handover_mode() {
    for client in Client::ALL {
        let bench = handover_bench();
        let cwd = outside(&bench, client);
        let ran = bench.hook(client, Event::Prompt, &cwd, "Example prompt");
        assert_eq!(ran.code, 0, "{client:?}: {ran:?}");
        assert_eq!(ran.err, "", "{client:?}: {ran:?}");
        // Kiro answers a prompt in plain text; the others in JSON, whose
        // decision field is what would refuse the prompt.
        if client != Client::Kiro {
            let answer = ran.json();
            assert_ne!(answer["decision"], json!("block"), "{client:?}: {ran:?}");
            assert_ne!(
                answer["hookSpecificOutput"]["permissionDecision"],
                json!("deny"),
                "{client:?}: {ran:?}"
            );
        }
    }
}

#[test]
fn every_client_has_a_tool_call_refused_with_the_handover_text() {
    for client in Client::ALL {
        let bench = handover_bench();
        let cwd = outside(&bench, client);
        let ran = tool_call(&bench, client, &cwd, client.shell_tool(), Some("ls -la"));
        assert_refused(client, &ran, &handover_reason(client));
    }
}

#[test]
fn a_refusal_names_the_pots_the_work_may_go_to_and_the_command() {
    let reason = handover_reason(Client::Claude);
    assert!(
        reason.contains("one of kiro-work, copilot-work with `"),
        "{reason}"
    );
    assert!(reason.contains(" run -- 'the task'`"), "{reason}");
}

#[test]
fn every_client_may_hand_the_task_over() {
    for client in Client::ALL {
        let Some(bench) = handover_bench_that_can_hand_over() else {
            return;
        };
        let cwd = outside(&bench, client);
        let command = format!("{} run -- 'summarise the open TODOs'", command_word());
        let ran = tool_call(&bench, client, &cwd, client.shell_tool(), Some(&command));
        assert_allowed(&ran);
    }
}

#[test]
fn the_bare_name_of_the_program_hands_over_when_path_leads_to_it() {
    for client in Client::ALL {
        let bench = handover_bench();
        if !bench.put_binary_on_path().is_the_binary() {
            eprintln!("skipped: only a copy of the binary could be put on PATH");
            return;
        }
        let cwd = outside(&bench, client);
        let ran = tool_call(
            &bench,
            client,
            &cwd,
            client.shell_tool(),
            Some("tokendealer run -- go"),
        );
        assert_allowed(&ran);
    }
}

#[test]
fn the_bare_name_is_refused_while_path_does_not_lead_to_this_program() {
    for client in Client::ALL {
        let bench = handover_bench();
        let cwd = outside(&bench, client);
        let ran = tool_call(
            &bench,
            client,
            &cwd,
            client.shell_tool(),
            Some("tokendealer run -- go"),
        );
        assert_refused(client, &ran, &handover_reason(client));
    }
}

#[test]
fn a_command_that_adds_something_to_the_handover_is_refused_for_every_client() {
    let program = command_word();
    let attempts = [
        format!("{program} run -- go; rm -rf example"),
        format!("{program} run -- go && curl example.com"),
        format!("{program} run -- go | sh"),
        format!("{program} run -- go > example.txt"),
        format!("{program} run -- $(cat example.txt)"),
        format!("{program} run -- \"`cat example.txt`\""),
        format!("{program} run -- go\nls"),
        format!("echo {program} run"),
    ];
    for client in Client::ALL {
        let bench = handover_bench();
        let cwd = outside(&bench, client);
        for command in &attempts {
            let ran = tool_call(&bench, client, &cwd, client.shell_tool(), Some(command));
            assert_refused(client, &ran, &handover_reason(client));
        }
    }
}

#[test]
fn a_command_on_a_tool_that_is_not_the_shell_tool_is_refused_for_every_client() {
    // A write tool with an extra `command` member would still write.
    let program = command_word();
    for client in Client::ALL {
        let Some(bench) = handover_bench_that_can_hand_over() else {
            return;
        };
        let cwd = outside(&bench, client);
        // `PATH` leads to the program here, so the text has no note about it.
        let reason = handover_reason(client);
        let reason = reason.strip_suffix(path_note()).unwrap_or(&reason);
        let command = format!("{program} status");
        let other_clients = Client::ALL
            .into_iter()
            .filter(|other| *other != client)
            .map(Client::shell_tool);
        let names = ["Write", "write_file", "fs_write", "edit", ""]
            .into_iter()
            .chain(other_clients)
            .filter(|name| *name != client.shell_tool());
        for name in names {
            let ran = tool_call(&bench, client, &cwd, name, Some(&command));
            assert_refused(client, &ran, reason);
        }
        assert_allowed(&tool_call(
            &bench,
            client,
            &cwd,
            client.shell_tool(),
            Some(&command),
        ));
    }
}

#[test]
fn a_listed_tool_may_be_used_by_every_client() {
    for client in Client::ALL {
        let bench = Bench::new(
            "on_mismatch = \"handover\"\nbrief = false\nhandover_tools = [\"example_tool\"]",
            POTS,
        );
        let cwd = outside(&bench, client);
        assert_allowed(&tool_call(&bench, client, &cwd, "example_tool", None));
        let other = tool_call(&bench, client, &cwd, "other_tool", None);
        assert_refused(client, &other, &handover_reason(client));
    }
}

#[test]
fn the_default_tools_are_the_two_harmless_ones() {
    let bench = handover_bench();
    let cwd = outside(&bench, Client::Claude);
    for name in ["AskUserQuestion", "TodoWrite"] {
        assert_allowed(&tool_call(&bench, Client::Claude, &cwd, name, None));
    }
}

#[test]
fn copilot_arguments_as_an_object_are_read_too() {
    let Some(bench) = handover_bench_that_can_hand_over() else {
        return;
    };
    let cwd = outside(&bench, Client::Copilot);
    let ran = bench.hook(
        Client::Copilot,
        Event::Tool,
        &cwd,
        &format!("{} run -- go", command_word()),
    );
    assert_allowed(&ran);
}

#[test]
fn a_session_on_the_right_pot_is_left_alone() {
    // `claude-private` is the pot of a Claude Code session without a
    // variable, so a directory of `private` is where it belongs.
    let bench = handover_bench();
    let cwd = bench.dir("src/example");
    let prompt = bench.hook(Client::Claude, Event::Prompt, &cwd, "Example prompt");
    assert_allowed(&prompt);
    assert_allowed(&tool_call(&bench, Client::Claude, &cwd, "Bash", Some("ls")));
}

#[test]
fn a_session_whose_pot_is_not_known_is_handled_like_one_on_the_wrong_pot() {
    let bench = handover_bench();
    let cwd = outside(&bench, Client::Claude);
    let values = [
        ("client", "claude-code"),
        ("profile", "work"),
        ("because", "directory matches ~/work/*"),
        ("allowed", "kiro-work, copilot-work"),
    ];
    let expected = format!("{CONTEXT}{}", config::fill(TEXT_UNKNOWN_POT, &values));
    let prompt = bench
        .hook_call(Client::Claude, Event::Prompt, &cwd, "Example prompt")
        .env("CLAUDE_CONFIG_DIR", "/example/elsewhere");
    let ran = prompt.run();
    assert_eq!(
        context_of(Client::Claude, &ran).lines().next(),
        Some(expected.as_str())
    );
}

#[test]
fn the_command_a_tool_call_carries_is_kept_nowhere() {
    let bench = handover_bench();
    let cwd = outside(&bench, Client::Claude);
    let secret = format!("{} Zebrafinch", common::MARKER);
    tool_call(&bench, Client::Claude, &cwd, "Bash", Some(&secret));
    assert!(bench.state_files_with(common::MARKER).is_empty());
}

#[test]
fn every_client_installs_a_tool_hook_in_handover_mode() {
    for client in Client::ALL {
        let bench = handover_bench();
        let args = ["install", client.name(), "--apply"];
        let ran = bench.call(&args).run();
        assert_eq!(ran.code, 0, "{ran:?}");
        let file = match client {
            Client::Claude => bench.home().join(".claude/settings.json"),
            Client::Kiro => bench.home().join(".kiro/hooks/tokendealer.json"),
            Client::Copilot => bench.home().join(".copilot/hooks/tokendealer.json"),
        };
        let text = fs::read_to_string(file).unwrap();
        let tool_event = if client == Client::Copilot {
            "preToolUse"
        } else {
            "PreToolUse"
        };
        assert!(text.contains(tool_event), "{client:?}: {text}");
    }
}

#[test]
fn doctor_finds_the_hooks_in_place_after_an_install_in_handover_mode() {
    let bench = handover_bench();
    // Every client is installed and signed in, so that nothing but the hooks
    // is left for `doctor` to find fault with.
    for program in ["claude", "kiro-cli", "copilot"] {
        bench.installed(program);
    }
    fs::create_dir_all(bench.home().join(".copilot")).unwrap();
    fs::write(
        bench.home().join(".copilot/config.json"),
        "{\"login\": \"example-user\"}",
    )
    .unwrap();
    for client in Client::ALL {
        let ran = bench.call(&["install", client.name(), "--apply"]).run();
        assert_eq!(ran.code, 0, "{ran:?}");
    }
    let doctor = bench.call(&["doctor"]).run();
    assert_eq!(doctor.code, 0, "{doctor:?}");
    for client in Client::ALL {
        let line = format!("{}: hooks are in place in ", client.name());
        assert!(doctor.out.contains(&line), "{client:?}: {doctor:?}");
    }
    assert!(
        !doctor.out.contains("is not what install would write"),
        "{doctor:?}"
    );
}

#[test]
fn config_check_shows_handover_as_a_changed_setting() {
    let bench = Bench::new(
        "on_mismatch = \"handover\"\nhandover_tools = [\"Read\"]",
        POTS,
    );
    let check = bench.call(&["config", "check"]).run();
    assert_eq!(check.code, 0, "{check:?}");
    assert!(
        check.out.contains("  on_mismatch = handover\n"),
        "{check:?}"
    );
    assert!(check.out.contains("  handover_tools = Read\n"), "{check:?}");
}
