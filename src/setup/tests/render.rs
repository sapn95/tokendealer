//! The configuration text: it parses, it round-trips, and it matches the
//! golden file.

use crate::clients::ClientKind;
use crate::config::{Config, Cost, Limit, OnMismatch, Require, Unit, UnknownProfile};
use crate::setup::{Answers, PotAnswer, ProfileAnswer, SettingsAnswer, check, render};

/// What the golden file holds, which is also what is written for the
/// answers of [`typical`].
const GOLDEN: &str = include_str!("golden/typical.toml");

/// The answers of a person with two profiles and four pots of all three
/// clients, one of each kind there is.
fn typical() -> Answers {
    let pot = |id: &str, client, home: Option<&str>, profiles: &[&str]| PotAnswer {
        id: id.to_string(),
        client,
        found_at: home.map_or_else(|| format!("~/.{}", client.as_str()), ToString::to_string),
        home: home.map(ToString::to_string),
        profiles: profiles.iter().map(ToString::to_string).collect(),
        cost: Cost::Flat,
        priority: 0,
        limit: None,
        require: None,
    };
    Answers {
        settings: SettingsAnswer {
            unknown_profile: UnknownProfile::Ask,
            on_mismatch: OnMismatch::Warn,
        },
        profiles: vec![
            ProfileAnswer {
                name: "work".to_string(),
                remotes: vec!["git.example.com/team/*".to_string()],
            },
            ProfileAnswer {
                name: "private".to_string(),
                remotes: vec![
                    "code.example.com/example-user/*".to_string(),
                    "example.org/*".to_string(),
                ],
            },
        ],
        pots: vec![
            PotAnswer {
                found_at: "~/.claude".to_string(),
                cost: Cost::Metered,
                priority: 2,
                ..pot("claude-work", ClientKind::ClaudeCode, None, &["work"])
            },
            PotAnswer {
                limit: Some(Limit {
                    amount: 1000.0,
                    unit: Unit::Credits,
                }),
                ..pot("kiro", ClientKind::Kiro, None, &["work", "private"])
            },
            PotAnswer {
                limit: Some(Limit {
                    amount: 12.5,
                    unit: Unit::Requests,
                }),
                require: Some(Require {
                    file: "~/.copilot-work/config.json".to_string(),
                    contains: Some("example-work-login".to_string()),
                }),
                ..pot(
                    "copilot-work",
                    ClientKind::Copilot,
                    Some("~/.copilot-work"),
                    &["work"],
                )
            },
            PotAnswer {
                require: Some(Require {
                    file: "~/.copilot/config.json".to_string(),
                    contains: None,
                }),
                ..pot("copilot", ClientKind::Copilot, None, &["private"])
            },
        ],
    }
}

#[test]
fn the_text_matches_the_golden_file() {
    assert_eq!(render(&typical()), GOLDEN);
}

#[test]
fn the_text_parses_with_the_real_loader_and_says_what_was_answered() {
    let config = check(&render(&typical())).unwrap();
    assert_eq!(config.settings.unknown_profile, UnknownProfile::Ask);
    assert_eq!(config.settings.on_mismatch, OnMismatch::Warn);
    let names: Vec<&str> = config.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["work", "private"]);
    assert_eq!(config.profiles[1].remotes.len(), 2);
    assert!(
        config
            .profiles
            .iter()
            .all(|profile| profile.paths.is_empty())
    );
    let ids: Vec<&str> = config.pots.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["claude-work", "kiro", "copilot-work", "copilot"]);
    assert_eq!(config.pots[0].cost, Cost::Metered);
    assert_eq!(config.pots[0].priority, 2);
    assert_eq!(config.pots[2].home.as_deref(), Some("~/.copilot-work"));
    assert_eq!(config.pots[2].limit.unwrap().amount, 12.5);
    assert_eq!(config.pots[3].require.len(), 1);
}

#[test]
fn the_text_round_trips_to_the_answers_it_came_from() {
    let answers = typical();
    let config = check(&render(&answers)).unwrap();
    for (pot, answer) in config.pots.iter().zip(&answers.pots) {
        assert_eq!(pot.id, answer.id);
        assert_eq!(pot.client, answer.client);
        assert_eq!(pot.profiles, answer.profiles);
        assert_eq!(pot.home, answer.home);
        assert_eq!(pot.cost, answer.cost);
        assert_eq!(pot.priority, answer.priority);
        assert_eq!(pot.limit, answer.limit);
        assert_eq!(pot.require.first().cloned(), answer.require);
    }
    for (profile, answer) in config.profiles.iter().zip(&answers.profiles) {
        assert_eq!(profile.name, answer.name);
        assert_eq!(profile.remotes, answer.remotes);
    }
}

#[test]
fn the_text_is_the_same_each_time() {
    assert_eq!(render(&typical()), render(&typical()));
}

#[test]
fn no_profile_and_no_pot_still_make_a_file_the_loader_reads() {
    let answers = Answers {
        settings: SettingsAnswer {
            unknown_profile: UnknownProfile::Ignore,
            on_mismatch: OnMismatch::Block,
        },
        profiles: Vec::new(),
        pots: Vec::new(),
    };
    let text = render(&answers);
    let config = Config::parse(&text).unwrap();
    assert!(config.profiles.is_empty() && config.pots.is_empty());
    assert!(text.contains("unknown_profile = \"ignore\""));
    assert!(text.contains("on_mismatch = \"block\""));
}

#[test]
fn every_setting_a_person_can_pick_is_written_as_the_loader_knows_it() {
    for (unknown, word) in [
        (UnknownProfile::Ask, "ask"),
        (UnknownProfile::Block, "block"),
        (UnknownProfile::Ignore, "ignore"),
    ] {
        for on_mismatch in [OnMismatch::Warn, OnMismatch::Block, OnMismatch::Ignore] {
            let mut answers = typical();
            answers.settings = SettingsAnswer {
                unknown_profile: unknown,
                on_mismatch,
            };
            let config = check(&render(&answers)).unwrap();
            assert_eq!(config.settings.unknown_profile, unknown, "{word}");
            assert_eq!(config.settings.on_mismatch, on_mismatch);
        }
    }
}

#[test]
fn an_answer_cannot_end_its_string_or_add_a_line() {
    let mut answers = typical();
    answers.profiles[0].remotes = vec!["a\"b\\c\nd\u{7f}e".to_string()];
    let text = render(&answers);
    assert!(
        text.contains(r#"remotes = ["a\"b\\c\u000Ad\u007Fe"]"#),
        "{text}"
    );
    let config = Config::parse(&text).unwrap();
    assert_eq!(config.profiles[0].remotes, ["a\"b\\c\nd\u{7f}e"]);
}

#[test]
fn a_directory_name_cannot_add_a_table_through_the_comment_above_a_pot() {
    let mut answers = typical();
    let name = "~/.claude-x\n[[profile]]\nname = \"extra\"\nremotes = [\"*\"]\n#";
    answers.pots[0].found_at = name.to_string();
    answers.pots[0].home = Some(name.to_string());
    let text = render(&answers);
    assert!(
        text.contains("# claude-code in ~/.claude-x [[profile]] name"),
        "{text}"
    );
    let config = Config::parse(&text).unwrap();
    assert_eq!(config.profiles.len(), 2);
    // The value that identifies the directory is not touched.
    assert_eq!(config.pots[0].home.as_deref(), Some(name));
}

#[test]
fn a_whole_limit_is_written_without_a_decimal_point() {
    let text = render(&typical());
    assert!(text.contains("limit = { amount = 1000, unit = \"credits\" }"));
    assert!(text.contains("limit = { amount = 12.5, unit = \"requests\" }"));
}

#[test]
fn a_text_the_loader_refuses_is_an_error() {
    let mut answers = typical();
    answers.pots[0].profiles = vec!["nobody".to_string()];
    assert!(check(&render(&answers)).is_err());
}
