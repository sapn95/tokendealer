//! `run`: the task, from the arguments or from standard input.

use super::support::{Rig, installed};
use crate::cli::handover::{bounded_task, hand_over, task_text};
use crate::clients::RunMode;
use crate::error::{Error, Result};
use crate::exec::RunRequest;

/// An input that must not be asked: the task is in the arguments.
fn unread() -> Result<String> {
    Err(Error::Client("standard input was read".to_string()))
}

#[test]
fn the_task_is_the_arguments_joined_with_spaces() {
    let words = ["Summarise".to_string(), "the README.".to_string()];
    assert_eq!(task_text(&words, unread).unwrap(), "Summarise the README.");
}

#[test]
fn without_arguments_the_task_is_read_from_the_input() {
    let input = || Ok("Summarise the README.\n".to_string());
    assert_eq!(task_text(&[], input).unwrap(), "Summarise the README.\n");
}

#[test]
fn a_task_on_standard_input_is_read_up_to_its_bound() {
    let task = bounded_task("Summarise the README.".as_bytes(), 21).unwrap();
    assert_eq!(task, "Summarise the README.");
    let error = bounded_task("Summarise the README.".as_bytes(), 20).unwrap_err();
    assert!(matches!(error, Error::Usage(_)), "{error:?}");
    assert!(
        error.to_string().contains("longer than 20 bytes"),
        "{error}"
    );
    let big = vec![b'a'; 1024 * 1024 + 1];
    let error = bounded_task(&big[..], 1024 * 1024).unwrap_err();
    assert!(error.to_string().contains("longer than 1 MiB"), "{error}");
    assert!(bounded_task(&big[..1024 * 1024], 1024 * 1024).is_ok());
}

#[test]
fn a_task_that_is_not_utf8_is_refused_as_unreadable() {
    let error = bounded_task(&b"\xff\xfe"[..], 20).unwrap_err();
    assert!(matches!(error, Error::Client(_)), "{error:?}");
}

#[test]
fn a_task_of_white_space_is_a_usage_error() {
    let blank = [" ".to_string(), "\t".to_string()];
    for result in [
        task_text(&blank, unread),
        task_text(&[], || Ok("\n".to_string())),
    ] {
        assert_eq!(result.unwrap_err().exit_code(), 2);
    }
}

#[test]
fn a_dry_run_is_returned_as_text_and_not_printed_on_the_way() {
    let mut rig = Rig::configured();
    let bin = rig.dir("bin");
    installed(&bin, "kiro-cli");
    rig.env
        .insert("PATH".to_string(), bin.to_string_lossy().into_owned());
    let cwd = rig.dir("work/example");
    let request = RunRequest {
        profile: None,
        pot: Some("kiro-work".to_string()),
        mode: RunMode::Read,
        task: "Summarise the README.".to_string(),
        cwd: cwd.clone(),
        timeout_secs: None,
        model: None,
        allow_expensive: false,
    };
    let output = rig
        .world(&cwd, |world| hand_over(world, &request, true))
        .unwrap();
    assert!(
        output.stdout.starts_with("pot: kiro-work (profile work)\n"),
        "{output:?}"
    );
    assert!(output.stdout.ends_with('\n') && !output.stdout.contains("README"));
}
