//! Sessions without a profile.

use super::*;

#[test]
fn a_prompt_without_a_profile_is_told_to_ask_and_how_to_pin_the_session() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let expected = "[tokendealer] No profile is set for this session. If the user can \
                        answer you here, ask before anything else which one applies: work, \
                        private. Then record the answer by running `tokendealer profile set \
                        <name> --client kiro --session example-session-1`. If nobody can answer, \
                        as in a run started with claude -p, choose no profile and do not run \
                        that command: do the task and end your reply with one line saying that \
                        no profile is set for this session.";
    assert_eq!(answer(&machine, &prompt), says(expected));
}

#[test]
fn without_a_session_id_the_ask_command_pins_the_directory() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let prompt = without_id(event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere));
    let expected = format!(
        "[tokendealer] No profile is set for this session. If the user can answer you \
             here, ask before anything else which one applies: work, private. Then record the \
             answer by running `tokendealer profile set <name> --dir {}`. If nobody can answer, \
             as in a run started with claude -p, choose no profile and do not run that \
             command: do the task and end your reply with one line saying that no profile is \
             set for this session.",
        shown(&elsewhere)
    );
    assert_eq!(answer(&machine, &prompt), says(&expected));
}

#[test]
fn a_session_id_is_written_into_the_ask_command_as_its_safe_name() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let prompt = Event {
        session_id: Some("example id; $(example)".to_string()),
        ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
    };
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.contains("--client kiro --session example_id____example_`"));
}

#[test]
fn a_session_id_that_starts_with_a_hyphen_is_joined_to_its_flag() {
    // Written as a separate word the command line would read it as a flag.
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let prompt = Event {
        session_id: Some("-example".to_string()),
        ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
    };
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(
        context.contains("--client kiro --session=-example`"),
        "{context}"
    );
    assert_eq!(session_flag("example-1"), "--session example-1");
    assert_eq!(session_flag("-example"), "--session=-example");
}

#[test]
fn the_session_the_ask_command_names_is_the_one_the_hook_reads() {
    let machine = machine_with("brief = false");
    let elsewhere = machine.dir("elsewhere");
    let prompt = Event {
        session_id: Some("example id; $(example)".to_string()),
        ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
    };
    let named = store::safe_name("example id; $(example)");
    machine
        .with(|world| pin_session(world, ClientKind::Kiro, &named, "work"))
        .unwrap();
    // Pinned, so the prompt is no longer told to ask.
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn an_empty_session_id_counts_as_none() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    let prompt = Event {
        session_id: Some(String::new()),
        ..event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere)
    };
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.contains(&format!("--dir {}`", shown(&elsewhere))));
}

#[test]
fn asking_is_for_prompts_only() {
    let machine = machine();
    let elsewhere = machine.dir("elsewhere");
    for kind in [EventKind::SessionStart, EventKind::PreToolUse] {
        let other = event(ClientKind::Kiro, kind, &elsewhere);
        assert_eq!(answer(&machine, &other), Decision::nothing());
    }
}

#[test]
fn a_changed_ask_text_is_used() {
    let machine = machine_with("texts = { ask = \"Pick one of {profiles}: {command}\" }");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let expected = "[tokendealer] Pick one of work, private: tokendealer profile set <name> \
                        --client kiro --session example-session-1";
    assert_eq!(answer(&machine, &prompt), says(expected));
}

/// The default block for a session without a profile in `dir`.
fn no_profile_block(dir: &Path) -> Decision {
    let dir = shown(dir);
    let command = format!("tokendealer profile set <name> --dir {dir}");
    let values = [
        ("cwd", dir.as_str()),
        ("profiles", "work, private"),
        ("command", command.as_str()),
    ];
    let reason = config::fill(config::TEXT_BLOCK, &values);
    refuses(&format!("tokendealer: {reason}"))
}

#[test]
fn with_block_a_prompt_without_a_profile_is_refused_where_the_client_can_refuse_one() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::ClaudeCode, EventKind::PromptSubmit, &elsewhere);
    assert_eq!(answer(&machine, &prompt), no_profile_block(&elsewhere));
}

#[test]
fn with_block_the_tool_call_after_a_notice_is_refused_with_the_block_text() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    assert!(answer(&machine, &prompt).context.is_some());
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
    assert_eq!(answer(&machine, &tool), no_profile_block(&elsewhere));
}

#[test]
fn with_block_a_tool_call_without_a_profile_is_refused() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
    assert_eq!(answer(&machine, &tool), no_profile_block(&elsewhere));
}

#[test]
fn with_block_a_session_start_without_a_profile_is_let_through() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let start = event(ClientKind::Kiro, EventKind::SessionStart, &elsewhere);
    assert_eq!(answer(&machine, &start), Decision::nothing());
}

#[test]
fn a_block_for_want_of_a_profile_reads_no_usage() {
    let machine = machine_with("unknown_profile = \"block\"");
    let elsewhere = machine.dir("elsewhere");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
    assert!(answer(&machine, &tool).block.is_some());
    assert!(!usage_was_read(&machine));
}

#[test]
fn a_changed_block_text_is_used() {
    let settings = "unknown_profile = \"block\"\n\
                        texts = { block = \"Nothing for {cwd}: {profiles}; {command}\" }";
    let machine = machine_with(settings);
    let elsewhere = machine.dir("elsewhere");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &elsewhere);
    let dir = shown(&elsewhere);
    let expected = format!(
        "tokendealer: Nothing for {dir}: work, private; tokendealer profile set <name> \
             --dir {dir}"
    );
    assert_eq!(answer(&machine, &tool), refuses(&expected));
}

#[test]
fn a_directory_is_written_into_a_command_as_the_shown_word_of_the_platform() {
    let machine = machine_with("unknown_profile = \"block\"");
    let odd = machine.dir("else where's $(example)");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &odd);
    let block = answer(&machine, &tool).block.unwrap();
    let word = install::shown_word(&shown(&odd), cfg!(windows));
    assert!(block.ends_with(&format!("--dir {word}")), "{block}");
}

#[cfg(unix)]
#[test]
fn a_directory_a_shell_would_act_on_is_written_in_single_quotes() {
    let machine = machine_with("unknown_profile = \"block\"");
    let odd = machine.dir("else $(example)");
    let tool = event(ClientKind::Kiro, EventKind::PreToolUse, &odd);
    let block = answer(&machine, &tool).block.unwrap();
    assert!(
        block.ends_with(&format!("--dir '{}'", shown(&odd))),
        "{block}"
    );
}

#[test]
fn with_ignore_a_session_without_a_profile_is_left_alone() {
    let machine = machine_with("unknown_profile = \"ignore\"");
    let elsewhere = machine.dir("elsewhere");
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
}

#[test]
fn pins_that_cannot_be_read_count_as_no_profile_and_never_as_the_default() {
    let machine = machine_with("default_profile = \"private\"");
    let elsewhere = machine.dir("elsewhere");
    damage(&machine, store::PINS);
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] No profile is set for this session."));
}

#[test]
fn a_session_record_that_cannot_be_read_counts_as_no_profile() {
    let machine = machine_with("default_profile = \"private\"");
    let elsewhere = machine.dir("elsewhere");
    damage(&machine, &store::session_key(ClientKind::Kiro, SESSION));
    let prompt = event(ClientKind::Kiro, EventKind::PromptSubmit, &elsewhere);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.starts_with("[tokendealer] No profile is set for this session."));
}
