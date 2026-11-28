//! `refresh`: what is said about each pot.

use super::support::{CONFIG, Rig, reading};
use crate::cli::output::Output;
use crate::cli::refresh::{refreshed_line, run};

#[test]
fn refresh_says_so_when_a_client_printed_no_usage() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let line = rig.world(&cwd, |world| refreshed_line(world, "kiro-work", None));
    assert_eq!(
        line,
        "kiro-work: the client kiro (kiro-cli) printed no usage"
    );
}

/// The [`CONFIG`] with its Kiro pot turned into a Copilot pot, whose
/// client has no command that prints usage.
fn copilot_config() -> String {
    let config = CONFIG.replace("client = \"kiro\"", "client = \"copilot\"");
    config.replace(
        "profiles = [\"work\"]",
        "profiles = [\"work\"]\nrequire = [{ file = \"~/.copilot/config.json\" }]",
    )
}

#[test]
fn refresh_of_a_named_pot_whose_client_prints_no_usage_names_the_pot_and_the_client() {
    let rig = Rig::new(Some(&copilot_config()));
    let cwd = rig.dir("elsewhere");
    let named = ["kiro-work".to_string()];
    let output = rig.world(&cwd, |world| run(world, &named)).unwrap();
    let expected = "kiro-work: the client copilot has no command that prints its usage\n";
    assert_eq!(output, Output::text(expected.to_string()));
}

#[test]
fn refresh_shows_a_pot_on_its_new_reading() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let new = Some(reading("kiro-work", 0.25));
    let line = rig.world(&cwd, |world| refreshed_line(world, "kiro-work", new));
    assert_eq!(line, "kiro-work (75% left, resets in 1d)");
}

#[test]
fn refresh_without_a_client_that_prints_usage_says_so() {
    let rig = Rig::new(Some(&copilot_config()));
    let cwd = rig.dir("elsewhere");
    let output = rig.world(&cwd, |world| run(world, &[])).unwrap();
    assert_eq!(
        output,
        Output::text("no pot has a client that prints its usage\n".to_string())
    );
}
