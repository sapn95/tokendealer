//! Hiding what a configuration that is already there may hold of secrets.
//!
//! `setup` shows what would change before it replaces a configuration, and
//! the lines of the old file are somebody's own writing. A pot's `env` is
//! where a token may stand, which is why `config check` never prints a value
//! of it; what is shown here ends up in the same scrollback and in the same
//! transcript of an assistant that ran `setup`.

use std::collections::BTreeMap;
use std::ops::Range;

use serde::Deserialize;
use toml::Spanned;

/// What a hidden value is printed as. It is valid TOML, so a masked line
/// still reads as a line of the file, and it has no length to guess from.
const HIDDEN: &str = "\"…\"";

/// What a hidden comment is printed as.
const HIDDEN_COMMENT: &str = "# …";

/// What a line is printed as when nothing of its text may be shown.
const HIDDEN_LINE: &str = "…";

/// The part of a configuration that says where the values of `env` stand.
/// Everything else in the file is passed over.
#[derive(Deserialize)]
struct Shape {
    /// The pots, as the file lists them.
    #[serde(default)]
    pot: Vec<PotShape>,
}

/// The part of a pot that may hold a secret.
#[derive(Deserialize)]
struct PotShape {
    /// The variables the pot sets, each value with the place it is written
    /// at.
    #[serde(default)]
    env: BTreeMap<String, Spanned<String>>,
}

/// The text of a configuration as a preview may print it, with the lines of
/// the original, one for one:
///
/// - every value of a pot's `env` is written as `"…"`, however the file
///   spells the table (inline, under a header of its own, with dotted keys)
///   and the text (quoted either way, over one line or several);
/// - a line that is a comment is written as `# …`: a pot that was commented
///   out still holds what its `env` held;
/// - a text the TOML parser does not read as pots with such an `env` has no
///   line shown at all, each being written as `…`. Where the values stand is
///   the parser's answer, and without it nothing can be told apart from a
///   secret.
///
/// A comment behind a value on the same line stays as it is.
pub(super) fn masked(text: &str) -> String {
    match without_values(text) {
        Some(shown) => shown.split_inclusive('\n').map(without_comment).collect(),
        None => text.split_inclusive('\n').map(hidden_line).collect(),
    }
}

/// Whether [`masked`] can tell the secrets of `text` apart, and so shows its
/// lines.
pub(super) fn readable(text: &str) -> bool {
    without_values(text).is_some()
}

/// `text` with the values of every pot's `env` hidden, or `None` when they
/// cannot be told apart from the rest. One function, so that [`masked`] and
/// [`readable`] cannot come to answer differently.
fn without_values(text: &str) -> Option<String> {
    env_values(text).and_then(|values| without(text, values))
}

/// Where the values of every pot's `env` stand in `text`, as byte ranges that
/// take the quotes along. `None` for a text that is not TOML, or whose pots or
/// `env` tables are of another kind than a configuration has them.
fn env_values(text: &str) -> Option<Vec<Range<usize>>> {
    let shape: Shape = toml::from_str(text).ok()?;
    let values = shape.pot.iter().flat_map(|pot| pot.env.values());
    Some(values.map(Spanned::span).collect())
}

/// `text` with each of `values` replaced by [`HIDDEN`], followed by as many
/// line breaks as the value held, so that the lines stay the same in number.
/// `None` when the ranges do not lie in the text one after the other, which
/// would mean that they are not the places of values at all.
fn without(text: &str, mut values: Vec<Range<usize>>) -> Option<String> {
    values.sort_by_key(|value| value.start);
    let mut shown = String::with_capacity(text.len());
    let mut at = 0;
    for value in values {
        shown.push_str(text.get(at..value.start)?);
        let breaks = text.get(value.start..value.end)?.matches('\n').count();
        shown.push_str(HIDDEN);
        shown.push_str(&"\n".repeat(breaks));
        at = value.end;
    }
    shown.push_str(text.get(at..)?);
    Some(shown)
}

/// A line with its comment hidden when the whole line is one. The line
/// ending is kept.
fn without_comment(line: &str) -> String {
    if line.trim_start().starts_with('#') {
        format!("{HIDDEN_COMMENT}{}", ending(line))
    } else {
        line.to_string()
    }
}

/// What stands for a line of which nothing is shown, with its line ending.
fn hidden_line(line: &str) -> String {
    format!("{HIDDEN_LINE}{}", ending(line))
}

/// The line ending of a line, which may have none when it is the last.
fn ending(line: &str) -> &str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}
