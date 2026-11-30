//! `tokendealer hook`: the answer to a client's hook event.

use super::guard::read_payload;
use super::output::Output;
use super::scene::{Caller, Configuration, Scene, configuration};
use crate::clients::{Client, ClientKind, Decision, EventKind, prompt_names_any};
use crate::dealer;
use crate::error::Result;

/// `tokendealer hook`: answer the payload on standard input, or nothing
/// when none arrives.
pub(super) fn run(client: ClientKind, event_arg: Option<&str>) -> Result<Output> {
    let scene = Scene::here()?;
    match read_payload() {
        Some(payload) => answer(&scene, client, event_arg, &payload),
        None => Ok(Output::default()),
    }
}

/// Answer a client hook: nothing without a configuration file, the one line
/// about a broken one on session start, and otherwise what
/// [`dealer::handle`] decides, written the way the client reads it.
pub(super) fn answer(
    scene: &Scene,
    client: ClientKind,
    event_arg: Option<&str>,
    payload: &str,
) -> Result<Output> {
    let adapter = (scene.clients)(client);
    let config = match configuration(&scene.dirs.config_file) {
        Configuration::Loaded(config) => config,
        Configuration::Missing => return Ok(Output::default()),
        Configuration::Broken => return broken_config_answer(scene, adapter, event_arg, payload),
    };
    scene.with_world(
        &config,
        Some(dealer::HOOK_MAX_BYTES),
        Caller::Client,
        |world| {
            let mut event = adapter.parse_event(event_arg, payload)?;
            // The words come from the user's own file: a project file cannot
            // set them, so the configuration as loaded is the one to ask.
            if event.kind == EventKind::PromptSubmit {
                event.override_asked = prompt_names_any(payload, &config.settings.override_words);
            }
            let decision = dealer::handle(world, &event);
            Ok(adapter.render(&event, &decision).into())
        },
    )
}

/// What a hook answers while the configuration cannot be read: on session
/// start one line of context that says so, and nothing on any other event. A
/// prompt is never refused over it: without rules there is nothing to
/// refuse by. A handed-over task hears nothing, as from every hook.
fn broken_config_answer(
    scene: &Scene,
    adapter: &dyn Client,
    event_arg: Option<&str>,
    payload: &str,
) -> Result<Output> {
    let event = adapter.parse_event(event_arg, payload)?;
    if event.kind != EventKind::SessionStart || dealer::handed_over(scene.env) {
        return Ok(Output::default());
    }
    let context = format!(
        "[tokendealer] The configuration cannot be read, so no profile rules are applied. \
         Run: {} config check",
        scene.program.word
    );
    let decision = Decision {
        block: None,
        context: Some(context),
        ask: false,
    };
    Ok(adapter.render(&event, &decision).into())
}
