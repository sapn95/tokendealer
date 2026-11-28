//! Who the adapter is and which sessions it owns.

use super::*;

#[test]
fn the_adapter_is_the_one_for_kiro_and_starts_kiro_cli() {
    assert_eq!(Kiro.kind(), ClientKind::Kiro);
    assert_eq!(Kiro.program(), "kiro-cli");
}

#[test]
fn the_account_variable_is_the_api_key() {
    assert_eq!(Kiro.account_env(), ["KIRO_API_KEY"]);
}

#[test]
fn a_session_is_named_by_the_session_id_variable() {
    assert_eq!(Kiro.session_env(), Some("KIRO_SESSION_ID"));
}

#[test]
fn every_session_may_belong_to_every_kiro_pot() {
    let elsewhere = pot_with("home = \"~/.kiro-elsewhere\"");
    let env = |_: &str| Some("example".to_string());
    assert!(Kiro.owns_session(&elsewhere, &env, Path::new("/home/example-user")));
}
