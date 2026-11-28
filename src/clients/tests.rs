use super::*;

/// Every kind of event there is.
const KINDS: [EventKind; 6] = [
    EventKind::SessionStart,
    EventKind::PromptSubmit,
    EventKind::PreToolUse,
    EventKind::Stop,
    EventKind::SessionEnd,
    EventKind::Other,
];

#[test]
fn the_adapter_of_a_client_says_that_it_is_that_client() {
    for kind in ClientKind::ALL {
        assert_eq!(client(kind).kind(), kind);
    }
}

#[test]
fn a_client_is_written_by_the_name_the_configuration_uses() {
    for kind in ClientKind::ALL {
        assert_eq!(kind.to_string(), kind.as_str());
    }
}

#[test]
fn a_client_takes_context_on_session_start_and_on_a_prompt_unless_it_says_otherwise() {
    for kind in [ClientKind::ClaudeCode, ClientKind::Kiro] {
        let taking: Vec<EventKind> = KINDS
            .into_iter()
            .filter(|event| client(kind).takes_context(*event))
            .collect();
        assert_eq!(
            taking,
            [EventKind::SessionStart, EventKind::PromptSubmit],
            "{kind}"
        );
    }
}

#[test]
fn a_client_names_no_directory_variable_unless_it_says_otherwise() {
    assert_eq!(client(ClientKind::Kiro).dir_env(), None);
}

#[test]
fn a_client_names_no_further_session_variable_unless_it_says_otherwise() {
    for kind in [ClientKind::Kiro, ClientKind::Copilot] {
        assert_eq!(client(kind).session_extras(), [""; 0], "{kind}");
    }
}

#[test]
fn a_client_has_the_one_program_it_names_and_the_usual_version_flag_unless_it_says_otherwise() {
    for kind in ClientKind::ALL {
        let adapter = client(kind);
        assert_eq!(adapter.program_names(), [adapter.program()], "{kind}");
        assert_eq!(adapter.version_args(), ["--version"], "{kind}");
    }
}

#[test]
fn only_the_clients_that_can_be_told_a_limit_name_the_units_to_count_in() {
    use crate::config::Unit;
    assert!(client(ClientKind::ClaudeCode).limit_units().is_empty());
    assert_eq!(client(ClientKind::Kiro).limit_units(), [Unit::Credits]);
    assert_eq!(
        client(ClientKind::Copilot).limit_units(),
        [Unit::Requests, Unit::Credits]
    );
}

#[test]
fn only_a_client_with_an_account_file_names_it() {
    let dir = Path::new("/home/example-user/.example");
    assert_eq!(client(ClientKind::ClaudeCode).account_file(dir), None);
    assert_eq!(client(ClientKind::Kiro).account_file(dir), None);
    assert_eq!(
        client(ClientKind::Copilot).account_file(dir),
        Some(dir.join("config.json"))
    );
}

#[test]
fn the_default_directory_of_a_client_is_the_one_its_pots_use_without_a_home() {
    let home = Path::new("/home/example-user");
    let named: Vec<PathBuf> = ClientKind::ALL
        .into_iter()
        .map(|kind| client(kind).default_home(home))
        .collect();
    assert_eq!(
        named,
        [
            home.join(".claude"),
            home.join(".kiro"),
            home.join(".copilot")
        ]
    );
}

#[test]
fn the_hook_file_of_a_client_is_where_its_install_writes_it() {
    let dir = Path::new("/home/example-user/.example");
    assert_eq!(
        client(ClientKind::ClaudeCode).hook_files(dir),
        [dir.join("settings.json")]
    );
    for kind in [ClientKind::Kiro, ClientKind::Copilot] {
        assert_eq!(
            client(kind).hook_files(dir),
            [dir.join("hooks").join("tokendealer.json")],
            "{kind}"
        );
    }
}

#[test]
fn a_client_names_no_other_directory_and_no_account_unless_it_says_so() {
    let dir = Path::new("/nonexistent/example");
    for kind in [ClientKind::ClaudeCode, ClientKind::Kiro] {
        assert_eq!(client(kind).accounts(dir), Vec::<String>::new(), "{kind}");
    }
    assert_eq!(client(ClientKind::Kiro).home_siblings(), None);
    assert!(client(ClientKind::Copilot).home_siblings().is_some());
}

#[test]
fn each_client_names_its_shell_tools_exactly() {
    let names = |kind| client(kind).shell_tools();
    assert_eq!(names(ClientKind::ClaudeCode), ["Bash", "PowerShell"]);
    assert_eq!(names(ClientKind::Kiro), ["execute_bash", "shell"]);
    assert_eq!(names(ClientKind::Copilot), ["bash", "powershell"]);
}
