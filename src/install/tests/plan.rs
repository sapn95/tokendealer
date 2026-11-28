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
