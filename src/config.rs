//! The configuration file: profiles, pots and settings.
//!
//! Everything a person may want to change lives here rather than in code. The
//! file is read strictly: an unknown key is an error, because a misspelt rule
//! that is silently ignored is a rule that does not protect anything.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use serde::Deserialize;

use crate::clients::{self, ClientKind, RunMode};
use crate::error::{Error, Result};
use crate::paths;

/// A commented configuration to start from, written by `tokendealer config
/// init` and printed by `tokendealer config example`.
pub const EXAMPLE: &str = include_str!("../examples/config.toml");

/// The only configuration version this build reads.
pub const VERSION: u32 = 1;

/// The wrapper put around a handed-over task. `{task}`, `{cwd}` and `{access}`
/// are filled in.
pub const DEFAULT_TEMPLATE: &str = "\
You are carrying out a task handed over by another coding-assistant session. \
Nobody will answer questions, so make reasonable assumptions and state them.

Working directory: {cwd}
Access: {access}

Task:
{task}

When you are done, reply with the result first, then the files you read or \
changed, then anything left open. Keep it short.";

/// The most text [`Config::load`] reads. A real file is a few kilobytes; the
/// bound keeps a wrong path, such as a log or a device, from filling memory.
const MAX_BYTES: u64 = 1024 * 1024;

/// The longest profile name or pot id, in characters.
const MAX_NAME_CHARS: usize = 32;

/// The most a pot may hold back, so that a typo cannot switch a pot off.
const MAX_RESERVE_PERCENT: u8 = 90;

/// The longest piece of the file that an error message repeats.
const MAX_QUOTED_CHARS: usize = 48;

/// How the variables start that tokendealer reads itself: where its files
/// are, and whether a session is a handed-over task.
const OWN_PREFIX: &str = "TOKENDEALER_";

/// The placeholders `settings.template` may use; see [`DEFAULT_TEMPLATE`].
const TEMPLATE_PLACEHOLDERS: [&str; 3] = ["task", "cwd", "access"];

/// The whole configuration file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Must be [`VERSION`].
    pub version: u32,
    /// Behaviour switches.
    #[serde(default)]
    pub settings: Settings,
    /// Profiles in the order they are tried.
    #[serde(default, rename = "profile")]
    pub profiles: Vec<Profile>,
    /// Pots in the order that breaks ties.
    #[serde(default, rename = "pot")]
    pub pots: Vec<Pot>,
}

/// Behaviour switches, each with a default.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Settings {
    /// What a hook does when nothing names a profile.
    pub unknown_profile: UnknownProfile,
    /// The profile to assume when nothing names one. Wins over `unknown_profile`.
    pub default_profile: Option<String>,
    /// What a hook does when a session's pot is outside its profile.
    pub on_mismatch: OnMismatch,
    /// Whether a session opens with an overview of the pots.
    pub brief: bool,
    /// Percent used at which the session's own pot is mentioned once.
    pub warn_at: Vec<u8>,
    /// Seconds a handed-over task may run.
    pub run_timeout_secs: u64,
    /// The wrapper around a handed-over task; see [`DEFAULT_TEMPLATE`].
    pub template: String,
    /// The most a handed-over task may be allowed to do. `tokendealer run`
    /// refuses a higher `--mode`.
    pub max_mode: RunMode,
    /// Whether a paid-per-use pot may be picked for a task without being named.
    pub run_metered: bool,
    /// Variables removed from the environment of every handed-over task, on
    /// top of the clients' own account variables: names, or prefixes ending
    /// in `*`.
    pub env_clear: Vec<String>,
    /// The sentences the hooks and the hand-over use.
    pub texts: Texts,
}

impl Default for Settings {
    /// What holds when the file has no `[settings]` or leaves a key out:
    /// ask, warn, brief, and a hand-over that may only read and never goes
    /// to a metered pot unasked.
    fn default() -> Self {
        Self {
            unknown_profile: UnknownProfile::Ask,
            default_profile: None,
            on_mismatch: OnMismatch::Warn,
            brief: true,
            warn_at: vec![80, 95],
            run_timeout_secs: 900,
            template: DEFAULT_TEMPLATE.to_string(),
            max_mode: RunMode::Read,
            run_metered: false,
            env_clear: DEFAULT_ENV_CLEAR.iter().map(ToString::to_string).collect(),
            texts: Texts::default(),
        }
    }
}

/// The variables cleared for every handed-over task unless the configuration
/// says otherwise: what selects an account, or the backend an account is
/// looked up on, for any backend a client can be switched to. The clients'
/// own account variables are not listed here; the adapters name those.
///
/// An entry is a prefix where a vendor's tools read a whole family of
/// variables, and a name where a prefix would take more than accounts. A pot
/// that needs one of them names it in its `env` or `env_pass`.
pub const DEFAULT_ENV_CLEAR: [&str; 9] = [
    // Amazon Bedrock: profile, keys, session token, config file.
    "AWS_*",
    // Key, token and base URL, and the project and resource of Vertex and
    // Foundry.
    "ANTHROPIC_*",
    // The switches that send Claude Code to Bedrock, Vertex or Foundry.
    "CLAUDE_CODE_USE_*",
    // Google Vertex: the credentials file, the project, an API key.
    "GOOGLE_*",
    // The project under its older name, which Google's libraries still read.
    "GCLOUD_PROJECT",
    // The directory, account and project of the gcloud CLI, where Google's
    // libraries look for a sign-in when no credentials file is named.
    "CLOUDSDK_*",
    // Microsoft Foundry: tenant, client, secret, certificate, and the
    // directory of the az CLI.
    "AZURE_*",
    // The GitHub CLI, whose sign-in Copilot falls back to: its directory,
    // its host and its tokens.
    "GH_*",
    // The token for a GitHub Enterprise host. A name and not `GITHUB_*`:
    // that prefix would also take what GitHub Actions tells a job about
    // itself.
    "GITHUB_ENTERPRISE_TOKEN",
];

/// Said to the assistant when a session has no profile and `unknown_profile`
/// is `ask`. `{profiles}` and `{command}` are filled in.
pub const TEXT_ASK: &str = "No profile is set for this session. If the user can answer you here, ask before anything else which one applies: {profiles}. Then record the answer by running `{command}`. If nobody can answer, as in a run started with claude -p, choose no profile and do not run that command: do the task and end your reply with one line saying that no profile is set for this session.";

/// The reason given when a prompt or a tool call is refused for want of a
/// profile. `{cwd}`, `{profiles}` and `{command}` are filled in.
pub const TEXT_BLOCK: &str = "no profile is set for {cwd}, so this is refused. Choose one of {profiles} in a terminal: {command}";

/// Said on a prompt when no profile is set, `unknown_profile` is `block`, and
/// the client cannot refuse a prompt: the prompt goes through, and this says
/// what happens next. `{cwd}`, `{profiles}` and `{command}` are filled in.
pub const TEXT_BLOCK_NOTICE: &str = "No profile is set for {cwd}. Every tool call is refused until the user runs this in a terminal: {command} (the profiles are {profiles}). Tell the user so and stop.";

/// Said when a session draws from a pot its profile may not use. `{pot}`,
/// `{profile}`, `{because}` and `{allowed}` are filled in.
pub const TEXT_MISMATCH: &str = "This session draws from {pot}, which the profile {profile} ({because}) may not use. Pots for {profile}: {allowed}. Tell the user before you go on, and do not continue this work in this session.";

/// Said when no configured pot fits a session. `{client}`, `{profile}`,
/// `{because}` and `{allowed}` are filled in.
pub const TEXT_UNKNOWN_POT: &str = "No configured pot matches this {client} session, so it cannot be checked against the profile {profile} ({because}). Pots for {profile}: {allowed}. Tell the user before you go on.";

/// Said once when the session's own pot crosses a `warn_at` threshold.
/// `{pot}`, `{percent}`, `{window}`, `{reset}` and `{next}` are filled in.
pub const TEXT_THRESHOLD: &str = "Pot {pot} has used {percent}% of its {window} window, which resets in {reset}. Next best: {next}.";

/// The last line of the brief, when another pot is the better choice.
/// `{next}` and `{program}` are filled in.
pub const TEXT_HANDOVER: &str = "A self-contained task can go to {next} instead: pipe its text \
     into `{program} run`. `{program} models` lists the models of each pot, for \
     `run --pot <pot> --model <id>`.";

/// What a read-only task is told about its access.
pub const TEXT_ACCESS_READ: &str = "read-only. Do not change files and do not run commands.";

/// What a writing task is told about its access. It holds for every client:
/// each lets such a task create and edit files and run no command. Deleting
/// is named as well: on every client a deletion needs a command, which a
/// writing task may not run. That a `write` task cannot delete was not tried.
pub const TEXT_ACCESS_WRITE: &str =
    "you may create and edit files here. Do not delete files and do not run commands.";

/// What a task without limits is told about its access.
pub const TEXT_ACCESS_FULL: &str = "full. You may change files and run commands.";

/// The sentences tokendealer says, so that wording can change without a
/// release. Each has a default and a fixed set of placeholders in braces; the
/// constants above name them. A text that uses a placeholder it does not have
/// is refused by [`Config::parse`], and [`fill`] puts the values in.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Texts {
    /// See [`TEXT_ASK`].
    pub ask: String,
    /// See [`TEXT_BLOCK`].
    pub block: String,
    /// See [`TEXT_BLOCK_NOTICE`].
    pub block_notice: String,
    /// See [`TEXT_MISMATCH`].
    pub mismatch: String,
    /// See [`TEXT_UNKNOWN_POT`].
    pub unknown_pot: String,
    /// See [`TEXT_THRESHOLD`].
    pub threshold: String,
    /// See [`TEXT_HANDOVER`].
    pub handover: String,
    /// See [`TEXT_ACCESS_READ`].
    pub access_read: String,
    /// See [`TEXT_ACCESS_WRITE`].
    pub access_write: String,
    /// See [`TEXT_ACCESS_FULL`].
    pub access_full: String,
}

impl Default for Texts {
    /// Every text as the constants above word it.
    fn default() -> Self {
        Self {
            ask: TEXT_ASK.to_string(),
            block: TEXT_BLOCK.to_string(),
            block_notice: TEXT_BLOCK_NOTICE.to_string(),
            mismatch: TEXT_MISMATCH.to_string(),
            unknown_pot: TEXT_UNKNOWN_POT.to_string(),
            threshold: TEXT_THRESHOLD.to_string(),
            handover: TEXT_HANDOVER.to_string(),
            access_read: TEXT_ACCESS_READ.to_string(),
            access_write: TEXT_ACCESS_WRITE.to_string(),
            access_full: TEXT_ACCESS_FULL.to_string(),
        }
    }
}

impl Texts {
    /// What a task of this mode is told about its access; fills `{access}` in
    /// the template.
    pub fn access(&self, mode: RunMode) -> &str {
        match mode {
            RunMode::Read => &self.access_read,
            RunMode::Write => &self.access_write,
            RunMode::Full => &self.access_full,
        }
    }

    /// Every text with its key in the file and the placeholders that are
    /// filled in where it is said. The check reads them from this table and
    /// from nowhere else.
    fn all(&self) -> [(&'static str, &str, &'static [&'static str]); 10] {
        [
            ("ask", &self.ask, &["profiles", "command"]),
            ("block", &self.block, &["cwd", "profiles", "command"]),
            (
                "block_notice",
                &self.block_notice,
                &["cwd", "profiles", "command"],
            ),
            (
                "mismatch",
                &self.mismatch,
                &["pot", "profile", "because", "allowed"],
            ),
            (
                "unknown_pot",
                &self.unknown_pot,
                &["client", "profile", "because", "allowed"],
            ),
            (
                "threshold",
                &self.threshold,
                &["pot", "percent", "window", "reset", "next"],
            ),
            ("handover", &self.handover, &["next", "program"]),
            ("access_read", &self.access_read, &[]),
            ("access_write", &self.access_write, &[]),
            ("access_full", &self.access_full, &[]),
        ]
    }

    /// Check that each text uses its own placeholders only.
    fn check(&self) -> Result<()> {
        self.all().into_iter().try_for_each(|(key, text, known)| {
            check_placeholders(&format!("settings.texts.{key}"), text, known)
        })
    }
}

/// Fill in the placeholders of a text: each `{name}` that `values` has is
/// replaced by its value, and one that it does not have stays as it is.
///
/// A placeholder is `{`, then lower-case letters and underscores, then `}`.
/// Any other brace is ordinary text. The text is gone through once and what
/// was filled in is not looked at again, so a value that itself holds
/// `{task}`, as a task or a directory name may, is never expanded.
pub fn fill(text: &str, values: &[(&str, &str)]) -> String {
    let mut filled = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, name, after)) = next_placeholder(rest) {
        filled.push_str(before);
        match values.iter().find(|(known, _)| *known == name) {
            Some((_, value)) => filled.push_str(value),
            None => filled.extend(["{", name, "}"]),
        }
        rest = after;
    }
    filled.push_str(rest);
    filled
}

/// The names of the placeholders in `text`, in the order they stand there.
fn placeholders(text: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some((_, name, after)) = next_placeholder(rest) {
        names.push(name);
        rest = after;
    }
    names
}

/// Split `text` at its first placeholder: what stands before it, its name,
/// and what follows it. [`fill`] and the check of the configuration both read
/// a text through this, so they agree on what a placeholder is.
fn next_placeholder(text: &str) -> Option<(&str, &str, &str)> {
    text.match_indices('{').find_map(|(open, _)| {
        let (before, braced) = text.split_at_checked(open)?;
        let inside = braced.strip_prefix('{')?;
        let length = inside
            .bytes()
            .take_while(|b| is_placeholder_byte(*b))
            .count();
        let (name, closing) = inside.split_at_checked(length)?;
        let after = closing.strip_prefix('}')?;
        (!name.is_empty()).then_some((before, name, after))
    })
}

/// Whether a placeholder's name may hold this byte: a lower-case ASCII letter
/// or an underscore.
fn is_placeholder_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte == b'_'
}

/// Refuse a text with a placeholder that is not filled in where the text is
/// said. Left alone, the braces would reach the assistant as they are and the
/// fact they stand for would be missing, and nobody would see it in the file.
fn check_placeholders(key: &str, text: &str, known: &[&str]) -> Result<()> {
    let Some(name) = placeholders(text)
        .into_iter()
        .find(|name| !known.contains(name))
    else {
        return Ok(());
    };
    let known: Vec<String> = known.iter().map(|name| format!("{{{name}}}")).collect();
    let choice = if known.is_empty() {
        "this text has no placeholders".to_string()
    } else {
        format!("this text has {}", known.join(", "))
    };
    invalid(format!(
        "{key} uses the placeholder {}; {choice}",
        quote(&format!("{{{name}}}"))
    ))
}

/// What a hook does when no rule and no pin names a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnknownProfile {
    /// Tell the assistant to ask the user and record the answer.
    Ask,
    /// Refuse the prompt, or every tool call where a prompt cannot be refused.
    Block,
    /// Do nothing.
    Ignore,
}

/// What a hook does when a session runs on a pot its profile may not use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnMismatch {
    /// Tell the assistant once per session.
    Warn,
    /// Refuse the prompt, or every tool call where a prompt cannot be refused.
    Block,
    /// Do nothing.
    Ignore,
}

/// A named context such as `work` or `private`, with the rules that select it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// The name used in pots, pins and on the command line.
    pub name: String,
    /// Globs on the `host/path` of a repository's remotes.
    #[serde(default)]
    pub remotes: Vec<String>,
    /// Globs on a directory or any directory above it; `~` is the home directory.
    #[serde(default)]
    pub paths: Vec<String>,
}

/// One quota: a subscription, a seat or a budget, reached through one client.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pot {
    /// The name used in state files and on the command line.
    pub id: String,
    /// The client that draws from this pot.
    pub client: ClientKind,
    /// The profiles that may use this pot. Never empty.
    pub profiles: Vec<String>,
    /// A longer name for people.
    #[serde(default)]
    pub label: Option<String>,
    /// Whether using the pot costs extra.
    #[serde(default)]
    pub cost: Cost,
    /// Higher goes first, before cost and pressure are looked at.
    #[serde(default)]
    pub priority: i32,
    /// Percent of each window that is never dealt out.
    #[serde(default)]
    pub reserve_percent: u8,
    /// The size of the quota, for clients that cannot report it themselves.
    /// Claude Code can, so a `claude-code` pot has none; Kiro counts credits.
    #[serde(default)]
    pub limit: Option<Limit>,
    /// The client's own data directory, if it is not the default one. Kiro
    /// cannot be pointed at a directory, so there it tells no pots apart; see
    /// [`home_moves`].
    #[serde(default)]
    pub home: Option<String>,
    /// A session belongs to this pot when every variable has the given value.
    /// An empty value means unset or empty. Two pots of one client differ in
    /// this, or in `home` where the client can be pointed at a directory.
    #[serde(default)]
    pub when_env: BTreeMap<String, String>,
    /// Variables set for a handed-over task. None of them may be one that
    /// `when_env` wants unset.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Account variables a handed-over task may inherit; all others are
    /// cleared. Names, or prefixes ending in `*`.
    #[serde(default)]
    pub env_pass: Vec<String>,
    /// Extra arguments for a handed-over task.
    #[serde(default)]
    pub args: Vec<String>,
    /// MCP tools a handed-over task may use without asking in `read` and
    /// `write` mode, in Kiro's spelling `@server/tool`; Kiro pots only.
    /// tokendealer cannot tell what a tool does, so only tools that read
    /// belong here, such as `@example-tracker/get_issue`.
    #[serde(default)]
    pub read_tools: Vec<String>,
    /// Whether tasks may be handed to this pot at all.
    #[serde(default = "yes")]
    pub executor: bool,
    /// Files that must be in place before a task is handed over. A `copilot`
    /// pot has at least one as soon as there is more than one profile.
    #[serde(default)]
    pub require: Vec<Require>,
}

/// The serde default for switches that are on unless turned off.
fn yes() -> bool {
    true
}

/// Whether using a pot costs extra.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cost {
    /// Paid for whether it is used or not.
    #[default]
    Flat,
    /// Every use is billed.
    Metered,
}

/// The size of a monthly quota.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    /// How many units a month holds. Greater than zero.
    pub amount: f64,
    /// What is counted.
    #[serde(default)]
    pub unit: Unit,
}

/// What a monthly quota counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unit {
    /// Credits, as Kiro and usage-billed Copilot plans count them.
    #[default]
    Credits,
    /// Premium requests, as request-billed Copilot plans count them.
    Requests,
}

/// A file that must exist, and may have to contain a text, before a task is
/// handed to a pot. This is how a pot proves it is signed in to the account it
/// is meant for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Require {
    /// The file; `~` is the home directory.
    pub file: String,
    /// A text the file must contain.
    #[serde(default)]
    pub contains: Option<String>,
}

impl Config {
    /// Read and check the configuration file. A missing file is
    /// [`crate::Error::Config`] that names `tokendealer config init`, which
    /// writes one, and `tokendealer config example`.
    pub fn load(file: &Path) -> Result<Config> {
        let text = read_bounded(file)?;
        Self::parse(&text).map_err(|error| in_file(file, error))
    }

    /// Parse and check configuration text.
    ///
    /// Beyond the shape that serde enforces, these hold afterwards:
    /// - `version` is [`VERSION`];
    /// - profile names and pot ids are unique and made of `a-z`, `0-9` and
    ///   `-`, one to 32 characters, starting with a letter or digit;
    /// - every pot lists at least one profile and every listed profile exists;
    /// - `default_profile`, when set, exists;
    /// - `reserve_percent` is at most 90, each `warn_at` is 1 to 99, and
    ///   `warn_at` is sorted and without duplicates after parsing;
    /// - a `limit.amount` is finite and greater than zero;
    /// - `run_timeout_secs` is at least 1;
    /// - `template` contains `{task}`, and it and every text under `texts`
    ///   use no placeholder but their own (see [`Texts`] and [`fill`]);
    /// - variable names in `when_env` and `env` are non-empty and contain
    ///   neither `=` nor a NUL; every entry of `settings.env_clear` and of a
    ///   pot's `env_pass` is such a name, or a non-empty prefix of one
    ///   followed by a single `*`;
    /// - no name in a pot's `when_env`, `env` or `env_pass` starts with
    ///   `TOKENDEALER_`, in whatever case;
    /// - a pot's `env` sets no variable that its `when_env` wants unset;
    /// - a `claude-code` pot has no `limit`, and the `limit.unit` of a `kiro`
    ///   pot is credits;
    /// - no two pots of one client have the same `home`, as written, and the
    ///   same `when_env`; for `kiro`, whose client cannot be pointed at a
    ///   directory, no two pots have the same `when_env`;
    /// - with more than one profile, every `copilot` pot has a `require` entry.
    ///
    /// Every violation is reported with the name of the offending entry. Text
    /// that does not have the shape of a configuration is reported with its
    /// line and the kind of thing that was expected, and never with a value
    /// from the file; see [`shape_error`].
    pub fn parse(text: &str) -> Result<Config> {
        let mut config: Config = toml::from_str(text).map_err(|error| shape_error(text, &error))?;
        config.check()?;
        config.settings.warn_at.sort_unstable();
        config.settings.warn_at.dedup();
        Ok(config)
    }

    /// The pot with this id.
    pub fn pot(&self, id: &str) -> Option<&Pot> {
        self.pots.iter().find(|pot| pot.id == id)
    }

    /// Whether a profile of this name is configured.
    pub fn has_profile(&self, name: &str) -> bool {
        self.profiles.iter().any(|profile| profile.name == name)
    }

    /// The pots a profile may use, in file order.
    pub fn pots_for(&self, profile: &str) -> Vec<&Pot> {
        self.pots.iter().filter(|pot| pot.allows(profile)).collect()
    }

    /// Enforce every rule of [`Config::parse`] that serde cannot express, so
    /// that the rest of the crate may rely on them without checking again.
    fn check(&self) -> Result<()> {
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
        check_twins(&self.pots)
    }
}

impl Settings {
    /// Check the switches that serde cannot: a threshold of 0 or 100 would
    /// never or always fire, a task needs time to run, a template without
    /// `{task}` would hand over nothing, a placeholder nobody fills in would
    /// be said as it stands, and an `env_clear` entry that is no name and no
    /// prefix would clear nothing.
    fn check(&self) -> Result<()> {
        if let Some(percent) = self.warn_at.iter().find(|p| !(1..=99).contains(*p)) {
            return invalid(format!(
                "settings.warn_at holds {percent}; each value must be 1 to 99"
            ));
        }
        if self.run_timeout_secs == 0 {
            return invalid("settings.run_timeout_secs is 0; it must be at least 1".to_string());
        }
        if !self.template.contains("{task}") {
            return invalid("settings.template does not contain {task}".to_string());
        }
        check_placeholders("settings.template", &self.template, &TEMPLATE_PLACEHOLDERS)?;
        self.texts.check()?;
        match self.env_clear.iter().find(|entry| !valid_pattern(entry)) {
            Some(entry) => invalid(format!(
                "settings.env_clear has {}; {PATTERN_RULE}",
                shown("entry", entry)
            )),
            None => Ok(()),
        }
    }
}

impl Pot {
    /// Whether `profile` may use this pot.
    pub fn allows(&self, profile: &str) -> bool {
        self.profiles.iter().any(|name| name == profile)
    }

    /// The label if there is one, else the id.
    pub fn name(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.id)
    }

    /// Check this pot against the profiles of `config`, against the ranges
    /// of its own fields and against what its client can do.
    fn check(&self, config: &Config) -> Result<()> {
        self.check_profiles(config)?;
        self.check_numbers()?;
        self.check_limit()?;
        self.check_variables()?;
        self.check_own_variables()?;
        self.check_unset_variables()?;
        self.check_always_absent()?;
        self.check_home()?;
        self.check_args()?;
        self.check_read_tools()?;
        self.check_proof(config)
    }

    /// A pot nobody may use is a mistake, and so is one that names a profile
    /// the file does not define: both would silently never be dealt out.
    fn check_profiles(&self, config: &Config) -> Result<()> {
        if self.profiles.is_empty() {
            return self.invalid("profiles is empty; list at least one profile".to_string());
        }
        match self.profiles.iter().find(|name| !config.has_profile(name)) {
            Some(name) => self.invalid(format!(
                "profiles names {}, which is not a profile",
                quote(name)
            )),
            None => Ok(()),
        }
    }

    /// Keep the numbers inside the range the quota arithmetic is written for.
    fn check_numbers(&self) -> Result<()> {
        if self.reserve_percent > MAX_RESERVE_PERCENT {
            return self.invalid(format!(
                "reserve_percent is {}; at most {MAX_RESERVE_PERCENT} is allowed",
                self.reserve_percent
            ));
        }
        if let Some(limit) = self.limit
            && !(limit.amount.is_finite() && limit.amount > 0.0)
        {
            return self.invalid(format!(
                "limit.amount is {}; it must be a finite number greater than zero",
                limit.amount
            ));
        }
        Ok(())
    }

    /// A limit is what tokendealer counts against where the client does not
    /// say how much there is. Claude Code reports its own limits, so a limit
    /// written here could only contradict them. Kiro counts credits and
    /// nothing else, so a limit in requests would be compared with a number
    /// that means something different.
    fn check_limit(&self) -> Result<()> {
        match (self.client, self.limit) {
            (ClientKind::ClaudeCode, Some(_)) => self.invalid(
                "limit is set, but Claude Code reports its own limits; remove it".to_string(),
            ),
            (ClientKind::Kiro, Some(limit)) if limit.unit != Unit::Credits => self.invalid(
                "limit.unit must be \"credits\", because that is what Kiro counts".to_string(),
            ),
            _ => Ok(()),
        }
    }

    /// Refuse a `read_tools` entry that could trust more than one named tool,
    /// or that the client's list of trusted tools cannot hold. Kiro is the
    /// only client whose hand-over takes such a list.
    fn check_read_tools(&self) -> Result<()> {
        if self.read_tools.is_empty() {
            return Ok(());
        }
        if self.client != ClientKind::Kiro {
            return self.invalid(format!(
                "read_tools is set, but only a kiro pot takes it, not a {} pot",
                self.client
            ));
        }
        match self.read_tools.iter().find(|tool| !valid_read_tool(tool)) {
            Some(tool) => self.invalid(format!(
                "read_tools has {}; an entry is one MCP tool, written @server/tool, \
                 with letters, digits, _, - and . only, and no wildcard",
                shown("entry", tool)
            )),
            None => Ok(()),
        }
    }

    /// Keep a handed-over task where its mode puts it. A pot's `args` may
    /// only carry the flags of [`allowed_flags`], each followed by its value,
    /// as `--flag value` or `--flag=value`. Every other entry is refused: a
    /// flag that is not listed, a value that is missing, empty or starts with
    /// `-`, and a word that is no value of a flag before it. Claude Code's
    /// `--settings` names a file; a value that starts with `{` is inline
    /// JSON, which could grant anything, and is refused as well.
    fn check_args(&self) -> Result<()> {
        let allowed = allowed_flags(self.client);
        let mut args = self.args.iter();
        while let Some(arg) = args.next() {
            if !arg.starts_with('-') {
                return self.invalid(format!(
                    "args has {}, which is no value of a flag before it; {}",
                    shown("entry", arg),
                    allowed_text(allowed)
                ));
            }
            let (flag, inline) = match arg.split_once('=') {
                Some((flag, value)) => (flag, Some(value)),
                None => (arg.as_str(), None),
            };
            if !allowed.contains(&flag) {
                return self.invalid(format!(
                    "args has the flag {}; {}",
                    quote(flag),
                    allowed_text(allowed)
                ));
            }
            let value = inline.or_else(|| args.next().map(String::as_str));
            let Some(value) = value.filter(|value| !value.is_empty() && !value.starts_with('-'))
            else {
                return self.invalid(format!(
                    "args has the flag {} without a value; it takes one, and a value does not \
                     start with -",
                    quote(flag)
                ));
            };
            if flag == "--settings" && value.trim_start().starts_with('{') {
                return self.invalid(
                    "args has --settings with inline JSON; it takes the path of a settings file"
                        .to_string(),
                );
            }
            // A relative path would be read in the directory of the task,
            // which the repository and the assistant control; a settings
            // file can hold hooks that run commands.
            let anchored = value == "~"
                || value.starts_with("~/")
                || (cfg!(windows) && value.starts_with("~\\"));
            if flag == "--settings" && !anchored && !paths::is_absolute(value, cfg!(windows)) {
                return self.invalid(
                    "args has --settings with a relative path; write it from the root or from ~/"
                        .to_string(),
                );
            }
        }
        Ok(())
    }

    /// Refuse a `home` that is not an absolute path once a leading `~` is
    /// the home directory. A relative one would name another directory in
    /// every place a task is started from, and one the assistant can write.
    fn check_home(&self) -> Result<()> {
        let Some(home) = &self.home else {
            return Ok(());
        };
        // `~\` is the home directory on Windows only, as `paths` expands it.
        let below_home =
            home == "~" || home.starts_with("~/") || (cfg!(windows) && home.starts_with("~\\"));
        if below_home || paths::is_absolute(home, cfg!(windows)) {
            return Ok(());
        }
        self.invalid(format!(
            "home is {}, which is not an absolute path; write it from the root or from ~/",
            quote(home)
        ))
    }

    /// Refuse a variable in `when_env`, `env` or `env_pass` that no
    /// handed-over task may start with: one that lifts the limits of a mode,
    /// such as `COPILOT_ALLOW_ALL`, or one through which a session names
    /// itself or reaches the programs it starts; see
    /// [`crate::clients::always_absent`]. An `env_pass` prefix that covers
    /// one is refused too. Names are compared without regard to ASCII case,
    /// as Windows compares them.
    fn check_always_absent(&self) -> Result<()> {
        let absent = clients::always_absent(clients::client);
        let covers = |entry: &str, name: &str| match entry.strip_suffix('*') {
            Some(prefix) => name
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix)),
            None => entry.eq_ignore_ascii_case(name),
        };
        let env_pass = self.env_pass.iter().map(|entry| ("env_pass", entry));
        let mut entries = self.names().chain(env_pass);
        let found = entries.find_map(|(table, entry)| {
            let name = absent.iter().find(|name| covers(entry, name))?;
            Some((table, entry, *name))
        });
        match found {
            Some((table, entry, name)) => self.invalid(format!(
                "{table} names {}, which covers {name}; a handed-over task always starts \
                 without it, because it lifts the limits of the mode or names the calling \
                 session",
                quote(entry)
            )),
            None => Ok(()),
        }
    }

    /// Refuse variable names the operating system would refuse or misread
    /// when a client is started, while the file can still be pointed at.
    /// `env_pass` is a list of names and prefixes rather than of names.
    fn check_variables(&self) -> Result<()> {
        if let Some((table, name)) = self.names().find(|(_, name)| !valid_variable(name)) {
            return self.invalid(format!(
                "{table} has {}; a name is not empty and holds neither = nor NUL",
                shown("variable name", name)
            ));
        }
        match self.env_pass.iter().find(|entry| !valid_pattern(entry)) {
            Some(entry) => self.invalid(format!(
                "env_pass has {}; {PATTERN_RULE}",
                shown("entry", entry)
            )),
            None => Ok(()),
        }
    }

    /// Keep tokendealer's own variables out of a pot's hands. They say where
    /// the configuration and the state are and mark a handed-over task; a pot
    /// that set, passed or selected on one of them could point a task at
    /// another configuration or let it hand over again.
    fn check_own_variables(&self) -> Result<()> {
        let env_pass = self.env_pass.iter().map(|entry| ("env_pass", entry));
        match self.names().chain(env_pass).find(|(_, name)| is_own(name)) {
            Some((table, name)) => self.invalid(format!(
                "{table} names {}; variables that start with {OWN_PREFIX} are tokendealer's own",
                quote(name)
            )),
            None => Ok(()),
        }
    }

    /// Refuse an `env` that sets a variable `when_env` wants unset. The pot
    /// is defined by that variable being absent, and `env` is applied last,
    /// so a handed-over task would start with it all the same. A value of
    /// nothing is refused too: a client may tell a variable that is set to
    /// nothing from one that is not there. Names are compared without regard
    /// to ASCII case, as Windows compares them; see [`is_own`].
    fn check_unset_variables(&self) -> Result<()> {
        let unset = self.when_env.iter().filter(|(_, value)| value.is_empty());
        let unset: Vec<&String> = unset.map(|(name, _)| name).collect();
        let is_unset = |name: &&String| unset.iter().any(|other| other.eq_ignore_ascii_case(name));
        match self.env.keys().find(is_unset) {
            Some(name) => self.invalid(format!(
                "env sets {}, which when_env wants unset; a handed-over task would start \
                 with the variable this pot is defined not to have",
                quote(name)
            )),
            None => Ok(()),
        }
    }

    /// The variable names this pot selects on and sets, each with the key it
    /// stands under, for the checks that treat both alike.
    fn names(&self) -> impl Iterator<Item = (&'static str, &String)> {
        let when_env = self.when_env.keys().map(|name| ("when_env", name));
        let env = self.env.keys().map(|name| ("env", name));
        when_env.chain(env)
    }

    /// A Copilot pot has to prove which account it is as soon as there is
    /// more than one profile to keep apart: a Copilot directory without a
    /// sign-in of its own does not stop the client, it answers with another
    /// GitHub sign-in found on the machine.
    fn check_proof(&self, config: &Config) -> Result<()> {
        let needed = self.client == ClientKind::Copilot && config.profiles.len() > 1;
        if needed && self.require.is_empty() {
            return self.invalid(
                "require is empty, but there is more than one profile. A Copilot directory \
                 without a sign-in of its own answers with another GitHub sign-in found on the \
                 machine, so the pot has to prove which account it is: add a require entry \
                 with a file of its directory and the account name that file contains"
                    .to_string(),
            );
        }
        Ok(())
    }

    /// A violation in this pot, led by the pot's id so the user can find it.
    fn invalid(&self, problem: String) -> Result<()> {
        invalid(format!("pot {}: {problem}", quote(&self.id)))
    }
}

/// A violation of a configuration rule, as the error every check returns.
fn invalid(problem: String) -> Result<()> {
    Err(Error::Config(problem))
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
fn valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME_CHARS
        && name.starts_with(is_name_start)
        && name.chars().all(|c| is_name_start(c) || c == '-')
}

/// Whether a name may start with `c`: a lower-case ASCII letter or a digit.
fn is_name_start(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}

/// Whether `name` can be the name of an environment variable on every system.
fn valid_variable(name: &str) -> bool {
    !name.is_empty() && !name.contains(['=', '\0'])
}

/// The flags a Claude Code pot's `args` may carry, each with a value:
/// another model, a fallback model, and a settings file. Everything else
/// could widen what the mode allows: permissions, tools, directories, MCP
/// servers, plugins or agents.
const CLAUDE_FLAGS: [&str; 3] = ["--model", "--fallback-model", "--settings"];

/// The flags a Copilot pot's `args` may carry, each with a value.
const COPILOT_FLAGS: [&str; 2] = ["--model", "--agent"];

/// The flags a Kiro pot's `args` may carry, each with a value. An agent file
/// can grant tools of its own; what it grants is the pot owner's choice.
const KIRO_FLAGS: [&str; 2] = ["--agent", "--model"];

/// The flags a pot of `client` may put into its `args`.
fn allowed_flags(client: ClientKind) -> &'static [&'static str] {
    match client {
        ClientKind::ClaudeCode => &CLAUDE_FLAGS,
        ClientKind::Kiro => &KIRO_FLAGS,
        ClientKind::Copilot => &COPILOT_FLAGS,
    }
}

/// What a refusal of `args` says the pot may carry instead.
fn allowed_text(allowed: &[&str]) -> String {
    format!(
        "args may only carry {}, each with a value",
        allowed.join(", ")
    )
}

/// Whether text names exactly one MCP tool as Kiro writes it: `@`, a server
/// name, `/`, a tool name, each of ASCII letters, digits, `_`, `-` and `.`.
/// No wildcard and no comma, which would end the entry in the flag.
fn valid_read_tool(text: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    };
    text.strip_prefix('@')
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(server, tool)| part(server) && part(tool))
}

/// What an entry of `env_clear` or `env_pass` has to be, for the message that
/// refuses one.
const PATTERN_RULE: &str = "an entry is a variable name or the start of one followed by *, \
                            holds neither = nor NUL, and has no * anywhere else";

/// Whether `entry` may stand in `env_clear` or `env_pass`: a variable name,
/// or the start of one followed by a single `*`. A lone `*` is refused: it
/// would cover every variable there is, which is never what a list of
/// account variables is meant to say.
fn valid_pattern(entry: &str) -> bool {
    let name = entry.strip_suffix('*').unwrap_or(entry);
    valid_variable(name) && !name.contains('*')
}

/// Whether a variable is one of tokendealer's own. Case is ignored, because
/// Windows ignores it and a file that is valid on one system should be valid
/// on all of them.
fn is_own(name: &str) -> bool {
    name.get(..OWN_PREFIX.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(OWN_PREFIX))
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
fn home_moves(client: ClientKind) -> bool {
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
fn quote(text: &str) -> String {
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
fn shown(what: &str, text: &str) -> String {
    if text.contains('=') {
        return format!(
            "one {what} with = in it, which is not shown here because a value may follow the ="
        );
    }
    format!("the {what} {}", quote(text))
}

/// What is said of text that the parser refuses for a reason this module
/// does not put in words of its own.
const UNREADABLE: &str =
    "this cannot be read; check the TOML syntax and the kind of value the key takes";

/// How the parser names the kind of a value it found, and how a message
/// names it. The parser's word is followed by the value itself, so it is
/// looked for at the start of what the parser says.
const KINDS_FOUND: [(&str, &str); 6] = [
    ("string", "a string"),
    ("integer", "an integer"),
    ("floating point", "a float"),
    ("boolean", "a boolean"),
    ("sequence", "an array"),
    ("map", "a table"),
];

/// How the parser names the kind of value a key takes, and how a message
/// names it. A `struct` of whatever name is a table as well.
const KINDS_EXPECTED: [(&str, &str); 9] = [
    ("a string", "a string"),
    ("a boolean", "a boolean"),
    ("a sequence", "an array"),
    ("a map", "a table"),
    ("u8", "an integer"),
    ("u32", "an integer"),
    ("u64", "an integer"),
    ("i32", "an integer"),
    ("f64", "a number"),
];

/// What may stand between the names of a list as serde writes one:
/// `` one of `a`, `b` ``, `` `a` or `b` `` and `` `a` ``.
const LIST_GLUE: [&str; 4] = ["", "one of ", ", ", " or "];

/// Turn a parser error into one line with the line number. Nothing the
/// parser says is passed on. Its rendering repeats the offending line and its
/// message quotes the offending value, and either may be a token that was
/// written in the wrong place; standard error is read by the assistant that
/// started the command. [`shape_problem`] says the same in fixed words.
fn shape_error(text: &str, error: &toml::de::Error) -> Error {
    let problem = shape_problem(error.message());
    match error.span() {
        Some(span) => Error::Config(format!("line {}: {problem}", line_of(text, span.start))),
        None => Error::Config(problem),
    }
}

/// What a parser message says, rebuilt from the kind of thing that was found
/// and the kind that was expected. The parser's sentence is only used to
/// tell the cases apart; a message of no known kind becomes [`UNREADABLE`].
fn shape_problem(message: &str) -> String {
    if let Some(found) = message.strip_prefix("invalid type: ") {
        let (found, expected) = (kind_found(found), kind_expected(message));
        format!("wrong kind of value: found {found}, expected {expected}")
    } else if message.starts_with("unknown variant ") {
        let choices = names_in(expectation(message));
        choices.map_or_else(
            || "this is none of the choices of this key".to_string(),
            |choices| format!("this is none of the choices {choices}"),
        )
    } else if message.starts_with("unknown field ") {
        let keys = names_in(expectation(message));
        keys.map_or_else(
            || "unknown key".to_string(),
            |keys| format!("unknown key; the keys here are {keys}"),
        )
    } else if let Some(key) = message.strip_prefix("missing field ") {
        names_in(key).map_or_else(
            || "a key is missing".to_string(),
            |key| format!("the key {key} is missing"),
        )
    } else {
        fixed_problem(message).to_string()
    }
}

/// The problem behind a parser message that names nothing: a key set twice,
/// a number the key has no room for, a choice that is not a string. Anything
/// else is [`UNREADABLE`].
fn fixed_problem(message: &str) -> &'static str {
    if message.starts_with("duplicate key") {
        "this key is set twice"
    } else if message.starts_with("invalid value: ") {
        "a number that is out of range for this key"
    } else if message == "wanted string or table" {
        "wrong kind of value: expected a string"
    } else {
        UNREADABLE
    }
}

/// The kind of value the parser found, from the text after `invalid type: `.
fn kind_found(found: &str) -> &'static str {
    let kind = KINDS_FOUND
        .iter()
        .find(|(theirs, _)| found.starts_with(theirs));
    kind.map_or("something else", |(_, ours)| ours)
}

/// The kind of value the parser expected, from its whole message.
fn kind_expected(message: &str) -> &'static str {
    let expected = expectation(message);
    if expected.starts_with("struct ") {
        return "a table";
    }
    let kind = KINDS_EXPECTED
        .iter()
        .find(|(theirs, _)| *theirs == expected);
    kind.map_or("something else", |(_, ours)| ours)
}

/// What the parser expected: the text after the last `, expected ` of its
/// message. The last one, because a value quoted earlier in the message may
/// hold those words itself. The parser takes this text from the code, never
/// from the file, and its callers still pass it on only through a table or
/// through [`names_in`].
fn expectation(message: &str) -> &str {
    let split = message.rsplit_once(", expected ");
    split.map_or("", |(_, expected)| expected)
}

/// The names of a list as serde writes one, each in backticks and joined by
/// commas, or `None` when `list` is anything else. A name is a key or a
/// choice of this file: lower-case letters, digits, `_` and `-`. The check is
/// strict so that a value from the file, were it ever to reach this place,
/// would not get through it.
fn names_in(list: &str) -> Option<String> {
    // Split at the backticks, a list has a name at every second place and
    // what joins the names at the places between. It ends outside a name,
    // so there is one place more than twice the names.
    let pieces: Vec<&str> = list.split('`').collect();
    let names: Vec<&str> = pieces.iter().skip(1).step_by(2).copied().collect();
    let mut glue = pieces.iter().step_by(2);
    let is_list = !names.is_empty()
        && pieces.len() == 2 * names.len() + 1
        && glue.all(|piece| LIST_GLUE.contains(piece))
        && names.iter().all(|name| is_listed_name(name));
    let quoted = names.iter().map(|name| format!("`{name}`"));
    is_list.then(|| quoted.collect::<Vec<String>>().join(", "))
}

/// Whether `name` may be shown as a key or a choice: not empty, and made of
/// lower-case ASCII letters, digits, `_` and `-`.
fn is_listed_name(name: &str) -> bool {
    let is_listed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
    !name.is_empty() && name.chars().all(is_listed)
}

/// The one-based line that holds the byte at `offset`.
fn line_of(text: &str, offset: usize) -> usize {
    let newlines = text.bytes().take(offset).filter(|byte| *byte == b'\n');
    newlines.count() + 1
}

/// The byte order mark as a character. Editors on Windows put it in front
/// of UTF-8 text, and so does `Out-File -Encoding utf8` in Windows PowerShell.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// The byte order mark at the start of UTF-16 text, low byte first.
const UTF16_LE_MARK: [u8; 2] = [0xFF, 0xFE];

/// The byte order mark at the start of UTF-16 text, high byte first.
const UTF16_BE_MARK: [u8; 2] = [0xFE, 0xFF];

/// Read the file as text, but no more than [`MAX_BYTES`] of it.
fn read_bounded(file: &Path) -> Result<String> {
    let handle = File::open(file).map_err(|error| unreadable(file, &error))?;
    let mut bytes = Vec::new();
    // One byte more than allowed is asked for, to tell "full" from "too long".
    handle
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| unreadable(file, &error))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::Config(format!(
            "{} is larger than {MAX_BYTES} bytes",
            file.display()
        )));
    }
    text_of(file, bytes)
}

/// The bytes of a file as text. UTF-16 is refused with what it is and where
/// it usually comes from, because "not UTF-8" leaves a Windows user who
/// followed the quick start with nothing to go on. A byte order mark in
/// front of UTF-8 text is skipped: it is no part of the configuration.
fn text_of(file: &Path, bytes: Vec<u8>) -> Result<String> {
    let file = file.display();
    if is_utf16(&bytes) {
        return Err(Error::Config(format!(
            "{file} is UTF-16 text, and a configuration has to be UTF-8. This is what Windows \
             PowerShell writes when output is redirected with `>`; write the file with \
             `| Out-File -Encoding utf8` instead"
        )));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| Error::Config(format!("{file} is not UTF-8 text")))?;
    match text.strip_prefix(BYTE_ORDER_MARK) {
        Some(rest) => Ok(rest.to_string()),
        None => Ok(text),
    }
}

/// Whether a file starts with the byte order mark of UTF-16, in either byte
/// order. Every system writes the mark the same way, so the rule needs no
/// platform to be told.
fn is_utf16(bytes: &[u8]) -> bool {
    bytes.starts_with(&UTF16_LE_MARK) || bytes.starts_with(&UTF16_BE_MARK)
}

/// Why the file could not be read. A missing file is the first thing a new
/// user meets, so it says how to get one: `config init` first, because that
/// writes the file where it is looked for, and `config example` for whoever
/// wants to read it before anything is written.
fn unreadable(file: &Path, error: &io::Error) -> Error {
    let file = file.display();
    if error.kind() == io::ErrorKind::NotFound {
        return Error::Config(format!(
            "no configuration file at {file}; write one with `tokendealer config init`, or \
             print the example with `tokendealer config example`"
        ));
    }
    Error::Config(format!("cannot read {file}: {error}"))
}

/// Put the file's path in front of a configuration error, so that a message
/// from a hook says which file to open.
fn in_file(file: &Path, error: Error) -> Error {
    match error {
        Error::Config(text) => Error::Config(format!("{}: {text}", file.display())),
        other => other,
    }
}

#[cfg(test)]
mod tests;
