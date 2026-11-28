//! The `--model` of a task, and the lists of models that `tokendealer models`
//! keeps.

use serde::{Deserialize, Serialize};

use crate::clients::{ClientKind, ExecPlan, Model};
use crate::config::Pot;
use crate::dealer::World;
use crate::error::{Error, Result};
use crate::process;
use crate::store;
use crate::time::Unix;

use super::usage::{pots_to_refresh, usage_plan};
use super::{Chosen, RunRequest, USAGE_TIMEOUT_SECS};

/// The longest model name `--model` takes.
const MAX_MODEL_CHARS: usize = 100;

/// Refuse a `--model` that cannot be meant for the chosen pot: a name with
/// characters no model name has, a pot whose `args` already pick a model,
/// and, where the models of the pot were listed by `tokendealer models` or
/// are known to its adapter, a name that is not among them. Claude Code also
/// takes full model names that nothing lists, so there only the characters
/// are checked.
pub fn check_model(world: &World, chosen: &Chosen, request: &RunRequest) -> Result<()> {
    let Some(model) = request.model.as_deref() else {
        return Ok(());
    };
    if !is_model_name(model) {
        return Err(Error::Usage(format!(
            "{model:?} is not a model name: up to {MAX_MODEL_CHARS} letters, digits and \
             . _ - : / @ [ ], starting with a letter or a digit"
        )));
    }
    let pot = chosen.pot;
    if pot
        .args
        .iter()
        .any(|arg| arg == "--model" || arg.starts_with("--model="))
    {
        return Err(Error::Usage(format!(
            "the pot {} picks its model in its args; leave out --model or take it out of args",
            pot.id
        )));
    }
    if pot.client == ClientKind::ClaudeCode {
        return Ok(());
    }
    check_listed(world, pot, model)
}

/// Whether `model` is spelled like a model name.
fn is_model_name(model: &str) -> bool {
    let plain = |c: char| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@' | '[' | ']')
    };
    // A name that starts with `-` would be read by the client as a flag.
    let starts_well = model
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    starts_well && model.len() <= MAX_MODEL_CHARS && model.chars().all(plain)
}

/// Refuse a `model` that the models known for the pot leave out. Without
/// any known model there is nothing to hold the name against.
fn check_listed(world: &World, pot: &Pot, model: &str) -> Result<()> {
    let known = models_of(world, pot);
    if known.is_empty() || known.iter().any(|known| known.id == model) {
        return Ok(());
    }
    let ids: Vec<&str> = known.iter().map(|known| known.id.as_str()).collect();
    Err(Error::Usage(format!(
        "{} does not offer the model {model}; it offers {} (as listed when \
         `tokendealer models` last ran; run it again if the client has new ones)",
        pot.id,
        ids.join(", ")
    )))
}

/// The store key under which `tokendealer models` keeps what a pot offers.
pub(super) fn models_key(pot_id: &str) -> String {
    format!("models/{}.json", store::safe_name(pot_id))
}

/// What `tokendealer models` stored for a pot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct ModelList {
    /// When the client printed the list.
    pub(super) observed_at: Unix,
    /// The models, in the client's order.
    pub(super) models: Vec<Model>,
}

/// The models a pot offers as far as this machine knows: the list
/// `tokendealer models` stored, else what the adapter knows without asking.
/// A stored list that cannot be read counts as none.
pub(super) fn models_of(world: &World, pot: &Pot) -> Vec<Model> {
    let stored: Option<ModelList> = world.store.read(&models_key(&pot.id)).ok().flatten();
    match stored {
        Some(list) if !list.models.is_empty() => list.models,
        _ => (world.clients)(pot.client).known_models(),
    }
}

/// Ask each named pot, or every pot when `pot_ids` is empty, which models
/// its client offers: the adapter's models command, run like a usage
/// command with the pot's environment and `USAGE_TIMEOUT_SECS`, and its
/// answer stored under `models_key`. A client without such a command
/// answers with what its adapter knows, and nothing is stored. A failure of
/// one pot does not stop the others; an unknown pot id is
/// [`crate::Error::Usage`], and then nothing is started.
pub fn models(world: &World, pot_ids: &[String]) -> Result<Vec<(String, Result<Vec<Model>>)>> {
    let pots = pots_to_refresh(world.config, pot_ids)?;
    let asked = pots.into_iter().map(|pot| {
        let adapter = (world.clients)(pot.client);
        let answer = match adapter.models_command(pot, &world.dirs.home) {
            Some(command) => ask_models(world, pot, command),
            None => Ok(adapter.known_models()),
        };
        (pot.id.clone(), answer)
    });
    Ok(asked.collect())
}

/// Run the models command of one pot and store the list it printed. A
/// client that printed no model is an error: an empty list would read as
/// "nothing to choose from".
fn ask_models(world: &World, pot: &Pot, command: ExecPlan) -> Result<Vec<Model>> {
    let plan = usage_plan(world, pot, command)?;
    let output = process::capture(&plan, &world.dirs.home, USAGE_TIMEOUT_SECS, world.env)?;
    let models = (world.clients)(pot.client).parse_models(&process::strip_ansi(&output));
    if models.is_empty() {
        return Err(Error::Client(format!(
            "{} printed no model list that could be read",
            plan.program
        )));
    }
    let list = ModelList {
        observed_at: world.now,
        models,
    };
    world.store.write(&models_key(&pot.id), &list)?;
    Ok(list.models)
}
