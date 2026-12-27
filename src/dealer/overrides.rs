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
//!
//! With `settings.override_by_asking` the user need not know a word: where
//! the client can ask (Claude Code), a tool call the guard would refuse is
//! put to the user in the client's permission prompt instead. The assistant
//! cannot answer that prompt. The client reports the end of a call only when
//! it ran, so the end of a call that was put to the user means yes, and it
//! lifts the guard as a word does.

use super::hook::Scene;
use super::outside::is_outside;
use super::session::SessionPot;
use super::text::{block, said};
use super::{NONE, World};
use crate::clients::{Decision, EventKind};
use crate::config::OnMismatch;
use crate::profile::Resolved;
use crate::store::{OVERRIDES_LOG, Session, safe_name};
use crate::time;

/// How many tool calls a session record remembers as put to the user. Each
/// question is answered before the next call is made, so a few are plenty;
/// the bound keeps a client that never ends a call from growing the record.
const MAX_ASKED: usize = 8;

/// Tools whose permission Claude Code may decide itself although a hook
/// asks, so that a call of one could run without the user: in auto mode a
/// subagent's hand-back is such a call. They are refused, never asked about.
const NEVER_ASKED: [&str; 1] = ["SubagentHandback"];

/// How a log line says the guard was lifted: by a word in a prompt.
const BY_WORD: &str = "word";

/// How a log line says the guard was lifted: by a yes in the permission
/// prompt.
const BY_DIALOG: &str = "dialog";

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
    if !log(world, scene, profile, pot, "override", Field::By(BY_WORD)) {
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

/// `refusal` of a tool call, or the same text put to the user as a question
/// where `settings.override_by_asking` is on and the client can ask. The
/// call is remembered in the session record first, by the client's id for
/// it; without an id, or when the record cannot be written, the call is
/// refused, because a yes that nothing can tie to its question would be
/// lost.
pub(super) fn or_ask(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    pot: SessionPot,
    refusal: Decision,
) -> Decision {
    let asking = world.config.settings.override_by_asking
        && scene.kind == EventKind::PreToolUse
        && refusal.block.is_some()
        && (world.clients)(scene.client).can_ask(scene.kind)
        && scene
            .tool
            .is_some_and(|tool| !NEVER_ASKED.contains(&tool.name.as_str()))
        && is_outside(profile, pot);
    if !asking {
        return refusal;
    }
    let (Some((client, id)), Some(call)) = (scene.session(), scene.tool_use_id) else {
        return refusal;
    };
    let call = safe_name(call);
    let noted = world.store.update_session(client, id, |record| {
        let asked = &mut record.override_asked_for;
        asked.retain(|known| *known != call);
        asked.push(call.clone());
        let excess = asked.len().saturating_sub(MAX_ASKED);
        asked.drain(..excess);
    });
    if noted.is_err() {
        return refusal;
    }
    Decision {
        ask: true,
        ..block(&question(world, profile, pot))
    }
}

/// Lift the guard of the session in `scene` when the tool call that just
/// ended is one that was put to the user: it ran, so the user said yes. The
/// override is logged first, then the call it let through, and then the
/// override is written to the record, as [`in_force`] does; a call nobody
/// asked about changes nothing. Only the ended call is taken off the list of
/// calls asked about, so that a call asked about at the same time is logged
/// when it ends too.
pub(super) fn confirm(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    pot: SessionPot,
    record: Option<&Session>,
) {
    if world.config.settings.on_mismatch == OnMismatch::Ignore || !is_outside(profile, pot) {
        return;
    }
    let (Some((client, id)), Some(call)) = (scene.session(), scene.tool_use_id) else {
        return;
    };
    let call = safe_name(call);
    let Some(record) = record.filter(|record| record.override_asked_for.contains(&call)) else {
        return;
    };
    // A call asked about while another was pending ends after the first yes
    // lifted the guard: it is logged as a call, and the override stays the
    // one that was logged already.
    let lifted = record.override_since.is_some();
    if !lifted && !log(world, scene, profile, pot, "override", Field::By(BY_DIALOG)) {
        return;
    }
    log_tool(world, scene, profile, pot);
    let since = world.now;
    let _ = world.store.update_session(client, id, |record| {
        record.override_since.get_or_insert(since);
        record.override_asked_for.retain(|known| *known != call);
    });
}

/// Log a tool call that goes through because the guard is lifted. A line
/// that cannot be written does not stop the call: the override itself was
/// logged when it was given.
pub(super) fn log_tool(world: &World, scene: &Scene, profile: &Resolved, pot: SessionPot) {
    let tool = scene.tool.map(|tool| tool.name.as_str());
    let _ = log(
        world,
        scene,
        profile,
        pot,
        "tool",
        Field::Tool(tool.unwrap_or("")),
    );
}

/// What the permission prompt asks: `texts.override_ask`.
fn question(world: &World, profile: &Resolved, pot: SessionPot) -> String {
    let because = profile.because();
    let values = [
        ("pot", pot.pot().map_or(NONE, |pot| pot.id.as_str())),
        ("profile", profile.profile.as_str()),
        ("because", because.as_str()),
    ];
    said(&world.config.settings.texts.override_ask, &values)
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

/// The last field of a line in [`OVERRIDES_LOG`].
enum Field<'a> {
    /// How an override was given: [`BY_WORD`] or [`BY_DIALOG`].
    By(&'a str),
    /// The name of a tool that was called.
    Tool(&'a str),
}

/// Write one line to [`OVERRIDES_LOG`]: the time, what happened, the client,
/// the session, the profile and the pot, then for an override how it was
/// given and for a tool call the tool's name. Names a client chose are
/// written as [`safe_name`] makes them, so a line stays one line of plain
/// words. Nothing of a prompt or a tool input is in it. Returns whether the
/// line was written.
fn log(
    world: &World,
    scene: &Scene,
    profile: &Resolved,
    pot: SessionPot,
    what: &str,
    last: Field,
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
    let (key, value) = match last {
        Field::By(how) => ("by", how),
        Field::Tool(tool) => ("tool", tool),
    };
    line.push_str(&format!(" {key}={}", safe_name(value)));
    world.store.append(OVERRIDES_LOG, &line).is_ok()
}
