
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
