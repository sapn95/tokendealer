//! The files each client is planned, and the `/td` command.

use super::*;

#[test]
fn plans_are_asked_of_the_adapter_the_world_names() {
    let home = tempfile::tempdir().unwrap();
    let planned = echoed_plan(home.path(), Path::new("/opt/example/tokendealer"), false);
    assert_eq!(planned.path, home.path().join("example-hooks.json"));
}

#[test]
fn plans_are_made_for_the_program_the_caller_names() {
    let home = tempfile::tempdir().unwrap();
    let planned = echoed_plan(home.path(), Path::new("/opt/example/tokendealer"), false);
    assert_eq!(planned.content, "/opt/example/tokendealer\n");
}

#[test]
fn plans_pass_on_whether_our_entries_are_to_be_removed() {
    let home = tempfile::tempdir().unwrap();
    let exe = Path::new("/opt/example/tokendealer");
    let whats = [false, true].map(|remove| echoed_plan(home.path(), exe, remove).what);
    assert_eq!(whats, ["0 pots, remove false", "0 pots, remove true"]);
}

// hook_command

#[test]
fn a_td_command_for_a_program_with_a_backtick_or_a_line_break_is_refused() {
    for path in [
        "/srv/a`b/tokendealer",
        "/srv/a\nb/tokendealer",
        "/srv/a\rb/tokendealer",
    ] {
        for client in ClientKind::ALL {
            let file = command_file(client, Path::new(path), &["work"], false);
            assert!(is_usage_error(&file), "{client} {path:?}");
        }
    }
    let fine = command_file(
        ClientKind::Kiro,
        Path::new("/srv/it's/tokendealer"),
        &[],
        false,
    );
    assert!(fine.is_ok());
}

#[test]
fn claude_code_with_a_plain_program_path_runs_the_commands_of_td_without_asking() {
    let plain = Path::new("/opt/example/tokendealer");
    let file = command_file(ClientKind::ClaudeCode, plain, &["work"], false).unwrap();
    let front_matter = "disable-model-invocation: true\n\
                        argument-hint: \"[<profile> | unset]\"\n\
                        allowed-tools: Bash(/opt/example/tokendealer status), \
                        Bash(/opt/example/tokendealer profile set:*), \
                        Bash(/opt/example/tokendealer profile unset:*)\n\
                        ---\n";
    assert!(file.contains(front_matter), "{file}");
}

#[test]
fn the_other_clients_and_a_quoted_program_path_go_without_allowed_tools() {
    // Without the lines the front matter ends right behind the last one every
    // client gets, and the client asks once, as for every command.
    let bare = "disable-model-invocation: true\n---\n";
    let plain = Path::new("/opt/example/tokendealer");
    for client in [ClientKind::Kiro, ClientKind::Copilot] {
        let file = command_file(client, plain, &["work"], false).unwrap();
        assert!(file.contains(bare), "{client}: {file}");
        assert!(!file.contains("allowed-tools"), "{client}: {file}");
    }
    let spaced = Path::new("/opt/an example/tokendealer");
    let file = command_file(ClientKind::ClaudeCode, spaced, &["work"], false).unwrap();
    assert!(file.contains(bare), "{file}");
    assert!(!file.contains("allowed-tools"), "{file}");
    assert!(file.contains("`'/opt/an example/tokendealer' status`"));
}

#[test]
fn on_windows_kiro_and_copilot_get_a_powershell_command_and_claude_code_one_for_git_bash() {
    let exe = Path::new(r"C:\Users\Example User\bin\tokendealer.exe");
    let posix = "`'C:/Users/Example User/bin/tokendealer.exe' status`";
    let powershell = r"`& 'C:\Users\Example User\bin\tokendealer.exe' status`";
    for client in ClientKind::ALL {
        let expected = if client == ClientKind::ClaudeCode {
            posix
        } else {
            powershell
        };
        let on_windows = command_file(client, exe, &["work"], true).unwrap();
        assert!(on_windows.contains(expected), "{client}: {on_windows}");
        // Anywhere else every client runs the command in a POSIX shell.
        let elsewhere = command_file(client, exe, &["work"], false).unwrap();
        assert!(elsewhere.contains(posix), "{client}: {elsewhere}");
    }
}
