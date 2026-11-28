//! The top of the command line: usage errors, help, and how a fault prints.

use super::support::args;
use crate::cli::command;
use crate::cli::output::{Output, fault_line};
use crate::config;
use crate::error::Error;

#[test]
fn an_error_is_printed_as_the_program_name_and_the_message_with_its_exit_code() {
    let output = Output::failure(&Error::Policy("no profile".to_string()));
    let expected = Output {
        stdout: String::new(),
        stderr: "tokendealer: refused: no profile\n".to_string(),
        code: 3,
    };
    assert_eq!(output, expected);
}

#[test]
fn a_mistake_on_the_command_line_ends_with_exit_code_2_on_standard_error() {
    let output = command(&args(&["tokendealer", "example-command"]));
    assert_eq!((output.code, output.stdout.as_str()), (2, ""));
    assert!(
        output.stderr.starts_with("tokendealer: error: "),
        "{output:?}"
    );
}

#[test]
fn help_goes_to_standard_output_and_is_a_success() {
    let output = command(&args(&["tokendealer", "--help"]));
    assert_eq!((output.code, output.stderr.as_str()), (0, ""));
    assert!(
        output.stdout.contains("Usage: tokendealer <COMMAND>"),
        "{output:?}"
    );
}

#[test]
fn the_example_configuration_is_printed_as_it_is() {
    let output = command(&args(&["tokendealer", "config", "example"]));
    assert_eq!(output, Output::text(config::EXAMPLE.to_string()));
}

#[test]
fn the_line_about_a_fault_is_one_line_whatever_the_message_holds() {
    let error = Error::Usage("first\nsecond\u{1b}[31m\ttab".to_string());
    assert_eq!(fault_line(&error), "tokendealer: first second [31m tab\n");
}
