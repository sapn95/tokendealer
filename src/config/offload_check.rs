//! The rules of the `[offload]` table that serde cannot express.
//!
//! The table opens a way from one profile to a pot of another, so it is
//! checked more strictly than the rest: a value that would widen the way is
//! refused, never clamped.

use crate::clients::{ClientKind, RunMode};
use crate::error::Result;

use super::check::{invalid, quote};
use super::schema::{Config, Offload};

/// The most entries `hosts`, `ticket_prefixes`, `markers` and
/// `collected_markers` may hold together.
pub(crate) const MAX_MARKERS: usize = 2000;

/// The longest entry of those lists, in characters.
pub(crate) const MAX_MARKER_CHARS: usize = 100;

/// The shortest entry of those lists, in characters. A shorter one would
/// refuse half of all tasks.
pub(crate) const MIN_MARKER_CHARS: usize = 2;

impl Offload {
    /// Check the table against the rest of `config`.
    pub(super) fn check(&self, config: &Config) -> Result<()> {
        self.check_pot(config)?;
        self.check_from(config)?;
        if self.max_mode == RunMode::Full {
            return invalid("offload.max_mode is full; an offloaded task may read or write only");
        }
        self.check_numbers()?;
        check_dir("offload.dir", &self.dir)?;
        check_dir("offload.program", &self.program)?;
        self.check_lists()
    }

    /// The pot must exist, be a Claude Code pot, take tasks and be free of
    /// the profiles that offload to it.
    fn check_pot(&self, config: &Config) -> Result<()> {
        let Some(pot) = config.pot(&self.pot) else {
            return invalid(format!(
                "offload.pot names {}, which is not a pot",
                quote(&self.pot)
            ));
        };
        if pot.client != ClientKind::ClaudeCode {
            return invalid(format!(
                "offload.pot {} is not a claude-code pot; only Claude Code can be run with the \
                 isolation an offload needs",
                pot.id
            ));
        }
        if !pot.executor {
            return invalid(format!(
                "offload.pot {} takes no tasks (executor = false)",
                pot.id
            ));
        }
        Ok(())
    }

    /// `from` must name profiles that exist and that may not use the pot:
    /// a profile that may use it needs no offload.
    fn check_from(&self, config: &Config) -> Result<()> {
        if self.from.is_empty() {
            return invalid("offload.from is empty; name the profiles that may offload");
        }
        let pot = config.pot(&self.pot);
        for name in &self.from {
            if !config.has_profile(name) {
                return invalid(format!(
                    "offload.from names {}, which is not a profile",
                    quote(name)
                ));
            }
            if pot.is_some_and(|pot| pot.allows(name)) {
                return invalid(format!(
                    "offload.from names {name}, which may use offload.pot itself; an offload is \
                     only for profiles the pot is not for"
                ));
            }
        }
        Ok(())
    }

    /// Every limit must leave room for a run, and none may be so wide that it
    /// stops limiting.
    fn check_numbers(&self) -> Result<()> {
        let checks: [(&str, bool, &str); 10] = [
            (
                "min_left_percent",
                (1..=99).contains(&self.min_left_percent),
                "1 to 99",
            ),
            (
                "max_reading_age_hours",
                (1..=168).contains(&self.max_reading_age_hours),
                "1 to 168",
            ),
            (
                "max_runs_per_day",
                (1..=100).contains(&self.max_runs_per_day),
                "1 to 100",
            ),
            (
                "timeout_secs",
                (1..=3600).contains(&self.timeout_secs),
                "1 to 3600",
            ),
            (
                "max_task_bytes",
                (1..=65536).contains(&self.max_task_bytes),
                "1 to 65536",
            ),
            ("max_code_lines", self.max_code_lines <= 1000, "0 to 1000"),
            (
                "max_output_bytes",
                (1024..=16 * 1024 * 1024).contains(&self.max_output_bytes),
                "1024 to 16777216",
            ),
            ("max_files", self.max_files <= 500, "0 to 500"),
            (
                "keep_hours",
                (1..=168).contains(&self.keep_hours),
                "1 to 168",
            ),
            (
                "max_daily_usd and budget_usd",
                money(self.max_daily_usd) && money(self.budget_usd),
                "above 0 and at most 1000",
            ),
        ];
        match checks.into_iter().find(|(_, holds, _)| !holds) {
            Some((key, _, range)) => invalid(format!("offload.{key} must be {range}")),
            None => Ok(()),
        }
    }

    /// The lists of words: printable, of a sensible length and count.
    fn check_lists(&self) -> Result<()> {
        let lists = [
            ("hosts", &self.hosts),
            ("ticket_prefixes", &self.ticket_prefixes),
            ("markers", &self.markers),
            ("collected_markers", &self.collected_markers),
        ];
        let total: usize = lists.iter().map(|(_, list)| list.len()).sum();
        if total > MAX_MARKERS {
            return invalid(format!(
                "offload.hosts, ticket_prefixes, markers and collected_markers hold {total} \
                 entries together; at most {MAX_MARKERS} are read"
            ));
        }
        for (key, list) in lists {
            // The entry itself is never quoted: it is a name the scan keeps
            // out of every text, this message included.
            if let Some(index) = list.iter().position(|entry| !valid_marker(entry)) {
                return invalid(format!(
                    "offload.{key} entry {} must be {MIN_MARKER_CHARS} to {MAX_MARKER_CHARS} \
                     characters without control characters or surrounding blanks",
                    index.saturating_add(1)
                ));
            }
        }
        if let Some(index) = self
            .ticket_prefixes
            .iter()
            .position(|prefix| !valid_prefix(prefix))
        {
            return invalid(format!(
                "offload.ticket_prefixes entry {} must be letters and digits, starting with a \
                 letter",
                index.saturating_add(1)
            ));
        }
        Ok(())
    }
}

/// Whether an amount of money is a limit: above zero, at most 1000.
fn money(amount: f64) -> bool {
    amount > 0.0 && amount <= 1000.0
}

/// Whether a list entry can be matched: the length the scan works with, no
/// control character, nothing blank at either end.
pub(crate) fn valid_marker(entry: &str) -> bool {
    let chars = entry.chars().count();
    (MIN_MARKER_CHARS..=MAX_MARKER_CHARS).contains(&chars)
        && !entry.chars().any(char::is_control)
        && entry.trim() == entry
}

/// Whether a ticket prefix is ASCII letters and digits, starting with a
/// letter.
pub(crate) fn valid_prefix(prefix: &str) -> bool {
    prefix
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && prefix.chars().all(|c| c.is_ascii_alphanumeric())
}

/// A path setting must be empty or absolute or start with `~/`, and must
/// not name a variable of this program.
fn check_dir(key: &str, value: &str) -> Result<()> {
    if value.is_empty() {
        return Ok(());
    }
    let anchored = value.starts_with('/') || value.starts_with("~/");
    if !anchored || value.contains("TOKENDEALER_") || value.chars().any(char::is_control) {
        return invalid(format!("{key} must be an absolute path or start with ~/"));
    }
    Ok(())
}
