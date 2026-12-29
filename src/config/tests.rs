use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::*;
use crate::clients::{ClientKind, RunMode};
use crate::error::Error;

use super::check::{
    MAX_NAME_CHARS, MAX_QUOTED_CHARS, TEMPLATE_PLACEHOLDERS, home_moves, quote, valid_name,
    valid_pattern, valid_variable,
};
use super::pot_check::{MAX_RESERVE_PERCENT, is_own};
use super::read::{BYTE_ORDER_MARK, MAX_BYTES, UTF16_LE_MARK, is_utf16, text_of};
use super::shape::{UNREADABLE, is_listed_name, line_of, names_in, shape_problem};
use super::texts::placeholders;

/// A small valid configuration. Each negative test replaces one piece of
/// it through [`with`], so that exactly one rule is broken.
const VALID: &str = r#"
version = 1

[settings]
warn_at = [80, 95]

[[profile]]
name = "work"

[[profile]]
name = "private"

[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]
limit = { amount = 1000 }

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
"#;

/// [`VALID`] with one piece exchanged. Fails the test when the piece is
/// not there exactly once, so a fixture cannot drift away from its test.
fn with(old: &str, new: &str) -> String {
    assert_eq!(VALID.matches(old).count(), 1, "{old:?} must occur once");
    VALID.replace(old, new)
}

/// The message of the configuration error that `text` is refused with.
fn refusal(text: &str) -> String {
    match Config::parse(text) {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    }
}

/// The first pot of a configuration that is expected to parse.
fn first_pot(text: &str) -> Pot {
    Config::parse(text).unwrap().pots.remove(0)
}

#[test]
fn the_valid_fixture_parses() {
    let config = Config::parse(VALID).unwrap();
    let names: Vec<&str> = config.profiles.iter().map(|p| p.name.as_str()).collect();
    let ids: Vec<&str> = config.pots.iter().map(|pot| pot.id.as_str()).collect();
    assert_eq!(names, ["work", "private"]);
    assert_eq!(ids, ["kiro-work", "claude-private"]);
}

mod accessors;
mod budget;
mod defaults;
mod example;
mod handover;
mod load;
mod offload;
mod placeholders;
mod pot_arguments;
mod pots;
mod rules;
mod shape;
mod variables;
