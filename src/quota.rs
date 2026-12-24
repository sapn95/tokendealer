//! What a pot has left, and how urgently the rest should be used.

use std::cmp::Reverse;

use serde::{Deserialize, Serialize};

use crate::time::Unix;

/// The smallest share of a window's time that [`Window::pressure`] divides by.
const MIN_TIME_SHARE: f64 = 0.01;

/// The highest pressure [`Window::pressure`] reports.
const MAX_PRESSURE: f64 = 100.0;

/// The pressure of a window that is used up exactly at its reset. A window
/// below it is running hot.
const ON_PACE: f64 = 1.0;

/// One quota window of a pot: five hours, a week, a month.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// A short name for people: `5h`, `7d`, `month`.
    pub name: String,
    /// The share already used; 0.0 is untouched and 1.0 is empty. May exceed 1.0.
    pub used: f64,
    /// When the window starts afresh, if known.
    #[serde(default)]
    pub resets_at: Option<Unix>,
    /// How long the window is in seconds, if known.
    #[serde(default)]
    pub length_secs: Option<i64>,
    /// The amounts behind the share, for people: `199.4 of 10000 credits`.
    #[serde(default)]
    pub detail: Option<String>,
}

impl Window {
    /// The share still available at `now`, between 0.0 and 1.0. A window whose
    /// reset time has passed counts as untouched.
    pub fn left(&self, now: Unix) -> f64 {
        if self.reset_passed(now) {
            return 1.0;
        }
        // A share that is not a number says nothing about the pot. Counting it
        // as empty keeps work away from a pot nobody can vouch for.
        if self.used.is_nan() {
            return 0.0;
        }
        (1.0 - self.used).clamp(0.0, 1.0)
    }

    /// How urgently the rest should be used: the share left divided by the
    /// share of the window's time that is left. Above 1.0 quota will expire
    /// unused at the current pace; below 1.0 it runs out before the reset.
    ///
    /// `None` without both a reset time and a length, and `None` once the
    /// reset has passed: the window has started afresh, and how long the new
    /// one lasts is not known before the client reports it again. The time
    /// share is never taken as less than 0.01 and the result never exceeds
    /// 100.0, so the last minutes of a window cannot produce an absurd number.
    pub fn pressure(&self, now: Unix) -> Option<f64> {
        let (reset, length) = (self.resets_at?, self.length_secs?);
        // A window without a duration has no share of time to divide by.
        if length <= 0 || self.reset_passed(now) {
            return None;
        }
        // More time left than the window is long can only be a wrong clock or
        // a wrong source; a share of time is never more than all of it.
        let time_share =
            (reset.saturating_sub(now) as f64 / length as f64).clamp(MIN_TIME_SHARE, 1.0);
        Some((self.left(now) / time_share).min(MAX_PRESSURE))
    }

    /// Whether the window has started afresh since it was read: its reset
    /// time is known and is not later than `now`.
    fn reset_passed(&self, now: Unix) -> bool {
        self.resets_at.is_some_and(|reset| reset <= now)
    }

    /// Whether the reset of this window can be one, seen at `now`: it lies no
    /// further ahead than twice the length of the window. A window ends
    /// within its own length; the second length is room for a clock that is
    /// off. A window without a reset or without a length has nothing that
    /// could be doubted.
    ///
    /// A time beyond that is not a reset of this window, whatever it is: a
    /// time in milliseconds is one such. Believed, it would stand in the
    /// store as the latest reset there is, every reading after it would look
    /// like one of a window that has ended ([`Reading::kept_against`]), and
    /// the window would never change again.
    pub fn reset_can_be_one(&self, now: Unix) -> bool {
        match (self.resets_at, self.length_secs) {
            (Some(reset), Some(length)) => reset.saturating_sub(now) <= length.saturating_mul(2),
            _ => true,
        }
    }
}

/// What was last learned about a pot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// The pot's id.
    pub pot: String,
    /// When the numbers were true.
    pub observed_at: Unix,
    /// Where they came from: `claude-statusline`, `kiro-sessions`,
    /// `copilot-sessions`.
    pub source: String,
    /// Whether the numbers are an estimate rather than the client's own count.
    #[serde(default)]
    pub estimate: bool,
    /// The windows; a pot is as full as its emptiest one.
    #[serde(default)]
    pub windows: Vec<Window>,
    /// What is known when no window can be given, for people: `199.4 credits
    /// used this month, limit unknown`.
    #[serde(default)]
    pub note: Option<String>,
}

impl Reading {
    /// The share left in the emptiest window, or `None` without windows.
    pub fn left(&self, now: Unix) -> Option<f64> {
        self.binding(now).map(|window| window.left(now))
    }

    /// How urgently the pot should be used, from the windows that have a
    /// pressure; `None` when none has.
    ///
    /// A window below 1.0 is running hot: it will be empty before its reset
    /// and bounds what can be used now, however much another window would
    /// lose. So if any window is below 1.0, the lowest pressure is the pot's.
    ///
    /// Otherwise the pot's pressure is that of its longest window, the first
    /// one of that length. A short window comes back within hours whatever
    /// is done with it; the long one is the quota that is paid for and gone
    /// at its reset. Taking the lowest here as well would hide a week that
    /// is about to expire behind a five-hour window that was only just
    /// opened.
    pub fn pressure(&self, now: Unix) -> Option<f64> {
        let timed = self.timed(now);
        let lowest = timed
            .iter()
            .map(|(_, pressure)| *pressure)
            .min_by(f64::total_cmp)?;
        if lowest < ON_PACE {
            return Some(lowest);
        }
        // `min_by_key` keeps the first of several equal elements, and the
        // reversed length makes the longest window the smallest key.
        let longest = timed.iter().min_by_key(|(length, _)| Reverse(*length));
        longest.map(|(_, pressure)| *pressure)
    }

    /// The length and the pressure of every window that has a pressure at
    /// `now`, in the order of the windows.
    fn timed(&self, now: Unix) -> Vec<(i64, f64)> {
        let pair = |window: &Window| Some((window.length_secs?, window.pressure(now)?));
        self.windows.iter().filter_map(pair).collect()
    }

    /// The window with the least left at `now`; the first one on a tie.
    pub fn binding(&self, now: Unix) -> Option<&Window> {
        // `min_by` keeps the first of several equal elements, which is the tie
        // rule. `left` is never NaN, so the total order is the numeric one.
        self.windows
            .iter()
            .min_by(|a, b| a.left(now).total_cmp(&b.left(now)))
    }

    /// When the binding window resets, if that lies in the future.
    pub fn next_reset(&self, now: Unix) -> Option<Unix> {
        self.binding(now)?.resets_at.filter(|&reset| reset > now)
    }

    /// This reading with each window weighed against the window of the same
    /// name in `stored`, an earlier reading of the same pot. Meant for
    /// readings that several sessions report on their own, where one that
    /// has been idle keeps showing what its last answer said:
    ///
    /// - with the same reset, the window that has used more is kept, because
    ///   a count only grows within its window;
    /// - with a later reset, the new window is taken as it is: the old one
    ///   has started afresh since;
    /// - with an earlier reset, the stored window stays: the new one comes
    ///   from a window that has ended.
    ///
    /// A window without a reset on either side, or without a stored
    /// counterpart, is taken as it is.
    ///
    /// A stored window that this reading does not have at all is carried
    /// over, at the place it had, for as long as its reset lies ahead of
    /// this reading. A client may report one window without the other, and
    /// a week that is nearly used up must not vanish because one status
    /// line only spoke of the five hours. A stored window without a reset,
    /// or with one that has passed, is not carried: nothing says that it
    /// still counts.
    ///
    /// A stored window whose reset cannot be one, judged at the time of this
    /// reading ([`Window::reset_can_be_one`]), says nothing: it neither
    /// stays in place of a new window nor is carried. That is how a store
    /// that holds such a window gets rid of it. Everything else is this
    /// reading's.
    #[must_use]
    pub fn kept_against(mut self, stored: Option<&Reading>) -> Reading {
        let Some(stored) = stored else {
            return self;
        };
        let now = self.observed_at;
        for window in &mut self.windows {
            let earlier = stored.windows.iter().find(|old| old.name == window.name);
            let stays = |old: &&Window| old.reset_can_be_one(now) && outweighs(old, window);
            if let Some(kept) = earlier.filter(stays) {
                *window = kept.clone();
            }
        }
        for (place, old) in stored.windows.iter().enumerate() {
            let known = self.windows.iter().any(|window| window.name == old.name);
            let ahead = old.resets_at.is_some_and(|reset| reset > now);
            if !known && ahead && old.reset_can_be_one(now) {
                let place = place.min(self.windows.len());
                self.windows.insert(place, old.clone());
            }
        }
        self
    }
}

/// Whether the stored window `old` says more than the new window `new` of
/// the same name; see [`Reading::kept_against`].
fn outweighs(old: &Window, new: &Window) -> bool {
    match (old.resets_at, new.resets_at) {
        (Some(old_reset), Some(new_reset)) if old_reset == new_reset => old.used > new.used,
        (Some(old_reset), Some(new_reset)) => old_reset > new_reset,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
