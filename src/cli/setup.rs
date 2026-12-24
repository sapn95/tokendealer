//! `tokendealer setup`: discover, ask, write, install the hooks, check.
//!
//! The parts live in [`crate::setup`]. This is the order they run in, and
//! the one place that knows about the terminal, the files of this machine and
//! the other commands.

use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

use super::args::SetupArgs;
use super::install as install_command;
use super::output::Output;
use super::scene::{Caller, Scene};
use crate::clients::ClientKind;
use crate::config::Config;
use crate::dealer::World;
use crate::doctor;
use crate::error::{Error, Result};
use crate::setup::{
    self, Answers, Ask, Decision, Defaults, Discovery, Machine, RemoteGroup, Terminal,
};

/// `tokendealer setup` as the command line starts it: with `--yes` nobody is
/// asked, otherwise standard input has to be a terminal.
pub(super) fn run(args: &SetupArgs) -> Result<Output> {
    let scene = Scene::here()?;
    require_terminal(args.yes, io::stdin().is_terminal())?;
    if args.yes {
        return run_in(&scene, &mut Defaults::new(io::stdout()), args);
    }
    let mut terminal = Terminal::new(io::stdin().lock(), io::stdout());
    run_in(&scene, &mut terminal, args)
}

/// Questions need somebody to answer them: a terminal, or `--yes`, which
/// asks none.
pub(super) fn require_terminal(yes: bool, terminal: bool) -> Result<()> {
    if yes || terminal {
        return Ok(());
    }
    Err(Error::Usage(
        "setup asks questions and needs a terminal; run it in one, or add --yes to take every \
         default without asking"
            .to_string(),
    ))
}

/// The whole of `setup` on `scene`, talking to `ask`. What the person is to
/// read is said through `ask` as it happens; the output is the exit code.
pub(super) fn run_in(scene: &Scene, ask: &mut dyn Ask, args: &SetupArgs) -> Result<Output> {
    let home = scene.dirs.home.as_path();
    let machine = Machine {
        env: scene.env,
        home,
        clients: scene.clients,
    };
    let found = setup::discover(&machine);
    ask.say(&setup::report(&found, home));
    let groups = remote_groups(ask, scene, args);
    ask.menu("");
    let answers = setup::interview(ask, scene.clients, &found, &groups, home);
    let text = setup::render(&answers);
    ask.say(&format!("\nThis is the configuration:\n\n{text}"));
    setup::check(&text)?;
    let file = &scene.dirs.config_file;
    let plan = setup::plan(file, &text)?;
    if args.dry_run {
        return Ok(dry_run(ask, scene, &plan, &answers));
    }
    let proceed = if plan.before.is_some() {
        setup::decide(ask, &plan, args.yes, args.force)?
    } else if setup::confirm(ask, &format!("Write it to {}?", file.display()), true) {
        Decision::Write
    } else {
        Decision::Keep
    };
    match proceed {
        Decision::Keep => {
            ask.say("Nothing was written.");
            return Ok(Output::default());
        }
        // The file is as it should be; a hook install that failed last time
        // still has to be retried, and the check still has to be said.
        Decision::Unchanged => {}
        Decision::Write => {
            let outcome = setup::write(&plan, scene.now)?;
            ask.say(install_command::outcome_line(&plan, &outcome).trim_end());
        }
    }
    finish(ask, scene, &found)
}

/// The groups of remotes below the directory to scan, which is the one
/// `--scan` names, or the one the person names, with the parent of the
/// current directory as the default. Nothing outside it is read, and a
/// directory that is not one is said and skipped.
fn remote_groups(ask: &mut dyn Ask, scene: &Scene, args: &SetupArgs) -> Vec<RemoteGroup> {
    let default = scene
        .cwd
        .parent()
        .map(|dir| setup::tilde(dir, &scene.dirs.home))
        .unwrap_or_default();
    let dir = match &args.scan {
        Some(dir) => scan_dir(dir, scene),
        None => {
            let named = ask.line(
                "Directory to read repository remotes from, for profile rules (- to skip)",
                &default,
            );
            (!named.is_empty() && named != "-").then(|| resolve(&named, scene))
        }
    };
    let Some(dir) = dir else {
        return Vec::new();
    };
    if !dir.is_dir() {
        ask.say(&format!(
            "{} is not a directory; no remotes read.",
            dir.display()
        ));
        return Vec::new();
    }
    ask.say(&format!(
        "Reading the remotes of the repositories below {}, and nothing else.",
        dir.display()
    ));
    let (groups, unreadable) = setup::scan_counting(&dir, &scene.dirs.home);
    if unreadable > 0 {
        ask.say(&format!(
            "{unreadable} directories below it could not be read and were left out."
        ));
    }
    groups
}

/// The directory `--scan` names, as it was given: a name that is not UTF-8
/// is a directory like any other and is not changed on the way. `None` for
/// the words that skip the scan.
pub(super) fn scan_dir(given: &Path, scene: &Scene) -> Option<PathBuf> {
    match given.to_str() {
        Some("" | "-") => None,
        Some(text) => Some(resolve(text, scene)),
        None => Some(scene.cwd.join(given)),
    }
}

/// The directory a person named: `~/` is the home directory, and a relative
/// path starts at the current directory.
fn resolve(named: &str, scene: &Scene) -> PathBuf {
    let expanded = crate::paths::expand_tilde(named, &scene.dirs.home);
    scene.cwd.join(expanded)
}

/// What `--dry-run` does with the configuration: shows what would change
/// where there is a file, and names the hooks that would be offered.
fn dry_run(
    ask: &mut dyn Ask,
    scene: &Scene,
    plan: &crate::clients::FilePlan,
    answers: &Answers,
) -> Output {
    let path = plan.path.display();
    if plan.before.is_some() {
        ask.say(&crate::install::preview(plan));
    }
    ask.say(&format!(
        "--dry-run: nothing was written; the configuration would go to {path}."
    ));
    let kinds = kinds_of(answers);
    if !kinds.is_empty() {
        let names: Vec<String> = kinds.iter().map(ToString::to_string).collect();
        let word = &scene.program.word;
        ask.say(&format!(
            "Then setup would offer the hooks of {}, as `{word} install <client> --apply` does.",
            names.join(", ")
        ));
    }
    Output::default()
}

/// The clients that have a pot among the answers, in the order of
/// [`ClientKind::ALL`].
fn kinds_of(answers: &Answers) -> Vec<ClientKind> {
    ClientKind::ALL
        .into_iter()
        .filter(|kind| answers.pots.iter().any(|pot| pot.client == *kind))
        .collect()
}

/// After the configuration is written: offer the hooks of each client that
/// has a pot, and end with the summary of `doctor`. The exit code is the one
/// of the first install that failed, and 1 when only a check did.
fn finish(ask: &mut dyn Ask, scene: &Scene, found: &Discovery) -> Result<Output> {
    let config = Config::load(&scene.dirs.config_file)?;
    let code = scene.with_world(&config, None, Caller::Person, |world| {
        let mut code = install_hooks(ask, scene, world, found);
        ask.say("\nChecking what is in place:");
        let checks = doctor::report(world, &scene.cwd);
        ask.say(doctor::render(&checks).trim_end());
        code = code.max(i32::from(!doctor::healthy(&checks)));
        Ok(code)
    })?;
    ask.say(&format!(
        "\nNext: `{} status` shows the pots of the profile that applies in a directory.",
        scene.program.word
    ));
    Ok(Output {
        code,
        ..Output::default()
    })
}

/// Offer the hook install for each client that has a pot, and run the same
/// code `install <client> --apply` runs for each one the person accepts.
/// Returns the first exit code of an install that failed, else 0.
fn install_hooks(ask: &mut dyn Ask, scene: &Scene, world: &World, found: &Discovery) -> i32 {
    let mut code = 0;
    for kind in ClientKind::ALL {
        if !world.config.pots.iter().any(|pot| pot.client == kind) {
            continue;
        }
        let present = found
            .clients
            .iter()
            .any(|client| client.kind == kind && client.program.is_some());
        let question = format!("\nInstall the hooks of {kind} now?");
        if !setup::confirm(ask, &question, present) {
            ask.say(&format!(
                "Skipped; later: `{} install {kind} --apply`.",
                scene.program.word
            ));
            continue;
        }
        let output = install_command::run(world, &scene.program.path, kind, true, false)
            .unwrap_or_else(|error| Output::failure(&error));
        ask.say(output.stdout.trim_end());
        if !output.stderr.is_empty() {
            ask.say(output.stderr.trim_end());
        }
        if code == 0 {
            code = output.code;
        }
    }
    code
}
