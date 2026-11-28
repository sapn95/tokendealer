//! The command line of a hook and the test for one of ours.

use super::*;

#[test]
fn a_hook_command_is_the_program_then_hook_and_the_client() {
    let exe = Path::new("/usr/local/bin/tokendealer");
    let command = hook_command(exe, Shell::Posix, ClientKind::ClaudeCode, None).unwrap();
    assert_eq!(command, "/usr/local/bin/tokendealer hook claude-code");
}

#[test]
fn a_hook_command_ends_with_the_event_when_one_is_given() {
    let exe = Path::new("tokendealer");
    let event = Some("sessionStart");
    let command = hook_command(exe, Shell::Cmd, ClientKind::Copilot, event).unwrap();
    assert_eq!(command, "tokendealer hook copilot sessionStart");
}

#[test]
fn a_hook_command_quotes_its_program_for_the_shell_that_reads_it() {
    let exe = Path::new(r"C:\Users\Example User\bin\tokendealer.exe");
    let event = Some("preToolUse");
    let command = hook_command(exe, Shell::PowerShell, ClientKind::Copilot, event).unwrap();
    assert_eq!(
        command,
        r"& 'C:\Users\Example User\bin\tokendealer.exe' hook copilot preToolUse"
    );
}

#[test]
fn an_event_name_with_anything_but_ascii_letters_is_refused() {
    let exe = Path::new("/usr/local/bin/tokendealer");
    for event in [
        "pre-tool",
        "pre tool",
        "tool2",
        "stop;date",
        "$(date)",
        "arrêt",
    ] {
        let command = hook_command(exe, Shell::Posix, ClientKind::Kiro, Some(event));
        assert!(is_usage_error(&command), "{event}");
    }
}

#[test]
fn an_empty_event_name_is_refused() {
    let exe = Path::new("/usr/local/bin/tokendealer");
    let command = hook_command(exe, Shell::Posix, ClientKind::Kiro, Some(""));
    assert!(is_usage_error(&command));
}

#[test]
fn a_hook_command_for_a_program_that_cannot_be_quoted_is_refused() {
    let exe = Path::new(r"C:\100%\tokendealer.exe");
    let command = hook_command(exe, Shell::Cmd, ClientKind::Copilot, None);
    assert!(is_usage_error(&command));
}

#[test]
fn every_hook_command_we_write_is_recognised_as_ours() {
    let programs = [
        "/usr/local/bin/tokendealer",
        "/Users/example user/bin/tokendealer",
        "/home/o'brien/bin/tokendealer",
        r"C:\Tools\tokendealer.exe",
        r"C:\Users\Example User\bin\tokendealer.exe",
        r"C:\Users\O'Brien\bin\tokendealer.exe",
    ];
    for exe in programs.map(Path::new) {
        for shell in SHELLS {
            for client in ClientKind::ALL {
                for event in [None, Some("preToolUse")] {
                    let command = hook_command(exe, shell, client, event).unwrap();
                    assert!(is_ours(&command), "{command}");
                }
            }
        }
    }
}

// is_ours

#[test]
fn a_hook_command_with_a_directory_is_ours() {
    assert!(is_ours("/usr/local/bin/tokendealer hook claude-code"));
}

#[test]
fn a_hook_command_without_a_directory_is_ours() {
    assert!(is_ours("tokendealer hook kiro"));
}

#[test]
fn a_hook_command_with_a_quoted_program_is_ours() {
    assert!(is_ours(
        r#""/Users/example user/bin/tokendealer" hook copilot sessionStart"#
    ));
}

#[test]
fn a_hook_command_with_a_windows_program_is_ours() {
    assert!(is_ours(
        r#""C:\Program Files\tokendealer\tokendealer.exe" hook copilot preToolUse"#
    ));
}

#[test]
fn a_hook_command_in_the_powershell_form_is_ours() {
    assert!(is_ours(
        r"& 'C:\Users\Example User\bin\tokendealer.exe' hook copilot preToolUse"
    ));
}

#[test]
fn a_doubled_quote_inside_a_powershell_path_does_not_hide_our_program() {
    assert!(is_ours(
        r"& 'C:\Users\O''Brien\bin\tokendealer.exe' hook copilot sessionStart"
    ));
}

#[test]
fn another_program_behind_the_call_operator_is_not_ours() {
    assert!(!is_ours(
        r"& 'C:\Users\Example User\bin\othertool.exe' hook copilot preToolUse"
    ));
}

#[test]
fn a_statusline_command_with_a_chain_is_ours() {
    let chain = b64_encode("/home/example-user/bin/other-status.sh --short");
    assert!(is_ours(&format!(
        "tokendealer statusline --chain-b64 {chain}"
    )));
}

#[test]
fn a_posix_path_in_single_quotes_is_ours() {
    assert!(is_ours("'/opt/example tools/tokendealer' hook kiro"));
}

#[test]
fn an_escaped_quote_inside_a_posix_path_does_not_hide_our_program() {
    assert!(is_ours(r"'/home/o'\''brien/bin/tokendealer' hook kiro"));
}

#[test]
fn a_program_whose_name_only_contains_ours_is_not_ours() {
    assert!(!is_ours("python3 /opt/tokendealer_helper.py hook"));
    assert!(!is_ours("tokendealerx hook kiro"));
}

#[test]
fn another_program_with_the_same_arguments_is_not_ours() {
    assert!(!is_ours("/opt/bin/othertool hook claude-code"));
}

#[test]
fn our_name_as_an_argument_of_another_program_is_not_ours() {
    assert!(!is_ours("echo tokendealer hook"));
}

#[test]
fn a_command_of_ours_that_is_not_a_hook_is_not_ours() {
    assert!(!is_ours("tokendealer status"));
    assert!(!is_ours("tokendealer"));
}

#[test]
fn an_empty_command_is_not_ours() {
    assert!(!is_ours(""));
}

#[test]
fn text_glued_to_the_closing_quote_makes_another_program() {
    // A shell would run `/opt/example/tokendealerhook` with the argument `kiro`.
    assert!(!is_ours(r#""/opt/example/tokendealer"hook kiro"#));
    assert!(!is_ours("'/opt/example/tokendealer'hook kiro"));
}

#[test]
fn a_quote_that_never_closes_is_not_ours() {
    assert!(!is_ours(r#""/opt/example/tokendealer hook kiro"#));
    assert!(!is_ours("'/opt/example/tokendealer hook kiro"));
}

// quote_program
