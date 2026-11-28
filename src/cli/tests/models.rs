//! `models`: what each pot's client offers.

use serde_json::json;

use super::support::Rig;
use crate::cli::models::{model_names, run};
use crate::cli::output::Output;
use crate::clients::Model;

/// The models of a Claude Code pot, which the adapter knows without asking.
const CLAUDE_LINE: &str =
    "claude-private (claude-code): fable (alias), opus (alias), sonnet (alias)\n";

#[test]
fn a_pot_whose_client_has_no_models_command_is_listed_with_the_models_the_adapter_knows() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let named = ["claude-private".to_string()];
    let output = rig.world(&cwd, |world| run(world, &named, false)).unwrap();
    assert_eq!(output, Output::text(CLAUDE_LINE.to_string()));
}

#[test]
fn models_as_json_are_an_object_from_pot_id_to_its_list() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let named = ["claude-private".to_string()];
    let output = rig.world(&cwd, |world| run(world, &named, true)).unwrap();
    let answer: serde_json::Value = serde_json::from_str(&output.stdout).unwrap();
    let expected = json!({
        "claude-private": [
            { "id": "fable", "note": "alias" },
            { "id": "opus", "note": "alias" },
            { "id": "sonnet", "note": "alias" },
        ]
    });
    assert_eq!((answer, output.code), (expected, 0));
}

#[test]
fn a_pot_whose_client_failed_goes_to_standard_error_and_the_others_are_still_listed() {
    let mut rig = Rig::configured();
    // No client is installed: the Kiro pot is asked and fails.
    let empty = rig.dir("bin");
    rig.env
        .insert("PATH".to_string(), empty.to_string_lossy().into_owned());
    let cwd = rig.dir("elsewhere");
    let output = rig.world(&cwd, |world| run(world, &[], false)).unwrap();
    assert!(output.stdout.contains(CLAUDE_LINE), "{output:?}");
    assert!(
        output.stderr.starts_with("tokendealer: kiro-work: "),
        "{output:?}"
    );
    assert_ne!(output.code, 0, "{output:?}");
}

#[test]
fn a_model_is_named_with_its_note_in_brackets_and_none_known_stands_for_no_model() {
    let models = [
        Model {
            id: "auto".to_string(),
            note: Some("default, 1x credits".to_string()),
        },
        Model {
            id: "example-model".to_string(),
            note: None,
        },
    ];
    assert_eq!(
        model_names(&models),
        "auto (default, 1x credits), example-model"
    );
    assert_eq!(model_names(&[]), "none known");
}
