//! Whether each client's program and hook files are in place.

use std::path::Path;

use crate::clients::{ClientKind, FilePlan};
use crate::dealer::World;
use crate::install;
use crate::process;

use super::Check;

/// Whether the program of a client is on `PATH`. It is only looked for,
/// never started.
pub(super) fn program_check(world: &World, kind: ClientKind) -> Check {
    let program = (world.clients)(kind).program();
    match process::find_program(program, world.env) {
        Some(path) => Check::passed(format!("{kind}: {program} is at {}", path.display())),
        None => Check::failed(format!("{kind}: {program} is not on PATH")),
    }
}

/// Whether each hook file of a client is what `install` would write for
/// `exe` today. The plan is the judge: it is made from the file as it is, so
/// a plan that would change nothing means the file is in place.
pub(super) fn hook_checks(world: &World, kind: ClientKind, exe: &Path) -> Vec<Check> {
    let foreign = install::foreign_commands(world, kind).unwrap_or_default();
    let notes = foreign.iter().map(|path| {
        Check::note(format!(
            "{kind}: {} is a /{} command of another author, so tokendealer's is not there",
            path.display(),
            install::COMMAND_NAME
        ))
    });
    match install::plans(world, kind, exe, false) {
        Ok(plans) => plans
            .iter()
            .map(|plan| hook_check(world, kind, plan))
            .chain(notes)
            .collect(),
        Err(error) => vec![Check::failed(format!(
            "{kind}: its hook files cannot be looked at: {error}"
        ))],
    }
}

/// Whether one planned hook file already holds what the plan would write.
pub(super) fn hook_check(world: &World, kind: ClientKind, plan: &FilePlan) -> Check {
    let path = plan.path.display();
    if plan.before.as_deref() == Some(plan.content.as_str()) {
        if plan.what == install::COMMAND_PURPOSE {
            let name = install::COMMAND_NAME;
            return Check::passed(format!("{kind}: the /{name} command is in place in {path}"));
        }
        return Check::passed(format!("{kind}: hooks are in place in {path}"));
    }
    let state = match plan.before {
        Some(_) => "is not what install would write",
        None => "is missing",
    };
    Check::failed(format!(
        "{kind}: {path} {state}; run: {} install {kind} --apply",
        world.program
    ))
}
