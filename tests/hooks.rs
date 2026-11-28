//! End to end: what `tokendealer hook` answers a client.
//!
//! The built binary is started the way a client's hook file starts it, with
//! the client's payload on standard input. Nothing here needs a stand-in
//! client, so every test runs on every system.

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
use std::time::Duration;

use serde_json::json;
use tokendealer::clients::{self, ClientKind, EventKind};
use tokendealer::config::{self, TEXT_ASK, TEXT_BLOCK, TEXT_BLOCK_NOTICE, TEXT_MISMATCH};

use common::{
    Bench, Client, Event, MARKER, POTS, Ran, SESSION, dir_text, dir_word, files_below, lines,
    program,
};

/// The names of the profiles of every bench, as a text lists them.
const PROFILE_NAMES: &str = "work, private";

/// What every line of context starts with.
const CONTEXT: &str = "[tokendealer] ";

/// What every refusal starts with.
const REFUSAL: &str = "tokendealer: ";

/// Assert that a hook let the prompt through without a word: exit code 0,
/// nothing on standard output, and at most one line on standard error.
fn assert_silent(ran: &Ran) {
    assert_eq!(ran.code, 0, "{ran:?}");
    assert_eq!(ran.out, "", "{ran:?}");
    assert!(lines(&ran.err).len() <= 1, "{ran:?}");
}

/// A megabyte of bytes that are neither JSON nor text, the same on every run.
fn noise() -> Vec<u8> {
    let mut state: u32 = 0x2545_F491;
    let mut next = || {
        // A linear congruential generator; its top byte is noise enough.
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    };
    (0..1024 * 1024).map(|_| next()).collect()
}

/// The payload of a prompt of Claude Code in the home directory.
fn prompt_payload(bench: &Bench) -> String {
    Client::Claude.payload(Event::Prompt, &bench.home(), "Example prompt")
}

#[test]
fn a_hook_without_a_client_exits_0_and_prints_nothing() {
    let bench = Bench::standard();
    let ran = bench.call(&["hook"]).input(prompt_payload(&bench)).run();
    assert_silent(&ran);
}

#[test]
fn a_hook_for_an_unknown_client_exits_0_and_prints_nothing() {
    let bench = Bench::standard();
    let call = bench.call(&["hook", "example-client"]);
    assert_silent(&call.input(prompt_payload(&bench)).run());
}

#[test]
fn a_hook_with_an_unknown_flag_exits_0_and_prints_nothing() {
    let bench = Bench::standard();
    let call = bench.call(&["hook", "claude-code", "--example-flag"]);
    assert_silent(&call.input(prompt_payload(&bench)).run());
}

#[test]
fn a_hook_given_input_that_is_not_json_exits_0_and_prints_nothing() {
    let bench = Bench::standard();
    let call = bench.call(&["hook", "claude-code"]);
    assert_silent(&call.input("Example text, not JSON").run());
}

#[test]
fn a_hook_given_empty_input_exits_0_and_prints_nothing() {
    let bench = Bench::standard();
    assert_silent(&bench.call(&["hook", "claude-code"]).input("").run());
}

#[test]
fn a_hook_given_a_megabyte_of_noise_exits_0_and_prints_nothing() {
    let bench = Bench::standard();
    assert_silent(&bench.call(&["hook", "claude-code"]).input(noise()).run());
}

#[test]
fn a_hook_without_a_configuration_file_exits_0_and_prints_nothing() {
    let bench = Bench::bare();
    for event in [Event::Start, Event::Prompt, Event::Tool] {
        let ran = bench.hook(Client::Claude, event, &bench.home(), "Example prompt");
        assert_silent(&ran);
        assert_eq!(ran.err, "", "{event:?}");
    }
}

/// How long a test waits for a hook that should give up by itself: several
/// times the deadline, so that a slow machine does not fail the test, and
/// far less than forever.
fn patience() -> Duration {
    Duration::from_millis(tokendealer::cli::HOOK_DEADLINE_MS * 10)
}

#[test]
fn a_hook_whose_input_never_ends_gives_up_and_exits_0() {
    let bench = Bench::standard();
    // The input stays open for as long as the hook runs.
    let hook = bench.call(&["hook", "claude-code"]).spawn();
    let ran = common::ends_within(hook, patience());
    assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.code), ("", "", 0));
}

#[cfg(unix)]
#[test]
fn a_hook_that_hangs_is_ended_by_the_watchdog_with_exit_code_0() {
    let bench = Bench::bare();
    // A pipe nobody writes to where the configuration should be: opening it
    // never returns.
    let made = std::process::Command::new("mkfifo")
        .arg(bench.config_file())
        .status();
    assert!(made.unwrap().success());
    let started = std::time::Instant::now();
    let mut hook = bench.call(&["hook", "claude-code"]).spawn();
    // The input ends at once, so the wait for it is not what takes time.
    drop(hook.stdin.take());
    let ran = common::ends_within(hook, patience());
    assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.code), ("", "", 0));
    assert!(started.elapsed() >= Duration::from_millis(tokendealer::cli::HOOK_DEADLINE_MS));
}

/// A machine whose configuration file does not parse, and holds a word that
/// must not be repeated anywhere.
fn broken_bench() -> Bench {
    let bench = Bench::bare();
    bench.write_config(&format!(
        "version = 1\n[[pot]]\nenv = {{ EXAMPLE_TOKEN = {MARKER}"
    ));
    bench
}

/// The one line a session start gets while the configuration is broken.
fn broken_config_line() -> String {
    format!(
        "{CONTEXT}The configuration cannot be read, so no profile rules are applied. Run: {} \
         config check",
        program()
    )
}

#[test]
fn a_prompt_with_a_configuration_that_does_not_parse_exits_0_and_prints_nothing() {
    let bench = broken_bench();
    for event in [Event::Prompt, Event::Tool] {
        let ran = bench.hook(Client::Claude, event, &bench.home(), "Example prompt");
        assert_silent(&ran);
    }
}

#[test]
fn a_session_start_with_a_configuration_that_does_not_parse_gets_the_one_context_line() {
    let bench = broken_bench();
    let start = |client| bench.hook(client, Event::Start, &bench.home(), "Example prompt");
    let claude = start(Client::Claude);
    assert_eq!(
        claude.json()["hookSpecificOutput"]["additionalContext"],
        json!(broken_config_line())
    );
    assert_eq!(start(Client::Kiro).out, broken_config_line());
    assert_eq!(claude.code, 0);
}

#[test]
fn copilot_gets_the_line_about_a_broken_configuration_where_its_session_start_takes_context() {
    // Which events of a client hand context on is the adapter's to say.
    let adapter = clients::client(ClientKind::Copilot);
    if !adapter.takes_context(EventKind::SessionStart) {
        eprintln!("skipped: a session start of Copilot takes no context");
        return;
    }
    let bench = broken_bench();
    let ran = bench.hook(
        Client::Copilot,
        Event::Start,
        &bench.home(),
        "Example prompt",
    );
    assert_eq!(
        ran.json(),
        json!({ "additionalContext": broken_config_line() })
    );
}

#[test]
fn the_line_about_a_broken_configuration_never_quotes_the_file() {
    let bench = broken_bench();
    for event in [Event::Start, Event::Prompt] {
        let ran = bench.hook(Client::Kiro, event, &bench.home(), "Example prompt");
        assert!(
            !ran.out.contains(MARKER) && !ran.err.contains(MARKER),
            "{ran:?}"
        );
    }
}

#[test]
fn a_hook_inside_a_handed_over_task_says_nothing() {
    let bench = Bench::standard();
    let cwd = bench.dir("elsewhere");
    let call = bench
        .call(&Client::Claude.hook_args(Event::Prompt))
        .input(Client::Claude.payload(Event::Prompt, &cwd, "Example prompt"))
        .env("TOKENDEALER_DEPTH", "1");
    let ran = call.run();
    assert_silent(&ran);
    assert_eq!(ran.err, "");
}

/// Fire every event of `client` with a prompt that holds the [`MARKER`], in a
/// directory with a profile and in one without, and return what was printed.
fn marked_session(bench: &Bench, client: Client) -> String {
    let text = format!("Please look at the {MARKER} module");
    let with_profile = match client {
        Client::Claude => bench.dir("src/example"),
        Client::Kiro | Client::Copilot => bench.dir("work/example"),
    };
    let mut printed = String::new();
    for cwd in [with_profile, bench.dir("elsewhere")] {
        for event in [Event::Start, Event::Prompt, Event::Tool] {
            let ran = bench.hook(client, event, &cwd, &text);
            printed.push_str(&ran.out);
            printed.push_str(&ran.err);
        }
    }
    printed
}

/// Assert that a session of `client` whose prompts hold the [`MARKER`] left
/// that word in no output and in no file of the state directory.
fn assert_prompt_is_not_kept(client: Client) {
    let bench = Bench::standard();
    let printed = marked_session(&bench, client);
    // The session was answered and written down, or the test proves nothing.
    assert!(printed.contains("Profile"), "{printed}");
    assert!(!common::files_below(&bench.state()).is_empty());
    assert!(!printed.contains(MARKER), "{printed}");
    assert_eq!(bench.state_files_with(MARKER), Vec::<PathBuf>::new());
}

#[test]
fn a_prompt_of_claude_code_leaves_its_text_in_no_file_and_no_output() {
    assert_prompt_is_not_kept(Client::Claude);
}

#[test]
fn a_prompt_of_kiro_leaves_its_text_in_no_file_and_no_output() {
    assert_prompt_is_not_kept(Client::Kiro);
}

#[test]
fn a_prompt_of_copilot_leaves_its_text_in_no_file_and_no_output() {
    assert_prompt_is_not_kept(Client::Copilot);
}

/// The context Claude Code is handed by a hook answer; empty without one.
fn context_of(ran: &Ran) -> String {
    if ran.out.is_empty() {
        return String::new();
    }
    let context = &ran.json()["hookSpecificOutput"]["additionalContext"];
    context.as_str().unwrap().to_string()
}

/// A prompt of Claude Code in a directory no rule and no pin gives a profile.
fn prompt_without_profile(bench: &Bench) -> Ran {
    let cwd = bench.dir("elsewhere");
    bench.hook(Client::Claude, Event::Prompt, &cwd, "Example prompt")
}

/// The command the ask tells the assistant to run, with the profile the
/// user chose in place of `<name>`.
fn command_of_the_ask(context: &str, profile: &str) -> Vec<String> {
    let (_, rest) = context.split_once("by running `").unwrap();
    let (command, _) = rest.split_once('`').unwrap();
    let words = command.split_whitespace();
    words.map(|word| word.replace("<name>", profile)).collect()
}

/// Answer the ask of a first prompt: run its command for the profile
/// `private`, the way the assistant would.
fn pin_as_asked(bench: &Bench) -> Ran {
    let asked = context_of(&prompt_without_profile(bench));
    let command = command_of_the_ask(&asked, "private");
    assert_eq!(command[0], program());
    bench.call(&command[1..]).run()
}

#[test]
fn a_prompt_without_a_profile_gets_the_ask_with_the_exact_command() {
    let bench = Bench::standard();
    let command = format!(
        "{} profile set <name> --client claude-code --session {SESSION}",
        program()
    );
    let values = [("profiles", PROFILE_NAMES), ("command", command.as_str())];
    let expected = format!("{CONTEXT}{}", config::fill(TEXT_ASK, &values));
    let ran = prompt_without_profile(&bench);
    assert_eq!(context_of(&ran), expected);
    assert_eq!(ran.code, 0);
}

#[test]
fn running_the_command_of_the_ask_pins_the_session() {
    let bench = Bench::standard();
    let pinned = pin_as_asked(&bench);
    assert_eq!(pinned.code, 0, "{pinned:?}");
    let shown = bench
        .call(&["profile", "show"])
        .dir(&bench.dir("elsewhere"))
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .run();
    assert_eq!(shown.out, "private (pinned to this session)\n");
}

#[test]
fn the_prompt_after_the_pin_gets_the_brief_and_nothing_else() {
    let bench = Bench::standard();
    pin_as_asked(&bench);
    let expected = [
        "Profile private (pinned to this session).",
        "This session draws from claude-private.",
        "Pots for private, best first: claude-private (nothing known yet).",
    ]
    .map(|line| format!("{CONTEXT}{line}"))
    .join("\n");
    assert_eq!(context_of(&prompt_without_profile(&bench)), expected);
}

#[test]
fn the_third_prompt_of_a_pinned_session_says_nothing() {
    let bench = Bench::standard();
    pin_as_asked(&bench);
    prompt_without_profile(&bench);
    let third = prompt_without_profile(&bench);
    assert_silent(&third);
    assert_eq!(third.err, "");
}

#[cfg(unix)]
#[test]
fn the_ask_names_the_program_by_its_bare_word_when_path_finds_this_very_file() {
    let bench = Bench::standard();
    std::os::unix::fs::symlink(common::binary(), bench.bin().join("tokendealer")).unwrap();
    let asked = context_of(&prompt_without_profile(&bench));
    assert_eq!(command_of_the_ask(&asked, "private")[0], "tokendealer");
}

/// A machine that refuses where no profile is set.
fn blocking_bench() -> Bench {
    Bench::new("unknown_profile = \"block\"", POTS)
}

/// `text`, one of the two a session without a profile is answered with
/// under `block`, filled in for a session in `cwd`.
fn no_profile_text(text: &str, cwd: &Path) -> String {
    let dir = dir_word(cwd);
    let command = format!("{} profile set <name> --dir {dir}", program());
    let values = [
        ("cwd", dir.as_str()),
        ("profiles", PROFILE_NAMES),
        ("command", command.as_str()),
    ];
    config::fill(text, &values)
}

/// The reason a session in `cwd` is refused for want of a profile.
fn no_profile_reason(cwd: &Path) -> String {
    format!("{REFUSAL}{}", no_profile_text(TEXT_BLOCK, cwd))
}

/// What a prompt in `cwd` is told for want of a profile where the client
/// cannot refuse a prompt: the prompt goes through, and this says what
/// happens to the tool calls after it.
fn no_profile_notice(cwd: &Path) -> String {
    format!("{CONTEXT}{}", no_profile_text(TEXT_BLOCK_NOTICE, cwd))
}

/// What a hook of `client` answers to a prompt on the [`blocking_bench`], in
/// a directory without a profile, and the notice it should give.
fn noticed(client: Client) -> (Ran, String) {
    let bench = blocking_bench();
    let cwd = bench.dir("elsewhere");
    let ran = bench.hook(client, Event::Prompt, &cwd, "Example prompt");
    (ran, no_profile_notice(&cwd))
}

/// What a hook of `client` answers to `event` on the [`blocking_bench`], in
/// a directory without a profile, and the reason it should give.
fn refused(client: Client, event: Event) -> (Ran, String) {
    let bench = blocking_bench();
    let cwd = bench.dir("elsewhere");
    let ran = bench.hook(client, event, &cwd, "Example prompt");
    (ran, no_profile_reason(&cwd))
}

#[test]
fn in_block_mode_claude_code_refuses_the_prompt_itself() {
    let (ran, reason) = refused(Client::Claude, Event::Prompt);
    assert_eq!(ran.json(), json!({ "decision": "block", "reason": reason }));
    assert_eq!(ran.code, 0);
}

#[test]
fn in_block_mode_claude_code_denies_a_tool_call_in_its_own_format() {
    let (ran, reason) = refused(Client::Claude, Event::Tool);
    let expected = json!({ "hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }});
    assert_eq!(ran.json(), expected);
    assert_eq!(ran.code, 0);
}

#[test]
fn in_block_mode_kiro_is_told_on_a_prompt_that_tool_calls_will_be_refused() {
    let (ran, notice) = noticed(Client::Kiro);
    assert_eq!((ran.out.as_str(), ran.code), (notice.as_str(), 0));
    assert_eq!(ran.err, "");
}

#[test]
fn in_block_mode_kiro_refuses_a_tool_call_with_exit_code_2_and_the_reason_on_stderr() {
    let (ran, reason) = refused(Client::Kiro, Event::Tool);
    assert_eq!((ran.err.as_str(), ran.code), (reason.as_str(), 2));
    assert_eq!(ran.out, "");
}

#[test]
fn in_block_mode_copilot_is_told_on_a_prompt_that_tool_calls_will_be_refused() {
    let (ran, notice) = noticed(Client::Copilot);
    assert_eq!(ran.json(), json!({ "additionalContext": notice }));
    assert_eq!(ran.code, 0);
}

#[test]
fn in_block_mode_copilot_denies_a_tool_call_in_its_own_format() {
    let (ran, reason) = refused(Client::Copilot, Event::Tool);
    let expected = json!({
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    });
    assert_eq!(ran.json(), expected);
    assert_eq!(ran.code, 0);
}

#[test]
fn in_block_mode_a_session_start_is_never_refused() {
    for client in Client::ALL {
        let (ran, _) = refused(client, Event::Start);
        assert_silent(&ran);
    }
}

/// A repository below the home directory, outside every path rule, whose
/// remote the rule of the profile `work` matches. Its `.git` is written by
/// hand: the rule reads the file, and no git command is needed for it.
fn work_repository(bench: &Bench) -> PathBuf {
    let repo = bench.dir("elsewhere/example-repo");
    let git = bench.dir("elsewhere/example-repo/.git");
    let remote =
        "[remote \"origin\"]\n\turl = https://git.example.com/example-team/example-repo.git\n";
    fs::write(git.join("config"), remote).unwrap();
    // A directory only counts as a repository with a HEAD in it.
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    repo
}

#[test]
fn a_directory_pin_against_a_remotes_rule_is_refused_with_exit_code_3() {
    let bench = Bench::standard();
    let repo = work_repository(&bench);
    let ran = bench.call(&["profile", "set", "private"]).dir(&repo).run();
    assert_eq!(ran.code, 3, "{ran:?}");
    assert!(
        ran.err.contains("the remotes rule \"git.example.com/*\""),
        "{ran:?}"
    );
    assert!(!bench.state().join("pins.json").exists());
}

#[test]
fn a_directory_named_with_dir_is_refused_a_pin_against_its_rule_as_well() {
    let bench = Bench::standard();
    let repo = work_repository(&bench);
    let mut args = vec![
        "profile".into(),
        "set".into(),
        "private".into(),
        "--dir".into(),
    ];
    args.push(repo.into_os_string());
    let ran = bench.call(&args).run();
    assert_eq!((ran.code, ran.out.as_str()), (3, ""), "{ran:?}");
}

#[test]
fn a_session_pin_against_a_remotes_rule_is_refused_with_exit_code_3() {
    let bench = Bench::standard();
    let repo = work_repository(&bench);
    // The prompt is what tells where the session works.
    bench.hook(Client::Claude, Event::Prompt, &repo, "Example prompt");
    let pin = [
        "profile",
        "set",
        "private",
        "--client",
        "claude-code",
        "--session",
        SESSION,
    ];
    let ran = bench.call(&pin).run();
    assert_eq!(ran.code, 3, "{ran:?}");
    assert!(
        ran.err.contains("the remotes rule \"git.example.com/*\""),
        "{ran:?}"
    );
}

#[test]
fn an_empty_session_id_is_refused_and_pins_nothing() {
    let bench = Bench::standard();
    // What `--session "$CLAUDE_CODE_SESSION_ID"` gives where the variable is
    // not set, a blank, and ids the store would also keep under `_`.
    for id in ["", " ", "..", "_"] {
        let set = [
            "profile",
            "set",
            "private",
            "--client",
            "claude-code",
            "--session",
            id,
        ];
        let ran = bench.call(&set).run();
        assert_eq!(ran.code, 2, "{ran:?}");
        assert!(ran.err.contains("not a usable session id"), "{ran:?}");
        let unset = [
            "profile",
            "unset",
            "--client",
            "claude-code",
            "--session",
            id,
        ];
        let ran = bench.call(&unset).run();
        assert_eq!(ran.code, 2, "{ran:?}");
        assert!(ran.err.contains("not a usable session id"), "{ran:?}");
    }
    assert_eq!(files_below(&bench.state()), Vec::<PathBuf>::new());
}

#[test]
fn this_session_pins_the_chat_the_command_runs_in() {
    let bench = Bench::standard();
    let pinned = bench
        .call(&["profile", "set", "private", "--this-session"])
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .run();
    assert_eq!(pinned.code, 0, "{pinned:?}");
    assert_eq!(
        pinned.out,
        format!("pinned private to the claude-code session {SESSION}\n")
    );
    // With --client only that client's variable counts, so a Copilot chat
    // started from a Claude Code shell pins the Copilot session.
    let copilot = bench
        .call(&[
            "profile",
            "set",
            "private",
            "--client",
            "copilot",
            "--this-session",
        ])
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .env("COPILOT_AGENT_SESSION_ID", "example-copilot-session")
        .run();
    assert_eq!(
        copilot.out,
        "pinned private to the copilot session example-copilot-session\n"
    );
    // A variable that holds no usable id is passed over for the next client.
    let kiro = bench
        .call(&["profile", "set", "private", "--this-session"])
        .env("CLAUDE_CODE_SESSION_ID", " ")
        .env("KIRO_SESSION_ID", "sess_example")
        .run();
    assert_eq!(
        kiro.out,
        "pinned private to the kiro session sess_example\n"
    );
    let unpinned = bench
        .call(&["profile", "unset", "--client", "copilot", "--this-session"])
        .env("COPILOT_AGENT_SESSION_ID", "example-copilot-session")
        .run();
    assert_eq!(
        unpinned.out,
        "removed the pin of the copilot session example-copilot-session\n"
    );
}

#[test]
fn this_session_outside_a_chat_is_refused_and_pins_nothing() {
    let bench = Bench::standard();
    let outside = bench
        .call(&["profile", "set", "private", "--this-session"])
        .run();
    assert_eq!(outside.code, 2, "{outside:?}");
    assert!(
        outside.err.contains("--this-session found no session here"),
        "{outside:?}"
    );
    let blank = bench
        .call(&[
            "profile",
            "set",
            "private",
            "--client",
            "kiro",
            "--this-session",
        ])
        .env("KIRO_SESSION_ID", " ")
        .run();
    assert_eq!(blank.code, 2, "{blank:?}");
    assert!(
        blank
            .err
            .contains("none of `KIRO_SESSION_ID` holds a session id"),
        "{blank:?}"
    );
    let client_alone = bench
        .call(&["profile", "set", "private", "--client", "kiro"])
        .run();
    assert_eq!(client_alone.code, 2, "{client_alone:?}");
    assert!(
        client_alone
            .err
            .contains("--client kiro needs --session <id> or --this-session"),
        "{client_alone:?}"
    );
    assert_eq!(files_below(&bench.state()), Vec::<PathBuf>::new());
}

#[test]
fn a_pin_answers_where_no_rule_does() {
    let bench = Bench::standard();
    let cwd = bench.dir("elsewhere");
    let pinned = bench.call(&["profile", "set", "private"]).dir(&cwd).run();
    assert_eq!(
        pinned.out,
        format!("pinned private to {}\n", dir_text(&cwd))
    );
    let shown = bench.call(&["profile"]).dir(&cwd).run();
    assert_eq!(
        shown.out,
        format!("private (pinned to {})\n", dir_text(&cwd))
    );
}

#[test]
fn a_pin_that_is_removed_answers_no_more() {
    let bench = Bench::standard();
    let cwd = bench.dir("elsewhere");
    bench.call(&["profile", "set", "private"]).dir(&cwd).run();
    let unset = bench.call(&["profile", "unset"]).dir(&cwd).run();
    assert_eq!(
        unset.out,
        format!("removed the pin of {}\n", dir_text(&cwd))
    );
    let shown = bench.call(&["profile", "show"]).dir(&cwd).run();
    assert!(shown.out.starts_with("none ("), "{shown:?}");
}

#[test]
fn the_wildcard_part_of_a_path_rule_follows_the_volume_in_whether_case_counts() {
    let bench = Bench::bare();
    bench.write_config(
        "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"~/src/Up*\"]\n\
         [[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n",
    );
    let cwd = bench.dir("src/upper");
    // The volume of the test says itself whether it tells `SRC` from `src`.
    let ignores_case = bench.home().join("SRC").join("UPPER").exists();
    let shown = bench.call(&["profile", "show"]).dir(&cwd).run();
    let expected = if ignores_case {
        "work (directory matches ~/src/Up*)\n"
    } else {
        "none (no rule matches and nothing is pinned"
    };
    assert!(shown.out.starts_with(expected), "{shown:?}");
}

#[test]
fn a_pin_for_a_profile_that_does_not_exist_is_a_usage_error() {
    let bench = Bench::standard();
    let ran = bench.call(&["profile", "set", "example-profile"]).run();
    assert_eq!(ran.code, 2, "{ran:?}");
}

/// Take the pin of the session of the hook payloads back, the way the
/// command of the ask set it.
fn unpin_session(bench: &Bench) -> Ran {
    let unset = [
        "profile",
        "unset",
        "--client",
        "claude-code",
        "--session",
        SESSION,
    ];
    bench.call(&unset).run()
}

/// What `profile show` says to a command started from the session of the
/// hook payloads, in a directory without a rule.
fn shown_to_the_session(bench: &Bench) -> String {
    let shown = bench
        .call(&["profile", "show"])
        .dir(&bench.dir("elsewhere"))
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .run();
    shown.out
}

#[test]
fn a_session_pin_that_is_taken_back_answers_no_more() {
    let bench = Bench::standard();
    pin_as_asked(&bench);
    let unset = unpin_session(&bench);
    let expected = format!("removed the pin of the claude-code session {SESSION}\n");
    assert_eq!((unset.out.as_str(), unset.code), (expected.as_str(), 0));
    assert!(shown_to_the_session(&bench).starts_with("none ("));
}

#[test]
fn taking_a_session_pin_back_leaves_the_record_of_the_session() {
    let bench = Bench::standard();
    pin_as_asked(&bench);
    let records = files_below(&bench.state().join("sessions"));
    unpin_session(&bench);
    assert_eq!(files_below(&bench.state().join("sessions")), records);
    assert_eq!(records.len(), 1);
}

#[test]
fn a_session_without_a_pin_is_said_to_have_none_and_gets_no_record() {
    let bench = Bench::standard();
    let unset = unpin_session(&bench);
    let expected = format!("the claude-code session {SESSION} has no pin\n");
    assert_eq!((unset.out.as_str(), unset.code), (expected.as_str(), 0));
    assert_eq!(files_below(&bench.state()), Vec::<PathBuf>::new());
}

#[test]
fn profile_unset_takes_a_session_only_together_with_its_client() {
    let bench = Bench::standard();
    let ran = bench
        .call(&["profile", "unset", "--session", SESSION])
        .run();
    assert_eq!((ran.out.as_str(), ran.code), ("", 2), "{ran:?}");
}

/// The warning for a Claude Code session that works in a directory of the
/// profile `work` and draws from the pot of `private`.
fn mismatch_text() -> String {
    let values = [
        ("pot", "claude-private"),
        ("profile", "work"),
        ("because", "directory matches ~/work/*"),
        ("allowed", "kiro-work, copilot-work"),
    ];
    config::fill(TEXT_MISMATCH, &values)
}

/// A prompt of a Claude Code session on the pot of `private` in a directory
/// of `work`.
fn prompt_outside_profile(bench: &Bench) -> Ran {
    let cwd = bench.dir("work/example");
    bench.hook(Client::Claude, Event::Prompt, &cwd, "Example prompt")
}

#[test]
fn a_session_on_a_pot_outside_its_profile_is_warned() {
    let bench = Bench::standard();
    let context = context_of(&prompt_outside_profile(&bench));
    let first_line = lines(&context)[0];
    assert_eq!(first_line, format!("{CONTEXT}{}", mismatch_text()));
}

#[test]
fn the_warning_about_a_pot_outside_the_profile_is_given_once() {
    let bench = Bench::standard();
    prompt_outside_profile(&bench);
    let second = prompt_outside_profile(&bench);
    assert_silent(&second);
}

#[test]
fn with_on_mismatch_block_a_session_on_a_pot_outside_its_profile_is_refused() {
    let bench = Bench::new("on_mismatch = \"block\"", POTS);
    let ran = prompt_outside_profile(&bench);
    let reason = format!("{REFUSAL}{}", mismatch_text());
    assert_eq!(ran.json(), json!({ "decision": "block", "reason": reason }));
}

#[test]
fn with_on_mismatch_block_the_refusal_is_repeated_on_every_prompt() {
    let bench = Bench::new("on_mismatch = \"block\"", POTS);
    prompt_outside_profile(&bench);
    assert_eq!(
        prompt_outside_profile(&bench).json()["decision"],
        json!("block")
    );
}

/// Assert that a tool call of `client` was refused with `reason`, in the
/// form that client reads a refusal in.
fn assert_tool_call_refused(client: Client, ran: &Ran, reason: &str) {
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

/// Assert that every client still refuses a tool call for want of a profile
/// on a [`blocking_bench`] whose state directory is what `spoil` leaves at
/// the path it is handed. A hook must not need that directory to decide.
fn assert_refused_without_state(spoil: impl Fn(&Path)) {
    for client in Client::ALL {
        let bench = blocking_bench();
        let cwd = bench.dir("elsewhere");
        let state = bench.home().join("example-state");
        spoil(&state);
        let call = bench.hook_call(client, Event::Tool, &cwd, "Example prompt");
        let ran = call
            .env("TOKENDEALER_STATE", &state.to_string_lossy())
            .run();
        assert_tool_call_refused(client, &ran, &no_profile_reason(&cwd));
    }
}

#[test]
fn a_state_directory_that_is_a_file_does_not_stop_a_refusal() {
    assert_refused_without_state(|state| fs::write(state, "not a directory").unwrap());
}

#[cfg(unix)]
#[test]
fn a_state_directory_that_is_a_link_to_nowhere_does_not_stop_a_refusal() {
    assert_refused_without_state(|state| {
        std::os::unix::fs::symlink(state.with_file_name("example-unmounted"), state).unwrap();
    });
}

#[cfg(unix)]
#[test]
fn a_state_directory_that_cannot_be_made_does_not_stop_a_refusal() {
    use std::os::unix::fs::PermissionsExt;
    // The state directory is not there, and the one above it takes no
    // write: the home directory of a sandboxed hook.
    let read_only = fs::Permissions::from_mode(0o500);
    for client in Client::ALL {
        let bench = blocking_bench();
        let cwd = bench.dir("elsewhere");
        let parent = bench.dir("example-read-only");
        fs::set_permissions(&parent, read_only.clone()).unwrap();
        let state = parent.join("state");
        let call = bench.hook_call(client, Event::Tool, &cwd, "Example prompt");
        let ran = call
            .env("TOKENDEALER_STATE", &state.to_string_lossy())
            .run();
        assert_tool_call_refused(client, &ran, &no_profile_reason(&cwd));
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn a_rule_and_the_environment_still_refuse_while_the_state_directory_is_a_file() {
    let bench = Bench::new("on_mismatch = \"block\"", POTS);
    fs::write(bench.state(), "not a directory").unwrap();
    // The rule gives `work`, the environment gives the pot of `private`:
    // nothing of the state is needed to see that the two do not go together.
    let ran = prompt_outside_profile(&bench);
    let reason = format!("{REFUSAL}{}", mismatch_text());
    assert_eq!(ran.json(), json!({ "decision": "block", "reason": reason }));
}

#[test]
fn a_hook_creates_no_state_directory_where_it_has_nothing_to_write() {
    let bench = blocking_bench();
    let cwd = bench.dir("elsewhere");
    bench.hook(Client::Claude, Event::Tool, &cwd, "Example prompt");
    assert!(!bench.state().exists());
}
