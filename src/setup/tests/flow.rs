//! The interview: every question's default, and the answers that change it.

use std::path::PathBuf;

use crate::clients::{self, ClientKind};
use crate::config::{Cost, Limit, OnMismatch, Require, Unit, UnknownProfile};
use crate::setup::ask::Scripted;
use crate::setup::{
    Answers, ClientFinding, DEFAULT_PROFILES, Discovery, HomeFinding, PotAnswer, Program,
    RemoteGroup, interview,
};

/// The home directory of the invented machine.
const HOME: &str = "/home/example-user";

/// A directory of a client.
pub(super) fn home_of(dir: &str, is_default: bool, accounts: &[&str]) -> HomeFinding {
    HomeFinding {
        dir: PathBuf::from(HOME).join(dir),
        is_default,
        exists: true,
        hooks: false,
        accounts: accounts.iter().map(ToString::to_string).collect(),
    }
}

/// A client with its program on `PATH` and these directories.
pub(super) fn finding(kind: ClientKind, homes: Vec<HomeFinding>) -> ClientFinding {
    ClientFinding {
        kind,
        program: Some(Program {
            name: kind.as_str().to_string(),
            path: PathBuf::from("/opt/example/bin").join(kind.as_str()),
            version: None,
        }),
        homes,
    }
}

/// What a machine with all three clients looks like: Claude Code and Kiro
/// at their defaults, Copilot at its default and at `.copilot-work`, which is
/// signed in.
pub(super) fn machine() -> Discovery {
    Discovery {
        clients: vec![
            finding(ClientKind::ClaudeCode, vec![home_of(".claude", true, &[])]),
            finding(ClientKind::Kiro, vec![home_of(".kiro", true, &[])]),
            finding(
                ClientKind::Copilot,
                vec![
                    home_of(".copilot", true, &[]),
                    home_of(".copilot-work", false, &["example-work-login"]),
                ],
            ),
        ],
    }
}

/// Two groups of remotes.
fn groups() -> Vec<RemoteGroup> {
    let group = |key: &str, repos| RemoteGroup {
        key: key.to_string(),
        pattern: format!("{key}/*"),
        repos,
    };
    vec![
        group("git.example.com/team", 2),
        group("code.example.com/example-user", 1),
    ]
}

/// The interview of `found` and `groups` with these answers.
pub(super) fn interviewed(
    answers: &[&str],
    found: &Discovery,
    groups: &[RemoteGroup],
) -> (Answers, Scripted) {
    let mut ask = Scripted::new(answers);
    let answers = interview(&mut ask, clients::client, found, groups, HOME.as_ref());
    (answers, ask)
}

#[test]
fn enter_for_every_question_gives_two_profiles_and_the_pots_that_can_stand() {
    let (answers, ask) = interviewed(&[], &machine(), &groups());
    let profiles: Vec<&str> = answers.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(profiles.join(" "), DEFAULT_PROFILES);
    assert!(
        answers
            .profiles
            .iter()
            .all(|profile| profile.remotes.is_empty())
    );
    assert_eq!(answers.settings.unknown_profile, UnknownProfile::Ask);
    assert_eq!(answers.settings.on_mismatch, OnMismatch::Warn);
    // The default Copilot directory is not signed in, and with two profiles
    // a Copilot pot has to prove its account: that pot cannot stand.
    let ids: Vec<&str> = answers.pots.iter().map(|pot| pot.id.as_str()).collect();
    assert_eq!(ids, ["claude-code", "kiro", "copilot-work"]);
    assert!(ask.said.contains("Left out the pot copilot in ~/.copilot"));
    assert_eq!(ask.left(), 0);
}

#[test]
fn a_pot_takes_every_profile_unless_its_directory_is_named_after_one() {
    let (answers, _) = interviewed(&[], &machine(), &[]);
    let profiles = |id: &str| -> Vec<String> {
        answers
            .pots
            .iter()
            .find(|pot| pot.id == id)
            .unwrap()
            .profiles
            .clone()
    };
    assert_eq!(profiles("claude-code"), ["work", "private"]);
    assert_eq!(profiles("copilot-work"), ["work"]);
}

#[test]
fn the_default_pot_of_a_client_has_no_home_and_a_second_one_has_its_directory() {
    let (answers, _) = interviewed(&[], &machine(), &[]);
    let home = |id: &str| {
        answers
            .pots
            .iter()
            .find(|pot| pot.id == id)
            .unwrap()
            .home
            .clone()
    };
    assert_eq!(home("claude-code"), None);
    assert_eq!(home("copilot-work").as_deref(), Some("~/.copilot-work"));
}

#[test]
fn profiles_are_named_by_the_person_and_a_bad_name_is_asked_again() {
    let found = Discovery {
        clients: Vec::new(),
    };
    let (answers, ask) = interviewed(&[], &found, &[]);
    assert_eq!(answers.profiles.len(), 2);
    assert!(!ask.said.contains("not a name"));
    let (answers, ask) = interviewed(&["Bad Name", "a a", "x_y", "alpha, beta"], &found, &[]);
    let names: Vec<&str> = answers.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta"]);
    assert!(ask.said.contains("\"Bad\" is not a name"));
    assert!(ask.said.contains("\"a\" is there twice."));
    assert!(ask.said.contains("\"x_y\" is not a name"));
}

#[test]
fn a_profile_needs_a_name() {
    let found = Discovery {
        clients: Vec::new(),
    };
    let (answers, _) = interviewed(&[" , ", "only"], &found, &[]);
    assert_eq!(answers.profiles.len(), 1);
}

#[test]
fn a_name_with_a_quote_or_a_backslash_is_no_name() {
    let found = Discovery {
        clients: Vec::new(),
    };
    let (_, ask) = interviewed(&["a\"b", "a\\b", "ok"], &found, &[]);
    assert!(ask.said.contains("is not a name"));
}

#[test]
fn groups_of_remotes_are_numbered_and_a_group_goes_to_one_profile_only() {
    let found = Discovery {
        clients: Vec::new(),
    };
    // work takes 1, then private is offered what is left, which is the
    // second group as number 1.
    let (answers, ask) = interviewed(&["", "1", "", "1", "", "", ""], &found, &groups());
    assert_eq!(answers.profiles[0].remotes, ["git.example.com/team/*"]);
    assert_eq!(
        answers.profiles[1].remotes,
        ["code.example.com/example-user/*"]
    );
    assert!(
        ask.said
            .contains("1) git.example.com/team (2 repositories)")
    );
    assert!(
        ask.said
            .contains("1) code.example.com/example-user (1 repository)")
    );
}

#[test]
fn nothing_is_taken_for_a_profile_without_an_answer() {
    let found = Discovery {
        clients: Vec::new(),
    };
    let (answers, _) = interviewed(&[], &found, &groups());
    assert!(
        answers
            .profiles
            .iter()
            .all(|profile| profile.remotes.is_empty())
    );
}

#[test]
fn patterns_of_the_persons_own_are_added_after_the_groups() {
    let found = Discovery {
        clients: Vec::new(),
    };
    let (answers, _) = interviewed(
        &["", "2", "git.example.com/*  extra/*", ""],
        &found,
        &groups(),
    );
    assert_eq!(
        answers.profiles[0].remotes,
        [
            "code.example.com/example-user/*",
            "git.example.com/*",
            "extra/*"
        ]
    );
}

#[test]
fn a_number_there_is_no_group_for_is_asked_again() {
    let found = Discovery {
        clients: Vec::new(),
    };
    let (answers, ask) = interviewed(&["", "3", "x", "1 1"], &found, &groups());
    assert_eq!(answers.profiles[0].remotes, ["git.example.com/team/*"]);
    assert!(ask.said.contains("Give numbers from 1 to 2, or nothing."));
}

#[test]
fn the_settings_are_chosen_by_number_or_name() {
    let found = Discovery {
        clients: Vec::new(),
    };
    let (answers, _) = interviewed(&["", "", "", "2", "ignore"], &found, &[]);
    assert_eq!(answers.settings.unknown_profile, UnknownProfile::Block);
    assert_eq!(answers.settings.on_mismatch, OnMismatch::Ignore);
    let (answers, _) = interviewed(&["", "", "", "3", "2"], &found, &[]);
    assert_eq!(answers.settings.unknown_profile, UnknownProfile::Ignore);
    assert_eq!(answers.settings.on_mismatch, OnMismatch::Block);
}

#[test]
fn the_pot_a_person_declines_is_not_written() {
    let one = Discovery {
        clients: vec![finding(
            ClientKind::ClaudeCode,
            vec![home_of(".claude", true, &[])],
        )],
    };
    let (answers, _) = interviewed(&["", "", "", "n"], &one, &[]);
    assert!(answers.pots.is_empty());
}

#[test]
fn a_client_whose_program_is_missing_is_not_set_up_by_default() {
    let mut missing = finding(ClientKind::Kiro, vec![home_of(".kiro", true, &[])]);
    missing.program = None;
    let found = Discovery {
        clients: vec![missing],
    };
    let (answers, _) = interviewed(&[], &found, &[]);
    assert!(answers.pots.is_empty());
    let (answers, _) = interviewed(&["", "", "", "y"], &found, &[]);
    assert_eq!(answers.pots.len(), 1);
}

#[test]
fn a_pot_is_what_was_asked_for() {
    let one = Discovery {
        clients: vec![finding(
            ClientKind::Copilot,
            vec![home_of(".copilot-work", false, &["example-work-login"])],
        )],
    };
    // Profiles by default, no patterns for either, then yes, an id of its own,
    // work only, metered, priority 5, a limit of 300 credits, and the two
    // settings by default.
    let script = [
        "", "", "", "y", "my-pot", "1", "metered", "5", "300", "credits", "", "",
    ];
    let (answers, _) = interviewed(&script, &one, &[]);
    assert_eq!(
        answers.pots,
        [PotAnswer {
            id: "my-pot".to_string(),
            client: ClientKind::Copilot,
            found_at: "~/.copilot-work".to_string(),
            home: Some("~/.copilot-work".to_string()),
            profiles: vec!["work".to_string()],
            cost: Cost::Metered,
            priority: 5,
            limit: Some(Limit {
                amount: 300.0,
                unit: Unit::Credits
            }),
            require: Some(Require {
                file: "~/.copilot-work/config.json".to_string(),
                contains: Some("example-work-login".to_string()),
            }),
        }]
    );
}
