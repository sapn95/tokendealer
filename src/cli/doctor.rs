//! `tokendealer doctor`: check configuration, clients and hook files.

use std::path::Path;

use super::output::Output;
use super::scene::Scene;
use crate::config::Config;
use crate::dealer::World;
use crate::doctor;
use crate::error::Result;

/// `tokendealer doctor` as the command line starts it: the full report with
/// a configuration, and without one the short report of
/// [`doctor::without_config`], exit code 1, so that the first command after
/// an install still says what is there and what to do.
pub(super) fn run() -> Result<Output> {
    let scene = Scene::here()?;
    match Config::load(&scene.dirs.config_file) {
        Ok(_) => scene.in_world(|world| Ok(report(world, &scene.cwd))),
        Err(error) => {
            let checks = doctor::without_config(&error, scene.env, scene.clients);
            Ok(Output {
                stdout: doctor::render(&checks),
                code: 1,
                ..Output::default()
            })
        }
    }
}

/// `tokendealer doctor`: the report, and exit code 1 when a check failed.
fn report(world: &World, cwd: &Path) -> Output {
    let checks = doctor::report(world, cwd);
    Output {
        stdout: doctor::render(&checks),
        code: i32::from(!doctor::healthy(&checks)),
        ..Output::default()
    }
}
