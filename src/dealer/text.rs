//! The words a decision is made of: filled-in texts, context and blocks.

use super::{BLOCK_PREFIX, CONTEXT_PREFIX, NONE};
use crate::clients::Decision;
use crate::config::{self, Config, Pot};
use crate::render;

/// A configured text with its values filled in, as one line: a remote, a
/// directory or a window name is not our text, and it must not be able to
/// start a line of its own in what the assistant reads.
pub(super) fn said(text: &str, values: &[(&str, &str)]) -> String {
    render::printable(&config::fill(text, values))
}

/// Lines as the context a hook answers with.
pub(super) fn context(lines: &[String]) -> Decision {
    let lines: Vec<String> = lines
        .iter()
        .map(|line| format!("{CONTEXT_PREFIX}{line}"))
        .collect();
    Decision {
        block: None,
        context: Some(lines.join("\n")),
        ask: false,
    }
}

/// A refusal with its reason.
pub(super) fn block(reason: &str) -> Decision {
    Decision {
        block: Some(format!("{BLOCK_PREFIX}{}", render::printable(reason))),
        context: None,
        ask: false,
    }
}

/// The names of the configured profiles, as a text lists them.
pub(super) fn profile_names(config: &Config) -> String {
    let names: Vec<&str> = config
        .profiles
        .iter()
        .map(|profile| profile.name.as_str())
        .collect();
    names.join(", ")
}

/// The ids of `pots`, as a text or a message lists them; `none` without
/// pots.
pub(crate) fn pot_ids(pots: &[&Pot]) -> String {
    if pots.is_empty() {
        return NONE.to_string();
    }
    let ids: Vec<&str> = pots.iter().map(|pot| pot.id.as_str()).collect();
    ids.join(", ")
}
