//! `status` and `next`.

use serde_json::json;

use super::support::{CONFIG, Rig};
use crate::cli::status::{NAMED_BECAUSE, next, show};

#[test]
fn a_command_that_no_session_started_marks_no_pot_and_no_mismatch() {
    let rig = Rig::configured();
    let cwd = rig.dir("work/example");
    let table = rig.world(&cwd, |world| show(world, &cwd, false, None, false));
    let expected = "profile: work (directory matches ~/work/*)\n\
                        #  pot        client  left  resets  note\n\
                        1  kiro-work  kiro    -     -       nothing known yet\n";
    assert_eq!(table.unwrap().stdout, expected);
}

#[test]
fn status_marks_a_calling_session_on_a_pot_outside_its_profile() {
    let mut rig = Rig::configured();
    let session = "CLAUDE_CODE_SESSION_ID".to_string();
    rig.env.insert(session, "example-session-1".to_string());
    let cwd = rig.dir("work/example");
    let answer = rig.world(&cwd, |world| show(world, &cwd, true, None, true));
    let answer: serde_json::Value = serde_json::from_str(&answer.unwrap().stdout).unwrap();
    assert_eq!(
        (&answer["own_pot"], &answer["mismatch"]),
        (&json!("claude-private"), &json!(true))
    );
}

#[test]
fn status_for_the_profile_that_applies_anyway_keeps_its_real_reason() {
    let rig = Rig::configured();
    let cwd = rig.dir("work/example");
    let table = rig.world(&cwd, |world| show(world, &cwd, false, Some("work"), false));
    let table = table.unwrap().stdout;
    assert!(
        table.starts_with("profile: work (directory matches ~/work/*)\n"),
        "{table}"
    );
}

#[test]
fn status_as_json_names_another_profile_with_the_reason_that_it_was_named() {
    let rig = Rig::configured();
    let cwd = rig.dir("work/example");
    let answer = rig.world(&cwd, |world| {
        show(world, &cwd, true, Some("private"), false)
    });
    let answer: serde_json::Value = serde_json::from_str(&answer.unwrap().stdout).unwrap();
    let expected = json!({ "name": "private", "because": NAMED_BECAUSE });
    assert_eq!(answer["profile"], expected);
    assert_eq!(answer["pots"][0]["id"], json!("claude-private"));
}

#[test]
fn next_for_a_profile_without_pots_says_that_it_has_none() {
    let config = format!("{CONFIG}\n[[profile]]\nname = \"example\"\n");
    let rig = Rig::new(Some(&config));
    let cwd = rig.dir("elsewhere");
    let refused = rig.world(&cwd, |world| next(world, &cwd, Some("example")));
    let expected = "refused: the profile example has no pots; give it one in the configuration";
    assert_eq!(refused.unwrap_err().to_string(), expected);
}

#[test]
fn next_without_a_profile_names_the_command_that_pins_one() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let refused = rig
        .world(&cwd, |world| next(world, &cwd, None))
        .unwrap_err();
    assert_eq!(refused.exit_code(), 3);
    assert!(
        refused
            .to_string()
            .ends_with("tokendealer profile set <name>"),
        "{refused}"
    );
}
