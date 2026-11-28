//! `on_mismatch = "handover"`: told on every prompt, tool calls refused unless
//! they hand the task over.

use super::super::fixtures::fakes_that_cannot_refuse_tools;
use super::super::handover::runs_this_program;
use super::*;

/// The settings that switch the mode on and leave the brief out of the way.
const SETTINGS: &str = "on_mismatch = \"handover\"\nbrief = false";

/// What a refused tool call of a Claude session in a work directory says.
const REFUSED: &str = "tokendealer: this session runs on a pot the profile work (directory \
    matches ~/work/*) may not use, so this tool call is refused. Hand the task over to one of \
    kiro-work, claude-work with `tokendealer run -- <task>`, and do not do the work in this \
    session.";

/// A tool call of the Claude session in `~/work/repo`.
fn tool_call(machine: &Machine, name: &str, command: Option<&str>) -> Event {
    let tool = Tool {
        name: name.to_string(),
        command: command.map(str::to_string),
    };
    Event {
        tool: Some(tool),
        ..claude_in_work(machine, EventKind::PreToolUse)
    }
}

/// A shell call of the Claude session in `~/work/repo`.
fn shell_call(machine: &Machine, command: &str) -> Event {
    tool_call(machine, "Bash", Some(command))
}

/// Whether the hook lets this call through.
fn allowed(machine: &Machine, event: &Event) -> bool {
    answer(machine, event) == Decision::nothing()
}

#[test]
fn a_prompt_on_a_pot_outside_the_profile_is_told_the_mismatch() {
    let machine = machine_with(SETTINGS);
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    let expected = format!("[tokendealer] {MISMATCH}");
    assert_eq!(answer(&machine, &prompt), says(&expected));
}

#[test]
fn the_mismatch_is_told_on_every_prompt_and_not_once() {
    let machine = machine_with(SETTINGS);
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    let first = answer(&machine, &prompt);
    assert!(first.context.is_some());
    assert_eq!(answer(&machine, &prompt), first);
    assert_eq!(answer(&machine, &prompt), first);
}

#[test]
fn a_prompt_is_never_refused_in_handover_mode() {
    let machine = machine_with(SETTINGS);
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert_eq!(answer(&machine, &prompt).block, None);
}

#[test]
fn what_a_prompt_is_told_in_handover_mode_is_not_remembered() {
    let machine = machine_with(SETTINGS);
    answer(&machine, &claude_in_work(&machine, EventKind::PromptSubmit));
    assert_eq!(
        record(&machine, ClientKind::ClaudeCode).notified,
        [] as [String; 0]
    );
}

#[test]
fn the_other_notices_of_a_prompt_still_come_with_the_mismatch() {
    let machine = machine_with("on_mismatch = \"handover\"");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    let context = answer(&machine, &prompt).context.unwrap();
    let lines: Vec<&str> = context.lines().collect();
    assert_eq!(lines[0], format!("[tokendealer] {MISMATCH}"));
    assert!(
        lines[1].starts_with("[tokendealer] Profile work"),
        "{lines:?}"
    );
}

#[test]
fn a_session_start_is_not_told_the_mismatch_in_handover_mode() {
    let machine = machine_with(SETTINGS);
    let start = claude_in_work(&machine, EventKind::SessionStart);
    assert_eq!(answer(&machine, &start), Decision::nothing());
}

#[test]
fn a_session_on_a_pot_inside_its_profile_is_left_alone() {
    let mut machine = machine_with(SETTINGS);
    machine.set(BACKEND, "1");
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    assert_eq!(answer(&machine, &prompt), Decision::nothing());
    assert!(allowed(&machine, &shell_call(&machine, "ls")));
}

#[test]
fn a_client_without_pots_is_left_alone_in_handover_mode() {
    let machine = machine_with(SETTINGS);
    let repo = machine.dir("work/repo");
    let tool = Tool {
        name: "shell".to_string(),
        command: Some("ls".to_string()),
    };
    let call = Event {
        tool: Some(tool),
        ..event(ClientKind::Copilot, EventKind::PreToolUse, &repo)
    };
    assert_eq!(answer(&machine, &call), Decision::nothing());
}

#[test]
fn a_tool_call_on_a_pot_outside_the_profile_is_refused_with_the_handover_text() {
    let machine = machine_with(SETTINGS);
    assert_eq!(
        answer(&machine, &shell_call(&machine, "ls")),
        refuses(REFUSED)
    );
}

#[test]
fn a_tool_call_without_a_command_is_refused_unless_its_tool_is_listed() {
    let machine = machine_with(SETTINGS);
    assert_eq!(
        answer(&machine, &tool_call(&machine, "Read", None)),
        refuses(REFUSED)
    );
}

#[test]
fn a_tool_call_that_names_no_tool_is_refused() {
    let machine = machine_with(SETTINGS);
    let call = claude_in_work(&machine, EventKind::PreToolUse);
    assert!(call.tool.is_none());
    assert_eq!(answer(&machine, &call), refuses(REFUSED));
}

#[test]
fn the_default_tools_of_the_list_are_allowed() {
    let machine = machine_with(SETTINGS);
    for name in ["AskUserQuestion", "TodoWrite"] {
        assert!(
            allowed(&machine, &tool_call(&machine, name, None)),
            "{name}"
        );
    }
}

#[test]
fn a_listed_tool_is_allowed_with_a_command_too() {
    let machine = machine_with(SETTINGS);
    let call = tool_call(&machine, "TodoWrite", Some("rm -rf x"));
    assert!(allowed(&machine, &call));
}

#[test]
fn tool_names_are_matched_exactly() {
    let machine = machine_with(SETTINGS);
    for name in ["todowrite", "TodoWrite ", "TodoWrite2", ""] {
        assert!(
            !allowed(&machine, &tool_call(&machine, name, None)),
            "{name:?}"
        );
    }
}

#[test]
fn the_list_of_tools_is_the_one_the_settings_give() {
    let settings = format!("{SETTINGS}\nhandover_tools = [\"Read\"]");
    let machine = machine_with(&settings);
    assert!(allowed(&machine, &tool_call(&machine, "Read", None)));
    assert!(!allowed(&machine, &tool_call(&machine, "TodoWrite", None)));
}

#[test]
fn an_empty_list_of_tools_allows_none_and_still_allows_the_handover() {
    let settings = format!("{SETTINGS}\nhandover_tools = []");
    let machine = machine_with(&settings);
    assert!(!allowed(&machine, &tool_call(&machine, "TodoWrite", None)));
    assert!(allowed(
        &machine,
        &shell_call(&machine, "tokendealer run -- go")
    ));
}

/// Commands that do nothing but run this program.
const HANDOVERS: [&str; 12] = [
    "tokendealer",
    "tokendealer run -- fix the failing test",
    "  tokendealer   run  -- go  ",
    "tokendealer run --dry-run -- go",
    "tokendealer run --pot kiro-work --mode write -- 'add a test; then stop'",
    "tokendealer run -- \"quote: it's fine; | & > < are text here\"",
    "tokendealer run -- 'two\nlines of task'",
    "tokendealer run -- \"two\nlines of task\"",
    "'tokendealer' run -- go",
    "\"tokendealer\" run -- go",
    "tokendealer status",
    "tokendealer models --json",
];

#[test]
fn a_command_that_only_runs_this_program_is_allowed() {
    let machine = machine_with(SETTINGS);
    for command in HANDOVERS {
        assert!(
            allowed(&machine, &shell_call(&machine, command)),
            "{command:?}"
        );
    }
}

#[test]
fn the_tool_name_does_not_matter_for_a_shell_call() {
    let machine = machine_with(SETTINGS);
    for name in ["Bash", "shell", "execute_bash", "powershell", ""] {
        let call = tool_call(&machine, name, Some("tokendealer run -- go"));
        assert!(allowed(&machine, &call), "{name:?}");
    }
}

/// Commands that are not a plain call of this program.
const NOT_HANDOVERS: [&str; 37] = [
    "",
    "   ",
    "ls",
    "rm -rf /",
    "tokendealer run -- go; rm -rf x",
    "tokendealer run -- go ;rm x",
    "tokendealer run -- go && rm x",
    "tokendealer run -- go & rm x",
    "tokendealer run -- go || rm x",
    "tokendealer run -- go | sh",
    "tokendealer run -- go > /etc/example",
    "tokendealer run -- go >> notes",
    "tokendealer run -- go < /etc/passwd",
    "tokendealer run <<EOF\ngo\nEOF",
    "tokendealer run -- go\nrm x",
    "tokendealer run -- go\\\nrm x",
    "tokendealer run -- $(rm x)",
    "tokendealer run -- `rm x`",
    "tokendealer run -- \"$(rm x)\"",
    "tokendealer run -- \"`rm x`\"",
    "tokendealer run -- \"${HOME}\"",
    "tokendealer run -- $HOME",
    "$(echo tokendealer) run",
    "`echo tokendealer` run",
    "tokendealer run -- (rm x)",
    "tokendealer run -- =(rm x)",
    "tokendealer run -- 'unclosed",
    "tokendealer run -- \"unclosed",
    "env tokendealer run",
    "FOO=1 tokendealer run",
    "/usr/bin/example/tokendealer run",
    "./tokendealer run",
    "tokendealer-evil run",
    // A backslash means something else to PowerShell than to a POSIX shell.
    "tokendealer run -- \"task\\\"; whoami; #\"",
    "tokendealer run -- \"cost: \\$5 and a \\` tick\"",
    "tokendealer run -- a\\ b",
    "tokendealer run -- 'a\u{2019}; whoami; #'",
];

#[test]
fn a_command_that_is_more_than_a_plain_call_of_this_program_is_refused() {
    let machine = machine_with(SETTINGS);
    for command in NOT_HANDOVERS {
        let call = shell_call(&machine, command);
        assert_eq!(answer(&machine, &call), refuses(REFUSED), "{command:?}");
    }
}

#[test]
fn the_path_this_process_runs_from_is_this_program_too() {
    let machine = machine_with(SETTINGS);
    let exe = std::env::current_exe().unwrap();
    let command = format!("'{}' run -- go", exe.display());
    assert!(allowed(&machine, &shell_call(&machine, &command)));
}

#[test]
fn the_word_the_hooks_name_the_program_by_is_this_program_too() {
    let machine = machine_with(SETTINGS);
    let by_path = "'/opt/example tools/tokendealer'";
    let runs = |program: &'static str, command: &str| {
        machine.with(|world| {
            let mut world = world.with_config(world.config);
            world.program = program;
            runs_this_program(&world, command)
        })
    };
    assert!(runs(by_path, "'/opt/example tools/tokendealer' run -- go"));
    assert!(!runs(by_path, "/opt/example\\ tools/tokendealer run"));
    assert!(runs(by_path, "tokendealer run"));
    assert!(!runs(by_path, "/opt/example tools/tokendealer run"));
    assert!(!runs(by_path, "/opt/other/tokendealer run"));
}

#[test]
fn a_program_word_that_is_not_one_word_adds_no_name() {
    let machine = machine_with(SETTINGS);
    let runs = |program: &'static str, command: &str| {
        machine.with(|world| {
            let mut world = world.with_config(world.config);
            world.program = program;
            runs_this_program(&world, command)
        })
    };
    assert!(!runs("$(echo evil)", "evil run"));
    assert!(runs("$(echo evil)", "tokendealer run"));
}

#[test]
fn a_changed_handover_block_text_is_used() {
    let settings = "on_mismatch = \"handover\"\nbrief = false\n\
        texts = { handover_block = \"No: {profile} ({because}); {allowed}; {program}\" }";
    let machine = machine_with(settings);
    let expected = "tokendealer: No: work (directory matches ~/work/*); kiro-work, \
        claude-work; tokendealer";
    assert_eq!(
        answer(&machine, &shell_call(&machine, "ls")),
        refuses(expected)
    );
}

#[test]
fn a_session_whose_pot_cannot_be_told_is_handled_like_one_on_the_wrong_pot() {
    let mut machine = machine_with(SETTINGS);
    machine.set(BACKEND, "2");
    assert_eq!(
        answer(&machine, &shell_call(&machine, "ls")),
        refuses(REFUSED)
    );
    let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
    let context = answer(&machine, &prompt).context.unwrap();
    assert!(context.contains("No configured pot matches this claude-code session"));
}

#[test]
fn a_client_that_cannot_refuse_a_tool_call_gets_the_context_alone() {
    let machine = machine_with(SETTINGS);
    let (call, prompt) = (
        shell_call(&machine, "ls"),
        claude_in_work(&machine, EventKind::PromptSubmit),
    );
    machine.with(|world| {
        let mut world = world.with_config(world.config);
        world.clients = fakes_that_cannot_refuse_tools;
        assert_eq!(handle(&world, &call), Decision::nothing());
        let told = handle(&world, &prompt);
        assert_eq!(told, says(&format!("[tokendealer] {MISMATCH}")));
    });
}

#[test]
fn a_refused_tool_call_reads_no_usage_and_writes_no_record() {
    let machine = machine_with(SETTINGS);
    answer(&machine, &shell_call(&machine, "ls"));
    assert!(!usage_was_read(&machine));
    assert!(!has_record(&machine, ClientKind::ClaudeCode, SESSION));
}

#[test]
fn a_handed_over_task_is_never_refused() {
    let mut machine = machine_with(SETTINGS);
    machine.set(DEPTH_ENV, "1");
    assert!(allowed(&machine, &shell_call(&machine, "ls")));
}

/// Every file below `dir` with its bytes, by path.
fn files_below(dir: &Path) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    found
}

#[test]
fn a_tool_call_that_is_answered_with_nothing_writes_no_state() {
    // The tool hook is installed for every setting, so it runs before every
    // tool call of every session. Where it has nothing to refuse it must
    // leave the state directory exactly as it was, with or without a record.
    for settings in ["brief = false", "brief = false\non_mismatch = \"ignore\""] {
        let machine = machine_with(settings);
        let prompt = claude_in_work(&machine, EventKind::PromptSubmit);
        answer(&machine, &prompt);
        let before = files_below(&machine.dirs.state_dir);
        assert!(!before.is_empty(), "the prompt left a record");
        for call in [
            shell_call(&machine, "ls"),
            tool_call(&machine, "Read", None),
            Event {
                session_id: Some("example-session-2".to_string()),
                ..shell_call(&machine, "ls")
            },
            Event {
                cwd: Some(machine.dir("elsewhere")),
                ..shell_call(&machine, "ls")
            },
        ] {
            assert!(allowed(&machine, &call), "{settings}");
        }
        assert_eq!(files_below(&machine.dirs.state_dir), before, "{settings}");
    }
}

#[test]
fn a_program_name_that_is_a_pattern_is_this_program_only_when_quoted() {
    // A shell expands an unquoted `[1]` into whatever path matches, which
    // may be another program than the one the word names.
    let machine = machine_with(SETTINGS);
    let by_path = "'/opt/proj[1]/tokendealer'";
    let runs = |command: &str| {
        machine.with(|world| {
            let mut world = world.with_config(world.config);
            world.program = by_path;
            runs_this_program(&world, command)
        })
    };
    assert!(runs("'/opt/proj[1]/tokendealer' run -- go"));
    assert!(!runs("/opt/proj[1]/tokendealer run -- go"));
    assert!(!runs("/opt/proj[?]/tokendealer run -- go"));
}
