//! `tokendealer install`: show and write the hook files a client needs.

use std::path::Path;

use super::output::Output;
use crate::clients::{ClientKind, FilePlan};
use crate::dealer::World;
use crate::error::Result;
use crate::install::{self, Outcome};
use crate::render;

/// `tokendealer install`: show what each hook file would become, and with
/// `apply` write it and say what happened. Nothing is written without
/// `apply`. When a file cannot be written, what was done before it is still
/// shown, and the error ends the command.
pub(super) fn run(
    world: &World,
    exe: &Path,
    client: ClientKind,
    apply: bool,
    remove: bool,
) -> Result<Output> {
    let plans = install::plans(world, client, exe, remove)?;
    if plans.is_empty() {
        return Ok(Output::text(format!(
            "nothing to do: no hook file of {client} holds an entry of ours\n"
        )));
    }
    let mut text = preview(world, client, &plans)?;
    if !apply {
        if plans.iter().any(changes) {
            text.push_str("nothing was written; run again with --apply to write\n");
        }
        return Ok(Output::text(text));
    }
    for plan in &plans {
        match install::apply(plan, world.now) {
            Ok(outcome) => text.push_str(&outcome_line(plan, &outcome)),
            Err(error) => {
                return Ok(Output {
                    stdout: text,
                    ..Output::failure(&error)
                });
            }
        }
    }
    Ok(Output::text(text))
}

/// What every planned file would become, followed by the commands of other
/// authors that are in the way of ours and are left alone.
fn preview(world: &World, client: ClientKind, plans: &[FilePlan]) -> Result<String> {
    let mut text: String = plans.iter().map(install::preview).collect();
    for path in install::foreign_commands(world, client)? {
        text.push_str(&format!(
            "{}: a /{} command of another author; left alone\n",
            path.display(),
            install::COMMAND_NAME
        ));
    }
    Ok(text)
}

/// Whether applying a plan would change anything on disk.
pub(super) fn changes(plan: &FilePlan) -> bool {
    match &plan.before {
        Some(before) => *before != plan.content,
        // No file and no content is a removal with nothing to remove.
        None => !plan.content.is_empty(),
    }
}

/// One line on what `apply` did with a planned file: whether it was written,
/// removed or left as it was, and where the content it replaced is kept.
pub(super) fn outcome_line(plan: &FilePlan, outcome: &Outcome) -> String {
    let path = outcome.path.display();
    let line = match (&outcome.backup, outcome.changed) {
        (_, false) => format!("{path}: unchanged"),
        (Some(backup), true) => format!("{path}: written, backup at {}", backup.display()),
        (None, true) if plan.content.is_empty() => format!("{path}: removed"),
        (None, true) => format!("{path}: written"),
    };
    format!("{}\n", render::printable(&line))
}
