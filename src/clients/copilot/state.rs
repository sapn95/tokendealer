//! What a scan remembers about each event log between two calls.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::lines::{Call, MAX_LINE_BYTES, NANO_PER_CREDIT, Stated, Totals, usage_in};
use crate::config::Unit;
use crate::time::{self, Unix};

/// What the entries of a [`Cache`] hold. A cache of another version keeps
/// what it knows of logs that are gone, and the logs that are still there
/// are read again from their start. Version 1 added what a session had
/// reached before the day of its last rise.
pub(super) const CACHE_VERSION: u32 = 1;

/// What a scan remembers between two calls, so that the next one reads only
/// what was written since. It can be deleted at any time: the next scan
/// builds it again from the logs.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Cache {
    /// The `session-state` directory these entries were read from. A pot
    /// whose directory changed starts from nothing: its old entries describe
    /// other logs. Empty for a cache written before this was kept.
    #[serde(default)]
    pub(super) dir: String,
    /// The [`CACHE_VERSION`] the entries were written by; 0 for a cache from
    /// before this was kept.
    #[serde(default)]
    pub(super) version: u32,
    /// One entry per event log, by the name of its session's directory.
    pub(super) logs: BTreeMap<String, LogState>,
}

/// How far one event log has been read and what was found in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct LogState {
    /// The size of the file when it was last looked at.
    pub(super) size: u64,
    /// Its modification time then, in whole seconds.
    pub(super) modified: Unix,
    /// How many bytes from the start have been dealt with. Always the start
    /// of a line, except inside a long one.
    pub(super) offset: u64,
    /// Whether `offset` stands inside a line longer than [`MAX_LINE_BYTES`]:
    /// what follows, up to the next newline, belongs to it and is passed over.
    pub(super) in_long_line: bool,
    /// Whether the bytes from `offset` to `size` have been read and are a
    /// last line that still lacks its newline. While the file keeps its size
    /// and its modification time, that line is not read again.
    pub(super) waiting: bool,
    /// When the session's count last rose; `None` while no line said
    /// anything about usage.
    pub(super) at: Option<Unix>,
    /// The credits the session counts with: the most any totals line stated,
    /// or what the usage records add up to where that is more.
    pub(super) credits: f64,
    /// The premium requests the session counts with, by the same rule.
    pub(super) requests: f64,
    /// The nano units of every usage record read so far, added up. Kept in
    /// the unit of the log, in which the sum is exact.
    pub(super) record_nano: f64,
    /// The premium requests of every usage record read so far, added up.
    pub(super) record_requests: f64,
    /// The credits the session had reached before the month of `at`: what
    /// stood when a line of another month than the one before first raised
    /// the count. Zero for a session that has only counted in one month.
    pub(super) earlier_credits: f64,
    /// The premium requests it had reached before the month of `at`.
    pub(super) earlier_requests: f64,
    /// The credits the session had reached before the UTC day of `at`, kept
    /// like `earlier_credits` and for the same reason.
    #[serde(default)]
    pub(super) before_day_credits: f64,
    /// The premium requests it had reached before the day of `at`.
    #[serde(default)]
    pub(super) before_day_requests: f64,
    /// Whether the log is gone. What the session counted still counts in
    /// the month it was counted in, and nothing else of the state does:
    /// should a log of that name turn up again, it is read from its start
    /// like a new one.
    #[serde(default)]
    pub(super) gone: bool,
}

impl LogState {
    /// What is kept of the state of a log that is gone: its counts alone,
    /// without the offset and what describes the file.
    pub(super) fn of_gone_log(&self) -> LogState {
        LogState {
            size: 0,
            modified: 0,
            offset: 0,
            in_long_line: false,
            waiting: false,
            gone: true,
            ..*self
        }
    }

    /// Whether a live session counts exactly what the gone one `gone` did:
    /// the same time of its last rise, the same credits and the same premium
    /// requests. Its log was then moved or renamed, and is read from the
    /// start under its new name.
    pub(super) fn counts_like(&self, gone: &LogState) -> bool {
        !self.gone
            && self.at == gone.at
            && self.credits == gone.credits
            && self.requests == gone.requests
    }

    /// Whether the session's count last rose in `month`, the only month in
    /// which what it counted is still asked for.
    pub(super) fn counts_in(&self, month: (i32, u32)) -> bool {
        self.at.is_some_and(|at| time::year_month(at) == month)
    }

    /// Whether a file of this size and modification time can be the one this
    /// state describes with more appended. A file that shrank, or whose time
    /// went backwards, was replaced, and nothing known about it holds.
    pub(super) fn continues(&self, size: u64, modified: Unix) -> bool {
        size >= self.size && modified >= self.modified && self.offset <= size
    }

    /// Whether the log is exactly as the last scan left it, and that scan
    /// found nothing behind the offset but a last line without its newline.
    /// There is nothing new to read then. Without this the unfinished last
    /// line of a session that died while writing would be read, and charged
    /// to the byte limit, by every scan for good.
    pub(super) fn still_waits(&self, size: u64, modified: Unix) -> bool {
        self.waiting && size == self.size && modified == self.modified
    }

    /// What the session added to its count in `month`, a year and a month as
    /// [`time::year_month`] gives them. `None` when its count did not rise in
    /// that month, or last rose in a later one.
    ///
    /// Only the difference to what the session had reached before the month
    /// is the month's: a session of last month that is taken up again does
    /// not bring its whole history along.
    pub(super) fn added_in(&self, month: (i32, u32)) -> Option<Used> {
        self.counts_in(month).then_some(Used {
            credits: self.credits - self.earlier_credits,
            requests: self.requests - self.earlier_requests,
        })
    }

    /// What the session added to its count on the UTC day that contains
    /// `now`: [`LogState::added_in`] for a day. `None` when its count did not
    /// rise on that day.
    pub(super) fn added_on_day_of(&self, now: Unix) -> Option<Used> {
        let today = time::day_start(now);
        let rose_today = self.at.is_some_and(|at| time::day_start(at) == today);
        rose_today.then_some(Used {
            credits: self.credits - self.before_day_credits,
            requests: self.requests - self.before_day_requests,
        })
    }

    /// Raise the session's count to what one more line says it has reached.
    /// A count only grows, so a line that states nothing higher changes
    /// nothing, the time included: usage belongs to the moment it was first
    /// reached.
    ///
    /// When the line that raises the count is of another month than the one
    /// before it, what stood until then was reached before that month and is
    /// kept as `earlier`, for [`LogState::added_in`] to take off. The same
    /// is done for the day.
    fn raise(&mut self, line: Totals) {
        let higher = line.credits > self.credits || line.requests > self.requests;
        if self.at.is_some() && !higher {
            return;
        }
        let month = time::year_month(line.at);
        if self.at.is_some_and(|at| time::year_month(at) != month) {
            (self.earlier_credits, self.earlier_requests) = (self.credits, self.requests);
        }
        let day = time::day_start(line.at);
        if self.at.is_some_and(|at| time::day_start(at) != day) {
            (self.before_day_credits, self.before_day_requests) = (self.credits, self.requests);
        }
        self.at = Some(line.at);
        self.credits = self.credits.max(line.credits);
        self.requests = self.requests.max(line.requests);
    }

    /// Take in the record of one more call: add it to the sums of the
    /// records, and raise the count to those sums.
    ///
    /// The sums run over the whole log, so they state the same thing a
    /// checkpoint does, from the other side. The count is the higher of the
    /// two. The calls of a turn that has not ended, or was killed, count
    /// through their records; the checkpoint of a turn that did end states
    /// what its records already added up to and raises nothing, so no call
    /// is counted twice.
    fn add(&mut self, call: Call) {
        self.record_nano += call.nano;
        self.record_requests += call.requests;
        self.raise(Totals {
            at: call.at,
            credits: self.record_nano / NANO_PER_CREDIT,
            requests: self.record_requests,
        });
    }

    /// Take in what one line says about usage.
    fn take(&mut self, stated: Stated) {
        match stated {
            Stated::Totals(totals) => self.raise(totals),
            Stated::Call(call) => self.add(call),
        }
    }

    /// Take in the next piece of the log, as `read_piece` of the scan cut it: move the
    /// offset past it and count what it states.
    ///
    /// A piece that ends in a newline is a whole line, or the end of a long
    /// one. A piece without one is either the first part of a line too long
    /// to hold, which is passed over together with everything up to its
    /// newline, or the last line of a log that is still being written, which
    /// is left where it is and waits for a scan that finds the log changed.
    pub(super) fn advance(&mut self, piece: &[u8]) {
        let ended = piece.last() == Some(&b'\n');
        let too_long = piece.len() as u64 > MAX_LINE_BYTES;
        if !ended && !too_long && !self.in_long_line {
            self.waiting = true;
            return;
        }
        if ended
            && !self.in_long_line
            && let Some(stated) = usage_in(piece)
        {
            self.take(stated);
        }
        self.offset += piece.len() as u64;
        self.in_long_line = !ended;
    }
}

/// What the sessions of one month used.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Used {
    /// AI credits.
    pub(super) credits: f64,
    /// Premium requests.
    pub(super) requests: f64,
}

impl Used {
    /// Nothing used.
    pub(super) const NOTHING: Self = Self {
        credits: 0.0,
        requests: 0.0,
    };

    /// The two together.
    pub(super) fn plus(self, other: Self) -> Self {
        Self {
            credits: self.credits + other.credits,
            requests: self.requests + other.requests,
        }
    }

    /// The amount in `unit`.
    pub(super) fn in_unit(self, unit: Unit) -> f64 {
        match unit {
            Unit::Credits => self.credits,
            Unit::Requests => self.requests,
        }
    }
}
