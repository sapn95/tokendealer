//! Putting the configuration in place.
//!
//! A configuration that is there is somebody's work, so it is never written
//! over silently: what would change is shown, the person is asked, and a
//! backup is kept next to it, named as `install` names its backups.

use std::io;
use std::path::Path;

use super::ask::{Ask, confirm};
use super::mask;
use crate::clients::FilePlan;
use crate::error::{Error, Result};
use crate::install::{self, Outcome};
use crate::time::Unix;

/// What the plan says the file is for.
const PURPOSE: &str = "the tokendealer configuration";

/// What follows the preview of a file whose lines are all hidden.
const REFUSED: &str = "The file that is there is not a valid configuration, so none of its lines \
                       is shown; `tokendealer config check` says what is wrong with it.";

/// What to do about the file that is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Write the new configuration.
    Write,
    /// Leave the file as it is, because the person or the options said no.
    Keep,
    /// The file holds this text already, so there is nothing to write. What
    /// follows the write, such as the hooks, may still be due.
    Unchanged,
}

/// The plan for writing `text` as the configuration at `file`: what the file
/// holds now, which is `None` for a file that is not there, and what it is to
/// hold. The previous content is backed up when it is replaced.
pub fn plan(file: &Path, text: &str) -> Result<FilePlan> {
    Ok(FilePlan {
        path: file.to_path_buf(),
        content: text.to_string(),
        what: PURPOSE.to_string(),
        before: install::read_text(file)?,
        backup: true,
    })
}

/// What carrying out `plan` would change, for a person to read first: the
/// preview `install` gives of a file, with the configuration that is there
/// printed without the values of a pot's `env` and `when_env` and without
/// its comments, or without any of its lines when the configuration loader
/// refuses it. Its lines are the person's own, and those two tables of a pot
/// may hold a token, which is not to be read off a terminal or an
/// assistant's transcript. The new text is the one `setup` has just shown in
/// full, so it is printed as it is.
pub(crate) fn preview(plan: &FilePlan) -> String {
    let shown = install::preview_with(plan, mask::masked, as_it_is);
    match plan.before.as_deref() {
        Some(old) if !mask::readable(old) => format!("{shown}{REFUSED}\n"),
        _ => shown,
    }
}

/// A text of which nothing has to be hidden.
fn as_it_is(text: &str) -> String {
    text.to_string()
}

/// Decide whether `plan` may be carried out.
///
/// A file that is not there is written. One that already holds the text is
/// left alone and said so, as [`Decision::Unchanged`]. Otherwise what would change is shown and:
/// `force` replaces it, `yes` (nobody to ask) refuses with a
/// [`Error::Policy`] that names `--force`, and a person is asked, the answer
/// being no unless they say yes.
pub fn decide(ask: &mut dyn Ask, plan: &FilePlan, yes: bool, force: bool) -> Result<Decision> {
    let path = plan.path.display();
    let Some(before) = plan.before.as_deref() else {
        return Ok(Decision::Write);
    };
    if before == plan.content {
        ask.say(&format!(
            "{path} already holds exactly this; nothing to write."
        ));
        return Ok(Decision::Unchanged);
    }
    ask.say(&format!(
        "A configuration is there already.\n{}",
        preview(plan)
    ));
    if force {
        return Ok(Decision::Write);
    }
    if yes {
        return Err(Error::Policy(format!(
            "{path} is there already and is not written over without being asked; run again \
             with --force to replace it, which keeps a backup, or without --yes to be asked"
        )));
    }
    let replace = confirm(ask, "Replace it? The old file is kept as a backup", false);
    Ok(if replace {
        Decision::Write
    } else {
        Decision::Keep
    })
}

/// Carry out `plan`. A new file is created for its owner only, in a
/// directory made for its owner only, and one that appeared in the meantime
/// is not written over. A file that is replaced is backed up first; its
/// replacement is owner-only from its creation, so it is never readable by
/// others while it is written. A write that fails leaves no file this run
/// made.
pub fn write(plan: &FilePlan, now: Unix) -> Result<Outcome> {
    if plan.before.is_some() {
        let outcome = install::apply_private(plan, now)?;
        restrict(&plan.path)?;
        return Ok(outcome);
    }
    if let Some(dir) = plan.path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        install::create_private_dirs(dir).map_err(|source| Error::io(dir, source))?;
    }
    match install::write_new_private(&plan.path, &plan.content) {
        Ok(()) => Ok(Outcome {
            path: plan.path.clone(),
            changed: true,
            backup: None,
        }),
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
            Err(Error::Config(format!(
                "{} appeared while setup was asking; nothing was written, run it again",
                plan.path.display()
            )))
        }
        Err(source) => Err(Error::io(&plan.path, source)),
    }
}

/// Make the file readable and writable by its owner only, on Unix.
#[cfg(unix)]
fn restrict(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|source| Error::io(path, source))
}

/// Windows has no such mode; the file keeps the access rules of its directory.
#[cfg(not(unix))]
fn restrict(_path: &Path) -> Result<()> {
    Ok(())
}
