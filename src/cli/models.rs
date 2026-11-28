//! `tokendealer models`: the models each pot's client offers.

use super::output::Output;
use crate::clients::{ClientKind, Model};
use crate::dealer::World;
use crate::error::Result;
use crate::exec;
use crate::render;

/// `tokendealer models`: for each pot, the models its client offers, one
/// line per pot as `kiro-work (kiro): auto (default, 1x credits),
/// claude-sonnet-5.5 (1.3x credits)`, or with `--json` an object from pot id
/// to its list. A pot whose client failed goes to standard error and decides
/// the exit code, the first failure winning; the others are still asked.
pub(super) fn run(world: &World, pot_ids: &[String], json: bool) -> Result<Output> {
    let asked = exec::models(world, pot_ids)?;
    let mut output = Output::default();
    let mut found = serde_json::Map::new();
    for (id, result) in asked {
        match result {
            Ok(models) if json => {
                found.insert(id, serde_json::to_value(&models).unwrap_or_default());
            }
            Ok(models) => {
                let client = world.config.pot(&id).map(|pot| pot.client);
                output.push_line(&render::printable(&pot_line(&id, client, &models)));
            }
            Err(error) => output.push_pot_failure(&id, &error),
        }
    }
    if json {
        let text =
            serde_json::to_string_pretty(&serde_json::Value::Object(found)).unwrap_or_default();
        output.push_line(&text);
    }
    Ok(output)
}

/// One line of the plain answer: the pot, its client, and its models. The
/// client is left empty for a pot the configuration does not know.
fn pot_line(id: &str, client: Option<ClientKind>, models: &[Model]) -> String {
    let client = client.map_or_else(String::new, |client| client.to_string());
    format!("{id} ({client}): {}", model_names(models))
}

/// Models for one line: each name, with its note in brackets; `none known`
/// when the client named none.
pub(super) fn model_names(models: &[Model]) -> String {
    if models.is_empty() {
        return "none known".to_string();
    }
    let names: Vec<String> = models
        .iter()
        .map(|model| match &model.note {
            Some(note) => format!("{} ({note})", model.id),
            None => model.id.clone(),
        })
        .collect();
    names.join(", ")
}
