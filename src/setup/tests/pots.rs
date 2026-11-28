//! The questions about one pot, and the pots the loader refuses.

use super::flow::{finding, home_of, interviewed};
use crate::clients::ClientKind;
use crate::config::{Cost, Unit};
use crate::setup::{Answers, Discovery};

/// The interview of one client with these directories, profiles by default
/// and no remote patterns, then `rest` for the pots and the settings.
fn one_client(kind: ClientKind, homes: Vec<crate::setup::HomeFinding>, rest: &[&str]) -> Answers {
    let found = Discovery {
        clients: vec![finding(kind, homes)],
    };
    let mut script = vec!["", "", ""];
    script.extend_from_slice(rest);
    interviewed(&script, &found, &[]).0
}

#[test]
fn a_pot_is_called_after_its_client_and_the_suffix_of_its_directory() {
    let homes = vec![
        home_of(".claude", true, &[]),
        home_of(".claude-Work Stuff", false, &[]),
        home_of(".claude-", false, &[]),
        home_of("elsewhere", false, &[]),
        home_of("-", false, &[]),
    ];
    let answers = one_client(ClientKind::ClaudeCode, homes, &[]);
    let ids: Vec<&str> = answers.pots.iter().map(|pot| pot.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "claude-code",
            "claude-code-work-stuff",
            "claude-code-2",
            "claude-code-elsewhere",
            "claude-code-3"
        ]
    );
}

#[test]
fn a_long_directory_name_is_cut_to_what_an_id_may_hold() {
    let homes = vec![home_of(&format!(".claude-{}", "x".repeat(60)), false, &[])];
    let answers = one_client(ClientKind::ClaudeCode, homes, &[]);
    assert!(answers.pots[0].id.len() <= 32);
}

#[test]
fn an_id_that_is_taken_or_invalid_is_asked_again() {
    let homes = vec![
        home_of(".claude", true, &[]),
        home_of(".claude-b", false, &[]),
    ];
    let answers = one_client(
        ClientKind::ClaudeCode,
        homes,
        &[
            "y",
            "",
            "",
            "",
            "",
            "y",
            "claude-code",
            "Bad Id",
            "second",
            "",
            "",
            "",
            "",
        ],
    );
    let ids: Vec<&str> = answers.pots.iter().map(|pot| pot.id.as_str()).collect();
    assert_eq!(ids, ["claude-code", "second"]);
}

#[test]
fn a_single_profile_is_not_asked_about() {
    let found = Discovery {
        clients: vec![finding(ClientKind::Kiro, vec![home_of(".kiro", true, &[])])],
    };
    // One profile named, no patterns, then the pot: yes, id, cost, priority,
    // limit, and the settings. No question about profiles in between.
    let (answers, ask) = interviewed(&["only", "", "y", "", "", "", "", "", ""], &found, &[]);
    assert_eq!(answers.pots[0].profiles, ["only"]);
    assert!(!ask.said.contains("Which profiles may use"));
}

#[test]
fn kiro_counts_credits_and_asks_no_unit() {
    let answers = one_client(
        ClientKind::Kiro,
        vec![home_of(".kiro", true, &[])],
        &["y", "", "", "", "", "1000", "", ""],
    );
    let limit = answers.pots[0].limit.unwrap();
    assert_eq!((limit.amount, limit.unit), (1000.0, Unit::Credits));
}

#[test]
fn a_client_that_reports_its_own_limits_is_asked_for_none() {
    let (answers, ask) = {
        let found = Discovery {
            clients: vec![finding(
                ClientKind::ClaudeCode,
                vec![home_of(".claude", true, &[])],
            )],
        };
        interviewed(&[], &found, &[])
    };
    assert_eq!(answers.pots[0].limit, None);
    assert!(!ask.said.contains("Monthly limit"));
}

#[test]
fn a_limit_is_a_number_greater_than_zero_or_nothing() {
    let (answers, ask) = {
        let found = Discovery {
            clients: vec![finding(ClientKind::Kiro, vec![home_of(".kiro", true, &[])])],
        };
        interviewed(
            &[
                "", "", "", "y", "", "", "", "", "0", "-5", "many", "inf", "",
            ],
            &found,
            &[],
        )
    };
    assert_eq!(answers.pots[0].limit, None);
    assert_eq!(
        ask.said.matches("Give a number greater than zero.").count(),
        4
    );
}

#[test]
fn a_limit_that_is_a_fraction_is_kept_as_written() {
    let answers = one_client(
        ClientKind::Kiro,
        vec![home_of(".kiro", true, &[])],
        &["y", "", "", "", "", "12.5", "", ""],
    );
    assert_eq!(answers.pots[0].limit.unwrap().amount, 12.5);
}

#[test]
fn a_priority_is_a_whole_number() {
    let answers = one_client(
        ClientKind::ClaudeCode,
        vec![home_of(".claude", true, &[])],
        &["y", "", "", "", "x", "-2", "", ""],
    );
    assert_eq!(answers.pots[0].priority, -2);
    assert_eq!(answers.pots[0].cost, Cost::Flat);
}

#[test]
fn the_account_is_taken_when_there_is_one_and_picked_when_there_are_several() {
    let homes = vec![home_of(".copilot-a", false, &["first-user", "second-user"])];
    let answers = one_client(
        ClientKind::Copilot,
        homes,
        &["y", "", "", "", "", "", "second-user", "", ""],
    );
    let require = answers.pots[0].require.clone().unwrap();
    assert_eq!(require.contains.as_deref(), Some("second-user"));
    assert_eq!(require.file, "~/.copilot-a/config.json");
}

#[test]
fn an_account_can_be_named_by_hand_where_none_is_known() {
    let homes = vec![home_of(".copilot-a", false, &[])];
    let answers = one_client(
        ClientKind::Copilot,
        homes,
        &["y", "", "", "", "", "", "typed-user", "", ""],
    );
    let require = answers.pots[0].require.clone().unwrap();
    assert_eq!(require.contains.as_deref(), Some("typed-user"));
}

#[test]
fn a_copilot_pot_without_an_account_stands_when_there_is_one_profile() {
    let found = Discovery {
        clients: vec![finding(
            ClientKind::Copilot,
            vec![home_of(".copilot", true, &[])],
        )],
    };
    let (answers, ask) = interviewed(&["solo", "", "y", "", "", "", "", "", "", ""], &found, &[]);
    assert_eq!(answers.pots.len(), 1);
    assert_eq!(answers.pots[0].require, None);
    assert!(!ask.said.contains("Left out"));
}

#[test]
fn a_pot_the_loader_refuses_is_left_out_with_its_reason() {
    let homes = vec![home_of(".copilot", true, &[])];
    let (answers, ask) = {
        let found = Discovery {
            clients: vec![finding(ClientKind::Copilot, homes)],
        };
        interviewed(&[], &found, &[])
    };
    assert!(answers.pots.is_empty());
    assert!(
        ask.said
            .contains("require is empty, but there is more than one profile")
    );
    assert!(ask.said.contains("run setup again"));
}
