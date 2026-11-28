//! `tokendealer profile`: show which profile applies, pin one, or take a pin
//! back. Also the lookup of "the profile of this command" that `status` and
//! `next` share.

use std::path::Path;

use super::args::{ProfileAction, session_id};
use super::output::Output;
use crate::clients::ClientKind;
use crate::dealer::{self, SessionPot, World};
use crate::error::{Error, Result};
use crate::paths;
use crate::profile::Resolved;
use crate::render;
use crate::store;

/// `tokendealer profile`: show, pin or unpin.
pub(super) fn run(world: &World, cwd: &Path, action: &ProfileAction) -> Result<Output> {
    match action {
        ProfileAction::Show { dir } => show(world, cwd, dir.as_deref()),
        ProfileAction::Set {
            name,
            dir,
            session,
            this_session,
            client,
        } => match session_target(world, session.as_deref(), *client, *this_session)? {
            Some((client, id)) => pin_session(world, client, &id, name),
            None => pin_dir(world, dir.as_deref().unwrap_or(cwd), name),
        },
        ProfileAction::Unset {
            dir,
            session,
            this_session,
            client,
        } => match session_target(world, session.as_deref(), *client, *this_session)? {
            Some((client, id)) => unpin_session(world, client, &id),
            None => unpin_dir(world, dir.as_deref().unwrap_or(cwd)),
        },
    }
}

/// The profile a command of the user works under: that of the client session
/// it was started from, if any, in the directory `cwd`.
pub(super) fn profile_here(world: &World, cwd: &Path) -> Result<Option<Resolved>> {
    let caller = dealer::calling_session(world);
    let session = caller.as_ref().map(|(client, id)| (*client, id.as_str()));
    dealer::session_profile(world, session, cwd)
}

/// The pot the calling session draws from, or `None` for a command that no
/// client session started.
pub(super) fn calling_pot<'a>(world: &World<'a>) -> Option<SessionPot<'a>> {
    let (client, _) = dealer::calling_session(world)?;
    Some(dealer::session_pot(world, client))
}

/// The refusal for a command that needs a profile where none applies.
pub(super) fn no_profile(world: &World) -> Error {
    Error::Policy(format!(
        "no profile applies here; name one with --profile, or pin one with: \
         {} profile set <name>",
        world.program
    ))
}

/// The session a `profile set` or `profile unset` is about, or `None` for a
/// directory. `--this-session` reads the id from the session variable of the
/// client named with `--client`, or of the first client that has one set; it
/// is what the `/td` command of a chat runs, so the chat need not know its id.
pub(super) fn session_target(
    world: &World,
    session: Option<&str>,
    client: Option<ClientKind>,
    this_session: bool,
) -> Result<Option<(ClientKind, String)>> {
    if this_session {
        let found = match client {
            Some(kind) => session_of(world, kind),
            None => ClientKind::ALL
                .into_iter()
                .find_map(|kind| session_of(world, kind)),
        };
        return found
            .map(Some)
            .ok_or_else(|| Error::Usage(no_session_here(world, client)));
    }
    match (session, client) {
        (Some(id), Some(kind)) => Ok(Some((kind, id.to_string()))),
        (None, Some(kind)) => Err(Error::Usage(format!(
            "--client {kind} needs --session <id> or --this-session"
        ))),
        _ => Ok(None),
    }
}

/// The session of `kind` this process runs in: what its session variable
/// holds, when that is a usable id.
fn session_of(world: &World, kind: ClientKind) -> Option<(ClientKind, String)> {
    let name = (world.clients)(kind).session_env()?;
    let id = (world.env)(name).filter(|id| session_id(id).is_ok())?;
    Some((kind, id))
}

/// Why `--this-session` found no session: the variables it read, none of
/// which holds a usable id. Their values are never printed.
fn no_session_here(world: &World, client: Option<ClientKind>) -> String {
    let kinds = client.map_or_else(|| ClientKind::ALL.to_vec(), |kind| vec![kind]);
    let names: Vec<String> = kinds
        .into_iter()
        .filter_map(|kind| (world.clients)(kind).session_env())
        .map(|name| format!("`{name}`"))
        .collect();
    format!(
        "--this-session found no session here: none of {} holds a session id; \
         run it inside a chat, or name the session with --session",
        names.join(", ")
    )
}

/// `profile show`: the profile and why, as `work (directory matches
/// ~/work/*)`, or `none` with the command that sets one. A directory named
/// with `--dir` is looked at on its own; without it the calling session's
/// pin counts as well. The reason can quote a remote or a directory, which
/// is not our text, so the line is made printable.
pub(super) fn show(world: &World, cwd: &Path, dir: Option<&Path>) -> Result<Output> {
    let profile = match dir {
        Some(dir) => dealer::session_profile(world, None, dir)?,
        None => profile_here(world, cwd)?,
    };
    let line = match profile {
        Some(profile) => format!("{} ({})", profile.profile, profile.because()),
        None => format!(
            "none (no rule matches and nothing is pinned; pin a profile with: \
             {} profile set <name>)",
            world.program
        ),
    };
    let mut output = Output::default();
    output.push_line(&render::printable(&line));
    Ok(output)
}

/// `profile set <name> --client <client> --session <id>`: pin a session.
pub(super) fn pin_session(
    world: &World,
    client: ClientKind,
    id: &str,
    name: &str,
) -> Result<Output> {
    dealer::pin_session(world, client, id, name)?;
    let id = store::safe_name(id);
    Ok(Output::text(format!(
        "pinned {name} to the {client} session {id}\n"
    )))
}

/// `profile set <name> [--dir <dir>]`: pin a directory.
fn pin_dir(world: &World, dir: &Path, name: &str) -> Result<Output> {
    dealer::pin_dir(world, dir, name)?;
    Ok(Output::text(format!(
        "pinned {name} to {}\n",
        shown_dir(dir)
    )))
}

/// `profile unset [--dir <dir>]`: remove the pin of a directory.
fn unpin_dir(world: &World, dir: &Path) -> Result<Output> {
    let dir_text = shown_dir(dir);
    Ok(Output::text(if dealer::unpin_dir(world, dir)? {
        format!("removed the pin of {dir_text}\n")
    } else {
        format!("{dir_text} has no pin\n")
    }))
}

/// `profile unset --client <client> --session <id>`: take the pin of a
/// session back. The id is shown as the state directory names it, so that
/// nothing from the command line is printed as it came.
fn unpin_session(world: &World, client: ClientKind, id: &str) -> Result<Output> {
    let removed = dealer::unpin_session(world, client, id)?;
    let id = store::safe_name(id);
    Ok(Output::text(if removed {
        format!("removed the pin of the {client} session {id}\n")
    } else {
        format!("the {client} session {id} has no pin\n")
    }))
}

/// A directory from the command line as a pin names it, on one line.
fn shown_dir(dir: &Path) -> String {
    render::printable(&paths::normalize(&dealer::resolved_dir(dir)))
}
