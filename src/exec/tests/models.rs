//! Asking clients which models they offer.

use super::*;

/// What the Kiro stand-in prints for its model list.
#[cfg(unix)]
const KIRO_MODELS: &str = r#"{"models":[{"model_id":"auto","rate_multiplier":1.0,"rate_unit":"Credit"},{"model_id":"example-model-1"}],"default_model":"auto"}"#;

/// Run `act` in the world of `machine` with the real adapters, so that the
/// model command of a client is the one the program would start.
fn with_real_clients<R>(machine: &Machine, act: impl FnOnce(&World) -> R) -> R {
    machine.with(|world| {
        let real = World {
            clients: clients::client,
            ..*world
        };
        act(&real)
    })
}

/// Put a `kiro-cli` on the machine's `PATH` that prints `output` and nothing
/// else, whatever it is asked.
#[cfg(unix)]
fn install_kiro_printing(machine: &mut Machine, output: &str) {
    use std::os::unix::fs::PermissionsExt;
    let bin = machine.dir("bin");
    let program = bin.join("kiro-cli");
    fs::write(&program, format!("#!/bin/sh\ncat <<'END'\n{output}\nEND\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    machine.set("PATH", &bin.to_string_lossy());
}

/// The ids of the models in an answer of [`models`] for one pot.
fn ids(answer: &(String, Result<Vec<Model>>)) -> Vec<&str> {
    let models = answer.1.as_ref().unwrap();
    models.iter().map(|model| model.id.as_str()).collect()
}

#[cfg(unix)]
#[test]
fn the_models_a_client_prints_are_returned_and_stored() {
    let mut machine = machine();
    install_kiro_printing(&mut machine, KIRO_MODELS);
    let asked = ["kiro-work".to_string()];
    let answers = with_real_clients(&machine, |world| models(world, &asked)).unwrap();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].0, "kiro-work");
    assert_eq!(ids(&answers[0]), ["auto", "example-model-1"]);
    let stored = machine.with(|world| models_of(world, world.config.pot("kiro-work").unwrap()));
    let stored: Vec<&str> = stored.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(stored, ["auto", "example-model-1"]);
}

#[cfg(unix)]
#[test]
fn a_client_that_prints_no_model_is_an_error_and_stores_nothing() {
    let mut machine = machine();
    install_kiro_printing(&mut machine, "no models here");
    let asked = ["kiro-work".to_string()];
    let answers = with_real_clients(&machine, |world| models(world, &asked)).unwrap();
    let reason = match &answers[0].1 {
        Err(Error::Client(reason)) => reason.clone(),
        other => panic!("expected a client error, got {other:?}"),
    };
    assert_eq!(reason, "kiro-cli printed no model list that could be read");
    let key = models_key("kiro-work");
    let stored: Option<ModelList> = machine.store.read(&key).unwrap();
    assert_eq!(stored, None);
}

#[test]
fn a_client_without_a_models_command_answers_with_what_its_adapter_knows() {
    let machine = machine();
    let asked = ["claude-private".to_string()];
    let answers = with_real_clients(&machine, |world| models(world, &asked)).unwrap();
    assert_eq!(ids(&answers[0]), ["fable", "opus", "sonnet"]);
    let key = models_key("claude-private");
    let stored: Option<ModelList> = machine.store.read(&key).unwrap();
    assert_eq!(stored, None);
}

#[test]
fn an_unknown_pot_is_a_usage_error_and_nothing_is_started() {
    let machine = machine();
    let asked = ["kiro-work".to_string(), "kiro-hobby".to_string()];
    let result = with_real_clients(&machine, |world| models(world, &asked));
    assert!(matches!(result, Err(Error::Usage(_))));
}

#[test]
fn every_pot_is_asked_when_none_is_named() {
    let machine = machine();
    let answers = with_real_clients(&machine, |world| models(world, &[])).unwrap();
    let pots: Vec<&str> = answers.iter().map(|(pot, _)| pot.as_str()).collect();
    assert_eq!(pots, ["kiro-work", "claude-work", "claude-private"]);
}
