//! What the questions come to: the answers a configuration is written from.

use crate::clients::ClientKind;
use crate::config::{Cost, Limit, OnMismatch, Require, UnknownProfile};

/// Every answer of the interview.
#[derive(Debug, Clone, PartialEq)]
pub struct Answers {
    /// The settings that were asked about.
    pub settings: SettingsAnswer,
    /// The profiles, in the order they are tried.
    pub profiles: Vec<ProfileAnswer>,
    /// The pots, in the order that breaks ties.
    pub pots: Vec<PotAnswer>,
}

/// The two settings that matter at the start; every other keeps its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsAnswer {
    /// What a hook does when nothing names a profile.
    pub unknown_profile: UnknownProfile,
    /// What a hook does when a session runs on a pot its profile may not use.
    pub on_mismatch: OnMismatch,
}

/// One profile and the remote patterns that select it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileAnswer {
    /// The name.
    pub name: String,
    /// Globs on the `host/path` of a repository's remotes.
    pub remotes: Vec<String>,
}

/// One pot, as asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct PotAnswer {
    /// The id.
    pub id: String,
    /// The client that draws from it.
    pub client: ClientKind,
    /// Where the client keeps its files, as people read it (`~/.copilot-work`).
    pub found_at: String,
    /// The `home` to write, which is the directory when it is not the
    /// client's default one.
    pub home: Option<String>,
    /// The profiles that may use it.
    pub profiles: Vec<String>,
    /// Flat or metered.
    pub cost: Cost,
    /// Higher goes first.
    pub priority: i32,
    /// The size of the quota, where the client cannot report it.
    pub limit: Option<Limit>,
    /// The proof of the account, for a client that needs one.
    pub require: Option<Require>,
}
