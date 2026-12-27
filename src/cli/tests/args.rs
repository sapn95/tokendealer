//! What clap accepts and refuses.

use clap::Parser;

use super::support::args;
use crate::cli::args::{Cli, Command};
use crate::cli::command;

#[test]
fn a_timeout_of_zero_seconds_is_a_usage_error() {
    let line = args(&["tokendealer", "run", "--timeout", "0", "--", "Example"]);
    let output = command(&line);
    assert_eq!((output.code, output.stdout.as_str()), (2, ""), "{output:?}");
    assert!(
        output.stderr.contains("give it at least 1 second"),
        "{output:?}"
    );
}

#[test]
fn a_timeout_that_is_no_number_is_a_usage_error() {
    let line = args(&["tokendealer", "run", "--timeout", "soon", "--", "Example"]);
    assert_eq!(command(&line).code, 2);
}

#[test]
fn a_model_without_a_pot_is_a_usage_error() {
    let line = args(&["tokendealer", "run", "--model", "auto", "--", "Example"]);
    let refused = command(&line);
    assert_eq!(refused.code, 2);
    assert!(refused.stderr.contains("--pot"), "{}", refused.stderr);
}

#[test]
fn a_timeout_of_one_second_is_taken() {
    let line = args(&["tokendealer", "run", "--timeout", "1", "--", "Example"]);
    let parsed = Cli::try_parse_from(line).unwrap();
    let timeout = match parsed.command {
        Command::Run(run) => run.timeout,
        _ => None,
    };
    assert_eq!(timeout, Some(1));
}

#[test]
fn the_help_of_next_says_which_pot_it_prints_and_that_run_asks_more() {
    let line = args(&["tokendealer", "next", "--help"]);
    let help = command(&line).stdout;
    assert!(help.contains("first usable pot of the profile"), "{help}");
    assert!(
        help.contains("not always where `run` sends a task"),
        "{help}"
    );
}

#[test]
fn data_free_and_keep_need_offload_and_offload_takes_no_dry_run() {
    for line in [
        &["tokendealer", "run", "--data-free", "--", "Example"][..],
        &["tokendealer", "run", "--keep", "--", "Example"][..],
        &[
            "tokendealer",
            "run",
            "--offload",
            "--dry-run",
            "--",
            "Example",
        ][..],
    ] {
        assert!(Cli::try_parse_from(args(line)).is_err(), "{line:?}");
    }
}

#[test]
fn an_offload_leaves_the_mode_open_for_its_own_default() {
    let line = args(&[
        "tokendealer",
        "run",
        "--offload",
        "--data-free",
        "--keep",
        "--",
        "Example",
    ]);
    let Command::Run(run) = Cli::try_parse_from(line).unwrap().command else {
        panic!("expected run");
    };
    assert!(run.offload && run.data_free && run.keep);
    assert_eq!(run.mode, None);
}

#[test]
fn offload_clean_and_markers_parse() {
    for line in [
        &["tokendealer", "offload", "clean"][..],
        &["tokendealer", "offload", "clean", "--all"][..],
        &["tokendealer", "offload", "markers"][..],
        &[
            "tokendealer",
            "offload",
            "markers",
            "--scan",
            "/x",
            "--profile",
            "work",
            "--apply",
        ][..],
    ] {
        let parsed = Cli::try_parse_from(args(line));
        assert!(
            matches!(
                parsed,
                Ok(Cli {
                    command: Command::Offload { .. },
                    ..
                })
            ),
            "{line:?}"
        );
    }
}

#[test]
fn a_handed_over_task_may_not_run_the_offload_commands() {
    for line in [
        &["tokendealer", "offload", "clean"][..],
        &["tokendealer", "offload", "markers", "--apply"][..],
    ] {
        assert!(!crate::cli::handover_may_run(&words(line)), "{line:?}");
    }
    assert!(crate::cli::handover_may_run(&words(&[
        "tokendealer",
        "status"
    ])));
}

/// A command line as the handover check reads it.
fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|word| (*word).to_string()).collect()
}
