//! Lifting the mismatch guard of one session, at the user's word.
//!
//! A session outside its profile is warned, blocked or held to handing work
//! over, as `settings.on_mismatch` says. Sometimes the user wants the work
//! done right there anyway: a token that runs out, a task that cannot wait
//! for another client. Writing one of `settings.override_words` in a prompt
//! of that session lifts the guard for the rest of the session. The word has
//! to come from a prompt, which only the user writes; tool output and files
//! never reach a prompt hook. Every override, and every tool call that goes
//! through because of one, is a line in [`OVERRIDES_LOG`].

use super::hook::Scene;
use super::outside::is_outside;
use super::session::SessionPot;
use super::text::said;
use super::{NONE, World};
use crate::clients::EventKind;
use crate::config::OnMismatch;
use crate::profile::Resolved;
use crate::store::{OVERRIDES_LOG, Session, safe_name};
use crate::time;

/// Whether the guard of the session in `scene` is lifted. It is when the
/// session is outside its profile under a guard that does something, has an
/// id to remember by, and either its `record` holds an override already or
/// this is a prompt that asks for one. A new override is logged first and
/// then written to the record; when either fails the guard stays, because an
/// override that nobody can trace back is not one. A logged override whose
/// record could not be written is asked for again by the next prompt that
/// holds the word.
pub(super) fn in_force(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    pot: SessionPot,
    record: Option<&Session>,
) -> bool {
    if world.config.settings.on_mismatch == OnMismatch::Ignore || !is_outside(profile, pot) {
        return false;
    }
    let Some((client, id)) = scene.session() else {
        return false;
    };
    if record.is_some_and(|record| record.override_since.is_some()) {
        return true;
    }
    if !(scene.kind == EventKind::PromptSubmit && scene.override_asked) {
        return false;
    }
    if !log(world, scene, profile, pot, "override", None) {
        return false;
    }
    let since = world.now;
    world
        .store
        .update_session(client, id, |record| {
            record.override_since.get_or_insert(since);
        })
        .is_ok()
}

/// Log a tool call that goes through because the guard is lifted. A line
/// that cannot be written does not stop the call: the override itself was
/// logged when it was given.
pub(super) fn log_tool(world: &World, scene: &Scene, profile: &Resolved, pot: SessionPot) {
    let tool = scene.tool.map(|tool| tool.name.as_str());
    let _ = log(world, scene, profile, pot, "tool", Some(tool.unwrap_or("")));
}

/// What a session is told once its guard is lifted: `texts.override_notice`.
pub(super) fn notice(world: &World, profile: &Resolved, pot: SessionPot) -> String {
    let values = [
        ("pot", pot.pot().map_or(NONE, |pot| pot.id.as_str())),
        ("profile", profile.profile.as_str()),
    ];
    said(&world.config.settings.texts.override_notice, &values)
}

/// The key the notice is remembered by.
pub(super) fn notice_key(profile: &Resolved, pot: SessionPot) -> String {
    let pot = pot.pot().map_or(NONE, |pot| pot.id.as_str());
    format!("override/{}/{pot}", profile.profile)
}

/// Write one line to [`OVERRIDES_LOG`]: the time, what happened, the client,
/// the session, the profile and the pot, and for a tool call the tool's
/// name. Names a client chose are written as [`safe_name`] makes them, so a
/// line stays one line of plain words. Nothing of a prompt or a tool input
/// is in it. Returns whether the line was written.
fn log(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    pot: SessionPot,
    what: &str,
    tool: Option<&str>,
) -> bool {
    let Some((client, id)) = scene.session() else {
        return false;
    };
    let pot = pot.pot().map_or(NONE, |pot| pot.id.as_str());
    let mut line = format!(
        "{} {what} client={} session={} profile={} pot={pot}",
        time::format_rfc3339(world.now),
        client.as_str(),
        safe_name(id),
        profile.profile,
    );
    if let Some(tool) = tool {
        line.push_str(" tool=");
        line.push_str(&safe_name(tool));
    }
    world.store.append(OVERRIDES_LOG, &line).is_ok()
}
