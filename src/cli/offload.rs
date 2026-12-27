//! `tokendealer run --offload` and `tokendealer offload`.

use std::path::PathBuf;

use super::output::Output;
use super::scene::Scene;
use crate::config::{self, Config};
use crate::dealer::World;
use crate::error::{Error, Result};
use crate::offload::{self, OffloadRequest};

/// `run --offload`: the framed answer on standard output and the client's
/// failure, if any, as one line on standard error.
pub(super) fn run(world: &World, request: &OffloadRequest) -> Result<Output> {
    let outcome = offload::run(world, request)?;
    let mut output = Output::text(outcome.stdout);
    output.code = outcome.code;
    if let Some(line) = outcome.stderr {
        output.stderr = format!("tokendealer: {}\n", crate::render::printable(&line));
    }
    Ok(output)
}

/// `offload clean`.
pub(super) fn clean(world: &World, all: bool) -> Result<Output> {
    let removed = offload::clean(world, all)?;
    Ok(Output::text(format!(
        "removed {removed} offload director{}\n",
        if removed == 1 { "y" } else { "ies" }
    )))
}

/// `offload markers`.
pub(super) fn markers(
    scan: Option<PathBuf>,
    profile: Option<String>,
    apply: bool,
) -> Result<Output> {
    let scene = Scene::here()?;
    let file = &scene.dirs.config_file;
    let text = config::read_bounded(file)?;
    let config = Config::parse(&text)
        .map_err(|error| Error::Config(format!("{}: {error}", file.display())))?;
    let profile = profile
        .or_else(|| {
            config
                .offload
                .as_ref()
                .and_then(|offload| offload.from.first().cloned())
        })
        .ok_or_else(|| {
            Error::Usage("name the profile with --profile, or set offload.from".to_string())
        })?;
    let home = &scene.dirs.home;
    let scan = scan.unwrap_or_else(|| home.join("git"));
    let asked = offload::MarkerScan {
        file,
        text: &text,
        scan: &scan,
        profile: &profile,
        home,
        now: scene.now,
        apply,
    };
    let report = offload::markers(&config, &asked)?;
    let mut output = Output::default();
    output.push_line(&report.summary);
    output.push_line(if report.written {
        "written into the [offload] table of the configuration; the old file is kept as a backup"
    } else {
        "nothing written; run again with --apply to write them into the configuration"
    });
    Ok(output)
}
