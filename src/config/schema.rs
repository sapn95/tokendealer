//! The shape of the configuration file, as serde reads it.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::clients::{ClientKind, RunMode};

use super::budget::Budget;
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
    /// The offload of tasks without work data to a private pot; off while
    /// the table is absent. Only the global file may hold it.
    #[serde(default)]
    pub offload: Option<Offload>,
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
    /// Whether `run --offload` may be used here at all. On by default, so
    /// that `[offload]` alone decides; a project file may turn it off for its
    /// tree, and never on.
    pub offload: bool,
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
    /// The `max_mode` the file sets itself, if it sets one: an offload
    /// keeps its own limit unless the project lowers it explicitly.
    pub max_mode: Option<RunMode>,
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
            offload: true,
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
    /// How fast handed-over tasks may use the pot up, and on which models.
    /// A Kiro or Copilot pot without the table gets its defaults, and a
    /// `claude-code` pot has none.
    #[serde(default)]
    pub budget: Option<Budget>,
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

/// The `[offload]` table: how a session of one profile may hand a task that
/// holds none of its data to a pot of another, in an empty directory and
/// with a fixed, small set of tools; see `docs/adr/0009-*`. Every field has a
/// default, and the defaults are careful: the table alone turns nothing on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Offload {
    /// Whether `run --offload` is allowed at all.
    pub enabled: bool,
    /// The pot the tasks go to: a `claude-code` pot that takes tasks.
    pub pot: String,
    /// The profiles whose sessions may offload. None of them may use `pot`.
    pub from: Vec<String>,
    /// The most an offloaded task may do: `read` or `write`, never `full`.
    pub max_mode: RunMode,
    /// Percent every known window of the pot must still have left.
    pub min_left_percent: u8,
    /// Hours after which a reading of the pot is too old, unless its windows
    /// have reset since.
    pub max_reading_age_hours: u32,
    /// Whether a run needs a reading taken after the last run ended, unless
    /// the windows have reset since.
    pub refresh_between_runs: bool,
    /// Runs that may start in one UTC day.
    pub max_runs_per_day: u32,
    /// What the client's own cost estimates of one UTC day may add up to.
    pub max_daily_usd: f64,
    /// Seconds a run may take; `--timeout` can only shorten it.
    pub timeout_secs: u64,
    /// What one run may cost by the client's estimate (`--max-budget-usd`).
    pub budget_usd: f64,
    /// The longest task, in bytes.
    pub max_task_bytes: u64,
    /// The most lines of code a task may carry.
    pub max_code_lines: u32,
    /// The most output, answer and files together, in bytes.
    pub max_output_bytes: u64,
    /// The most files a run may hand back.
    pub max_files: u32,
    /// Hours a run's directory is kept before it is swept.
    pub keep_hours: u32,
    /// The directory the runs' directories are made in; empty means a
    /// directory of this user below the system's temporary directory.
    pub dir: String,
    /// The client program by absolute path; empty means `claude` on `PATH`.
    pub program: String,
    /// Host names and domains a task may not name, matched without regard to
    /// case and also with the separators taken out.
    pub hosts: Vec<String>,
    /// Ticket prefixes: `ABC` refuses a task that holds `ABC-123`.
    pub ticket_prefixes: Vec<String>,
    /// Words a task may not hold, kept by hand: names of people, teams,
    /// products.
    pub markers: Vec<String>,
    /// Words a task may not hold, as `offload markers --apply` collects them
    /// from the remotes of a profile's repositories. Written by that command;
    /// `markers` is the place for words of one's own.
    pub collected_markers: Vec<String>,
}

impl Default for Offload {
    /// Off, and with the limits the design names.
    fn default() -> Self {
        Self {
            enabled: false,
            pot: "claude-max".to_string(),
            from: vec!["work".to_string()],
            max_mode: RunMode::Write,
            min_left_percent: 25,
            max_reading_age_hours: 12,
            refresh_between_runs: true,
            max_runs_per_day: 6,
            max_daily_usd: 5.0,
            timeout_secs: 600,
            budget_usd: 2.0,
            max_task_bytes: 8000,
            max_code_lines: 10,
            max_output_bytes: 1024 * 1024,
            max_files: 50,
            keep_hours: 24,
            dir: String::new(),
            program: String::new(),
            hosts: Vec::new(),
            ticket_prefixes: Vec::new(),
            markers: Vec::new(),
            collected_markers: Vec::new(),
        }
    }
}
