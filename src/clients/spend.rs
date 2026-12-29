//! What an adapter says about spending: the counts behind a pot's reading,
//! and what one handed-over run has used.

use std::path::Path;

use crate::time::Unix;

/// The amounts behind a pot's reading, in the unit of its limit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tally {
    /// What the period that holds now has used.
    pub used: f64,
    /// What of it was used since midnight UTC.
    pub today: f64,
    /// What the period holds, if anything says so.
    pub limit: Option<f64>,
    /// When the period began.
    pub start: Unix,
    /// When it ends.
    pub reset: Unix,
    /// From when on handed-over runs are missing from the counts, because
    /// the client logs them where the adapter's scan does not look. `None`
    /// when they are always counted.
    pub runs_missing_from: Option<Unix>,
}

/// One handed-over run, as an adapter needs it to find what the run used.
#[derive(Debug, Clone, Copy)]
pub struct RunKey<'a> {
    /// The id tokendealer gave the run, in the form of a UUID.
    pub session: &'a str,
    /// When the run was started.
    pub started: Unix,
    /// The directory it was started in.
    pub cwd: &'a Path,
    /// The client's session the run has been matched with already.
    pub own: Option<&'a str>,
    /// The client's sessions that other runs have been matched with.
    pub claimed: &'a [String],
}

/// What a run has used so far.
#[derive(Debug, Clone, PartialEq)]
pub struct RunUsage {
    /// The amount by the client's own count, in the unit of the pot's limit.
    /// `None` while the client has not stated one.
    pub amount: Option<f64>,
    /// How many answers of a model the client has logged, for an estimate
    /// while there is no amount.
    pub calls: u32,
    /// The client's id of the session the run has.
    pub session: String,
}
