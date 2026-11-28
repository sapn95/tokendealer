//! What a session without a profile is told.

use super::World;
use super::hook::Scene;
use super::text::{block, context, profile_names, said};
use crate::clients::{Decision, EventKind};
use crate::config::UnknownProfile;
use crate::install;
use crate::store;

/// Step 4 of [`handle`](super::handle): what a session without a profile is told.
pub(super) fn without_profile(world: &World, scene: &Scene) -> Decision {
    let settings = &world.config.settings;
    let profiles = profile_names(world.config);
    let dir = install::shown_word(&scene.cwd, cfg!(windows));
    match (settings.unknown_profile, scene.kind) {
        (UnknownProfile::Ask, EventKind::PromptSubmit) => {
            let command = pin_command(world, scene, &dir);
            let values = [("profiles", profiles.as_str()), ("command", &command)];
            context(&[said(&settings.texts.ask, &values)])
        }
        (UnknownProfile::Block, EventKind::PromptSubmit | EventKind::PreToolUse) => {
            let command = format!("{} profile set <name> --dir {dir}", world.program);
            let values = [
                ("cwd", dir.as_str()),
                ("profiles", &profiles),
                ("command", &command),
            ];
            refusal_for_want_of_a_profile(world, scene, &values)
        }
        _ => Decision::nothing(),
    }
}

/// What `block` answers an event of a session without a profile, with the
/// `values` its texts are filled with. An event the client can refuse is
/// refused with `texts.block`. A prompt it cannot refuse goes through, so
/// saying "this is refused" there would be wrong; `texts.block_notice` says
/// instead what happens to the tool calls that follow.
fn refusal_for_want_of_a_profile(
    world: &World,
    scene: &Scene,
    values: &[(&str, &str)],
) -> Decision {
    let texts = &world.config.settings.texts;
    if (world.clients)(scene.client).can_block(scene.kind) {
        block(&said(&texts.block, values))
    } else {
        context(&[said(&texts.block_notice, values)])
    }
}

/// The command that records the user's answer to `texts.ask`: a pin on the
/// session where it has an id, else on its directory.
fn pin_command(world: &World, scene: &Scene, dir: &str) -> String {
    let program = world.program;
    match scene.session {
        // The id comes from the client and ends up in a command line. Its
        // safe name is made of characters no shell acts on, and it is the
        // name the record is stored under anyway.
        Some(id) => format!(
            "{program} profile set <name> --client {} {}",
            scene.client,
            session_flag(id)
        ),
        None => format!("{program} profile set <name> --dir {dir}"),
    }
}

/// The `--session` flag of a command line that names the session `id`, with
/// the id as [`store::safe_name`] writes it. The name keeps a leading `-`,
/// which the command line takes for the start of another flag, so then the
/// value is joined to the flag with `=`.
pub(crate) fn session_flag(id: &str) -> String {
    let name = store::safe_name(id);
    if name.starts_with('-') {
        format!("--session={name}")
    } else {
        format!("--session {name}")
    }
}
