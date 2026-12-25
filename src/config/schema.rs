//! The shape of the configuration file, as serde reads it.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::clients::{ClientKind, RunMode};

use super::defaults::{DEFAULT_ENV_CLEAR, DEFAULT_HANDOVER_TOOLS, DEFAULT_TEMPLATE};
use super::texts::Texts;

/// The whole configuration file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Must be [`VERSION`](super::VERSION).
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
    /// The project file this configuration was adjusted by. Never read from
    /// the file; `None` for the configuration as it is loaded.
    #[serde(skip)]
    pub project: Option<ProjectScope>,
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
    /// The tools a session outside its profile may still use when
    /// `on_mismatch` is `handover`: the names the client gives them. Shell
    /// calls that run this program are allowed as well, whatever this says.
    pub handover_tools: Vec<String>,
    /// Words that lift the mismatch guard of a session when the user writes
    /// one of them in a prompt: from then on the session may work on its own
    /// pot, and every such call is logged. Empty, the default, means no word
    /// does. A project file cannot set this.
    pub override_words: Vec<String>,
    /// Whether a tool call that the guard would refuse is put to the user
    /// instead, where the client can ask (Claude Code): yes runs it and
    /// lifts the guard of the session as an override word does, no refuses
    /// it. Off by default. A project file cannot set this.
    pub override_by_asking: bool,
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

/// Where a configuration is read from, for the commands that say so. Not part
/// of the file: [`crate::project::effective`] sets it on the copy of a
/// configuration that a project file has adjusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectScope {
    /// The project file, as it is shown to people.
    pub file: String,
    /// The directory the file lies in, in [`crate::paths::normalize`]d form.
    pub dir: String,
    /// The profile the file gives its tree, if it names one.
    pub profile: Option<String>,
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
            handover_tools: DEFAULT_HANDOVER_TOOLS
                .iter()
                .map(ToString::to_string)
                .collect(),
            override_words: Vec::new(),
            override_by_asking: false,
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

impl UnknownProfile {
    /// The value as the configuration spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Block => "block",
            Self::Ignore => "ignore",
        }
    }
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
    /// Say it on every prompt, and refuse every tool call except the ones
    /// that hand the task over; see `texts.handover_block`.
    Handover,
}

impl OnMismatch {
    /// The value as the configuration spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Warn => "warn",
            Self::Block => "block",
            Self::Ignore => "ignore",
            Self::Handover => "handover",
        }
    }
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
    /// `home_moves` in the checks.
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

impl Pot {
    /// Whether `profile` may use this pot.
    pub fn allows(&self, profile: &str) -> bool {
        self.profiles.iter().any(|name| name == profile)
    }

    /// The label if there is one, else the id.
    pub fn name(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.id)
    }
}
