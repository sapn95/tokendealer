//! The rules of a configuration that serde cannot express.
//!
//! [`Config::parse`](super::Config::parse) runs these after the shape has
//! been read, so that the rest of the crate may rely on them without checking
//! again. Every message leads with the name of the offending entry and never
//! repeats a value from the file.

use std::collections::{BTreeMap, BTreeSet};

use crate::clients::ClientKind;
use crate::error::{Error, Result};

use super::VERSION;
use super::schema::{Config, Pot, Settings};
use super::texts::check_placeholders;

/// The longest profile name or pot id, in characters.
pub(super) const MAX_NAME_CHARS: usize = 32;

/// The longest piece of the file that an error message repeats.
pub(super) const MAX_QUOTED_CHARS: usize = 48;

/// The placeholders `settings.template` may use; see [`DEFAULT_TEMPLATE`](super::DEFAULT_TEMPLATE).
pub(super) const TEMPLATE_PLACEHOLDERS: [&str; 3] = ["task", "cwd", "access"];

impl Config {
    /// Enforce every rule of [`Config::parse`] that serde cannot express, so
    /// that the rest of the crate may rely on them without checking again.
    pub(super) fn check(&self) -> Result<()> {
        if self.version != VERSION {
            return invalid(format!(
                "version is {}, but this build reads version {VERSION} only",
                self.version
            ));
        }
        self.settings.check()?;
        check_names(
            "profile name",
            self.profiles.iter().map(|p| p.name.as_str()),
        )?;
        check_names("pot id", self.pots.iter().map(|pot| pot.id.as_str()))?;
        if let Some(name) = &self.settings.default_profile
            && !self.has_profile(name)
        {
            return invalid(format!(
                "settings.default_profile names {}, which is not a profile",
                quote(name)
            ));
        }
        self.pots.iter().try_for_each(|pot| pot.check(self))?;
        check_twins(&self.pots)?;
        match &self.offload {
            Some(offload) => offload.check(self),
            None => Ok(()),
        }
    }
}

impl Settings {
    /// Check the switches that serde cannot: a threshold of 0 or 100 would
    /// never or always fire, a task needs time to run, a template without
    /// `{task}` would hand over nothing, a placeholder nobody fills in would
    /// be said as it stands, and an `env_clear` entry that is no name and no
    /// prefix would clear nothing.
    pub(crate) fn check(&self) -> Result<()> {
        if let Some(percent) = self.warn_at.iter().find(|p| !(1..=99).contains(*p)) {
            return invalid(format!(
                "settings.warn_at holds {percent}; each value must be 1 to 99"
            ));
        }
        if self.run_timeout_secs == 0 {
            return invalid("settings.run_timeout_secs is 0; it must be at least 1");
        }
        if !self.template.contains("{task}") {
            return invalid("settings.template does not contain {task}");
        }
        check_placeholders("settings.template", &self.template, &TEMPLATE_PLACEHOLDERS)?;
        self.texts.check()?;
        if let Some(tool) = self.handover_tools.iter().find(|tool| !valid_tool(tool)) {
            return invalid(format!(
                "settings.handover_tools has {}; {TOOL_RULE}",
                quote(tool)
            ));
        }
        if let Some(word) = self
            .override_words
            .iter()
            .find(|word| !valid_override_word(word))
        {
            return invalid(format!(
                "settings.override_words has {}; {OVERRIDE_WORD_RULE}",
                quote(word)
            ));
        }
        match self.env_clear.iter().find(|entry| !valid_pattern(entry)) {
            Some(entry) => invalid(format!(
                "settings.env_clear has {}; {PATTERN_RULE}",
                shown("entry", entry)
            )),
            None => Ok(()),
        }
    }
}

/// A violation of a configuration rule, as the error every check returns.
pub(super) fn invalid<T>(problem: impl Into<String>) -> Result<T> {
    Err(Error::Config(problem.into()))
}

/// Check that every name is well-formed and occurs once. `kind` says what is
/// being named, for the message.
fn check_names<'a>(kind: &str, names: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = BTreeSet::new();
    for name in names {
        if !valid_name(name) {
            return invalid(format!(
                "{kind} {} is not valid: use a-z, 0-9 and -, 1 to {MAX_NAME_CHARS} characters, \
                 starting with a letter or digit",
                quote(name)
            ));
        }
        if !seen.insert(name) {
            return invalid(format!("{kind} {} is used twice", quote(name)));
        }
    }
    Ok(())
}

/// Whether `name` may be a profile name or a pot id. The narrow alphabet
/// keeps a name safe as a file name, as a command-line word and in a message
/// on every system.
pub(super) fn valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME_CHARS
        && name.starts_with(is_name_start)
        && name.chars().all(|c| is_name_start(c) || c == '-')
}

/// Whether a name may start with `c`: a lower-case ASCII letter or a digit.
fn is_name_start(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}

/// What an entry of `handover_tools` has to be, for the message that refuses
/// one.
pub(super) const TOOL_RULE: &str = "an entry is the name a client gives a tool: 1 to 128 characters, no space or control character";

/// Whether `name` may stand in `handover_tools`.
pub(super) fn valid_tool(name: &str) -> bool {
    let printable = |c: char| !c.is_whitespace() && !c.is_control();
    (1..=128).contains(&name.chars().count()) && name.chars().all(printable)
}

/// What an entry of `override_words` has to be, for the message that refuses
/// one.
pub(super) const OVERRIDE_WORD_RULE: &str = "an entry is one word of letters only, 3 to 32 of them";

/// Whether `word` may stand in `override_words`: one word of letters, long
/// enough that it is not typed by accident as part of another sentence.
pub(super) fn valid_override_word(word: &str) -> bool {
    (3..=32).contains(&word.chars().count()) && word.chars().all(char::is_alphabetic)
}

/// Whether `name` can be the name of an environment variable on every system.
pub(super) fn valid_variable(name: &str) -> bool {
    !name.is_empty() && !name.contains(['=', '\0'])
}

/// What an entry of `env_clear` or `env_pass` has to be, for the message that
/// refuses one.
pub(super) const PATTERN_RULE: &str = "an entry is a variable name or the start of one followed by *, \
                            holds neither = nor NUL, and has no * anywhere else";

/// Whether `entry` may stand in `env_clear` or `env_pass`: a variable name,
/// or the start of one followed by a single `*`. A lone `*` is refused: it
/// would cover every variable there is, which is never what a list of
/// account variables is meant to say.
pub(super) fn valid_pattern(entry: &str) -> bool {
    let name = entry.strip_suffix('*').unwrap_or(entry);
    valid_variable(name) && !name.contains('*')
}

/// Refuse two pots that no session could be told apart: a session is matched
/// to a pot by its client, by the client's directory and by `when_env`, so
/// two pots that agree in all three would always both fit. `home` is compared
/// as written, and two pots without one count as the same.
///
/// For a client that cannot be pointed at a directory, `home` is left out of
/// the comparison; see [`home_moves`]. Two such pots with the same `when_env`
/// would start the same command on the same sign-in, whatever profile each
/// is meant for.
fn check_twins(pots: &[Pot]) -> Result<()> {
    let mut seen = BTreeMap::new();
    for pot in pots {
        let home = pot.home.as_deref().filter(|_| home_moves(pot.client));
        if let Some(first) = seen.insert((pot.client, home, &pot.when_env), &pot.id) {
            return invalid(twins(first, pot));
        }
    }
    Ok(())
}

/// Whether a client can be pointed at a directory of its own, and with it at
/// a sign-in of its own: Claude Code through `CLAUDE_CONFIG_DIR`, Copilot
/// through `COPILOT_HOME`. Kiro has one sign-in and no variable that moves
/// it, so a `home` on a Kiro pot changes neither which pot a session is
/// matched to nor which account a handed-over task runs on.
pub(super) fn home_moves(client: ClientKind) -> bool {
    match client {
        ClientKind::ClaudeCode | ClientKind::Copilot => true,
        ClientKind::Kiro => false,
    }
}

/// The refusal for the pot with the id `first` and a later pot `second` that
/// [`check_twins`] found alike. For a client with a movable directory it
/// says what could tell them apart.
///
/// For Kiro it says that one sign-in is one pot, and does not advise a
/// `when_env` entry of the pot's own: any variable would get the file
/// accepted, both pots would still run the same sign-in, and `run` would set
/// the made-up variable for every task of that pot. A second pot is only
/// right where a variable really selects another account, and only the user
/// knows whether their setup has one.
fn twins(first: &str, second: &Pot) -> String {
    let (first, second, client) = (quote(first), quote(&second.id), second.client);
    if home_moves(client) {
        return format!(
            "pots {first} and {second} are both {client} pots with the same home and the same \
             when_env, so no session could be told apart; give one of them a home or a \
             when_env entry of its own"
        );
    }
    format!(
        "pots {first} and {second} are both {client} pots with the same when_env. Kiro has one \
         sign-in and no variable that moves it, so home cannot tell two Kiro pots apart. One \
         kiro-cli sign-in is one pot, so keep one of the two. A second Kiro pot only makes \
         sense behind a when_env variable that really selects another account for kiro-cli; a \
         variable made up for the purpose leaves both pots on the same sign-in"
    )
}

/// A piece of the file for an error message: escaped, so a control character
/// cannot rewrite the terminal, and cut, so a pasted blob cannot bury the
/// message.
pub(super) fn quote(text: &str) -> String {
    let shown: String = text.chars().take(MAX_QUOTED_CHARS).collect();
    if shown.len() < text.len() {
        format!("{shown:?}...")
    } else {
        format!("{shown:?}")
    }
}

/// A name or an entry of the file for an error message, led by what it is:
/// `the entry "EXAMPLE_*"`. One with a `=` in it is not shown. Whoever wrote
/// `NAME=value` where a name belongs put a value behind the `=`, and the
/// value of a variable never goes into a message.
pub(super) fn shown(what: &str, text: &str) -> String {
    if text.contains('=') {
        return format!(
            "one {what} with = in it, which is not shown here because a value may follow the ="
        );
    }
    format!("the {what} {}", quote(text))
}
