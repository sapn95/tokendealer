//! Writing the answers as configuration text.
//!
//! The text is generated here, not serialised, so that it carries comments
//! like `examples/config.toml` does. The configuration loader is the judge of
//! it: [`check`] parses the text with the real loader, and nothing is written
//! that does not pass.

use super::answers::{Answers, PotAnswer};
use crate::config::{Config, Cost, OnMismatch, Unit, UnknownProfile};
use crate::error::Result;
use crate::render::printable;

/// What the file starts with.
const HEADER: &str = "\
# tokendealer configuration, written by `tokendealer setup`.
#
# Edit it by hand whenever you like, then run `tokendealer config check`,
# which reads it back and says what it understood. A key it does not know is
# an error, so a misspelt rule cannot go unnoticed. `tokendealer config
# example` prints every key there is, each with a comment and its default;
# a key that is not in this file has that default.
version = 1
";

/// The comment above `unknown_profile`.
const UNKNOWN_PROFILE_COMMENT: &str = "\
# What a hook does when no rule and no pin names a profile:
#   \"ask\"     the assistant is told to ask you and to record the answer
#   \"block\"   the prompt is refused until you pin a profile
#   \"ignore\"  nothing";

/// The comment above `on_mismatch`.
const ON_MISMATCH_COMMENT: &str = "\
# What a hook does when a session runs on a pot its profile may not use:
# \"warn\", \"block\" or \"ignore\".";

/// The comment above the first profile.
const PROFILE_COMMENT: &str = "\
# A profile is a context that must not mix with the others. Profiles are tried
# in the order written and the first one with a matching rule wins, so put the
# stricter profile first.";

/// The comment above the first pot.
const POT_COMMENT: &str = "\
# A pot is one quota: a subscription, a seat, a budget. Among equal pots the
# one written first is used first.";

/// The whole configuration text for `answers`.
pub fn render(answers: &Answers) -> String {
    let mut text = String::from(HEADER);
    text.push_str("\n[settings]\n");
    text.push_str(UNKNOWN_PROFILE_COMMENT);
    text.push('\n');
    let unknown = match answers.settings.unknown_profile {
        UnknownProfile::Ask => "ask",
        UnknownProfile::Block => "block",
        UnknownProfile::Ignore => "ignore",
    };
    text.push_str(&format!("unknown_profile = {}\n", quote(unknown)));
    text.push_str(ON_MISMATCH_COMMENT);
    text.push('\n');
    let mismatch = match answers.settings.on_mismatch {
        OnMismatch::Warn => "warn",
        OnMismatch::Block => "block",
        OnMismatch::Ignore => "ignore",
    };
    text.push_str(&format!("on_mismatch = {}\n", quote(mismatch)));
    for (index, profile) in answers.profiles.iter().enumerate() {
        text.push('\n');
        if index == 0 {
            text.push_str(PROFILE_COMMENT);
            text.push('\n');
        }
        text.push_str(&profile_block(&profile.name, &profile.remotes));
    }
    for (index, pot) in answers.pots.iter().enumerate() {
        text.push('\n');
        if index == 0 {
            text.push_str(POT_COMMENT);
            text.push('\n');
        }
        text.push_str(&pot_block(pot));
    }
    text
}

/// One `[[profile]]` table.
fn profile_block(name: &str, remotes: &[String]) -> String {
    let mut text = String::from("[[profile]]\n");
    text.push_str(&format!("name = {}\n", quote(name)));
    text.push_str(
        "# Globs on host/path of the repository's remotes, whatever the case.\n\
         # * is any text, slashes included, and ? is one character.\n",
    );
    text.push_str(&format!("remotes = {}\n", list(remotes)));
    text.push_str(
        "# Globs on the directory a session runs in, such as \"~/work/*\":\n\
         # paths = []\n",
    );
    text
}

/// One `[[pot]]` table.
fn pot_block(pot: &PotAnswer) -> String {
    let mut text = format!(
        "# {} in {}\n[[pot]]\n",
        pot.client,
        printable(&pot.found_at)
    );
    text.push_str(&format!("id = {}\n", quote(&pot.id)));
    text.push_str(&format!("client = {}\n", quote(pot.client.as_str())));
    text.push_str(&format!("profiles = {}\n", list(&pot.profiles)));
    if let Some(home) = &pot.home {
        text.push_str(&format!("home = {}\n", quote(home)));
    }
    let cost = match pot.cost {
        Cost::Flat => "flat",
        Cost::Metered => "metered",
    };
    text.push_str(&format!("cost = {}\n", quote(cost)));
    text.push_str(&format!("priority = {}\n", pot.priority));
    if let Some(limit) = pot.limit {
        let unit = match limit.unit {
            Unit::Credits => "credits",
            Unit::Requests => "requests",
        };
        text.push_str(&format!(
            "limit = {{ amount = {}, unit = {} }}\n",
            number(limit.amount),
            quote(unit)
        ));
    }
    if let Some(require) = &pot.require {
        let contains = require.contains.as_deref().map(quote);
        let contains = contains.map_or_else(String::new, |text| format!(", contains = {text}"));
        text.push_str(&format!(
            "require = [{{ file = {}{contains} }}]\n",
            quote(&require.file)
        ));
    }
    text
}

/// A number the way a person writes it: `300`, not `300.0`.
fn number(amount: f64) -> String {
    if amount.fract() == 0.0 && amount.abs() < 1e15 {
        format!("{amount:.0}")
    } else {
        format!("{amount}")
    }
}

/// A list of strings as an inline TOML array.
fn list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| quote(item)).collect();
    format!("[{}]", quoted.join(", "))
}

/// A TOML basic string: quoted, with the backslash, the quote and every
/// control character escaped, so that no answer can end the string early or
/// add a line to the file.
pub(super) fn quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            c if c.is_control() => quoted.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// Parse configuration text with the real loader, which holds every rule of
/// the file. Nothing is written that this refuses.
pub fn check(text: &str) -> Result<Config> {
    Config::parse(text)
}

/// Whether one pot stands next to the profiles `names` on its own: the text
/// of a configuration with only those and this pot, read by the loader. This
/// is how a rule that needs an answer the person did not give, such as the
/// account a Copilot pot proves, is told apart from an answer that is fine.
pub(super) fn check_pot(names: &[String], pot: &PotAnswer) -> Result<()> {
    let mut text = String::from("version = 1\n");
    for name in names {
        text.push_str(&format!("\n[[profile]]\nname = {}\n", quote(name)));
    }
    text.push('\n');
    text.push_str(&pot_block(pot));
    check(&text).map(|_| ())
}
