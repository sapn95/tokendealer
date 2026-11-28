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
    /// counterpart, is taken as it is. Everything else is this reading's.
    #[must_use]
    pub fn kept_against(mut self, stored: Option<&Reading>) -> Reading {
        let Some(stored) = stored else {
            return self;
        };
        for window in &mut self.windows {
            let earlier = stored.windows.iter().find(|old| old.name == window.name);
            if let Some(kept) = earlier.filter(|old| outweighs(old, window)) {
                *window = kept.clone();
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
mod tests {
    use super::*;

    /// The instant the tests call "now"; any value far from zero will do.
    const NOW: Unix = 1_800_000_000;

    /// Five hours, the length of the short window in the fixtures.
    const FIVE_HOURS: i64 = 5 * 3_600;

    /// A week, the length of the long window in the fixtures.
    const WEEK: i64 = 7 * 86_400;

    /// A window that has used `used` and carries neither reset nor length.
    fn window(name: &str, used: f64) -> Window {
        Window {
            name: name.to_string(),
            used,
            resets_at: None,
            length_secs: None,
            detail: None,
        }
    }

    /// A window of `length` seconds that resets `resets_in` seconds after
    /// [`NOW`]; a negative `resets_in` is a reset that has passed.
    fn timed(name: &str, used: f64, resets_in: i64, length: i64) -> Window {
        Window {
            resets_at: Some(NOW + resets_in),
            length_secs: Some(length),
            ..window(name, used)
        }
    }

    /// A reading of the pot `example` with these windows.
    fn reading(windows: Vec<Window>) -> Reading {
        Reading {
            pot: "example".to_string(),
            observed_at: NOW,
            source: "example-source".to_string(),
            estimate: false,
            windows,
            note: None,
        }
    }

    #[test]
    fn what_is_left_is_what_was_not_used() {
        let used = 0.34;
        assert_eq!(window("5h", used).left(NOW), 1.0 - used);
    }

    #[test]
    fn an_untouched_window_has_everything_left() {
        assert_eq!(window("5h", 0.0).left(NOW), 1.0);
    }

    #[test]
    fn a_window_used_beyond_its_limit_has_nothing_left() {
        assert_eq!(window("5h", 1.3).left(NOW), 0.0);
    }

    #[test]
    fn a_negative_use_does_not_leave_more_than_everything() {
        assert_eq!(window("5h", -0.2).left(NOW), 1.0);
    }

    #[test]
    fn a_use_that_is_not_a_number_leaves_nothing_and_never_nan() {
        assert_eq!(window("5h", f64::NAN).left(NOW), 0.0);
    }

    #[test]
    fn an_infinite_use_stays_within_bounds() {
        assert_eq!(window("5h", f64::INFINITY).left(NOW), 0.0);
        assert_eq!(window("5h", f64::NEG_INFINITY).left(NOW), 1.0);
    }

    #[test]
    fn a_window_whose_reset_has_passed_counts_as_untouched() {
        assert_eq!(timed("5h", 0.9, -60, FIVE_HOURS).left(NOW), 1.0);
    }

    #[test]
    fn a_window_that_resets_right_now_counts_as_untouched() {
        assert_eq!(timed("5h", 0.9, 0, FIVE_HOURS).left(NOW), 1.0);
    }

    #[test]
    fn a_reset_still_ahead_does_not_refill_the_window() {
        let used = 0.9;
        assert_eq!(timed("5h", used, 1, FIVE_HOURS).left(NOW), 1.0 - used);
    }

    #[test]
    fn pressure_at_the_start_of_a_window_is_the_share_left() {
        let used = 0.25;
        let fresh = timed("7d", used, WEEK, WEEK);
        assert_eq!(fresh.pressure(NOW), Some(1.0 - used));
    }

    #[test]
    fn pressure_in_the_middle_of_a_window_is_left_over_time_left() {
        let used = 0.2;
        let halfway = timed("7d", used, WEEK / 2, WEEK);
        assert_eq!(halfway.pressure(NOW), Some((1.0 - used) / 0.5));
    }

    #[test]
    fn pressure_below_one_means_the_quota_runs_out_before_the_reset() {
        let halfway = timed("7d", 0.8, WEEK / 2, WEEK);
        assert!(halfway.pressure(NOW).unwrap() < 1.0);
    }

    #[test]
    fn the_time_share_is_never_taken_as_less_than_a_hundredth() {
        let used = 0.5;
        // One second of a week is far less than a hundredth of it.
        let ending = timed("7d", used, 1, WEEK);
        assert_eq!(ending.pressure(NOW), Some((1.0 - used) / MIN_TIME_SHARE));
    }

    #[test]
    fn pressure_never_exceeds_one_hundred() {
        let ending = timed("7d", 0.0, 1, WEEK);
        assert_eq!(ending.pressure(NOW), Some(MAX_PRESSURE));
    }

    #[test]
    fn a_window_whose_reset_has_passed_has_no_pressure() {
        assert_eq!(timed("5h", 0.9, -60, FIVE_HOURS).pressure(NOW), None);
    }

    #[test]
    fn a_window_that_resets_right_now_has_no_pressure() {
        assert_eq!(timed("5h", 0.9, 0, FIVE_HOURS).pressure(NOW), None);
    }

    #[test]
    fn there_is_no_pressure_without_a_reset_time() {
        let open_ended = Window {
            length_secs: Some(WEEK),
            ..window("7d", 0.5)
        };
        assert_eq!(open_ended.pressure(NOW), None);
    }

    #[test]
    fn there_is_no_pressure_without_a_length() {
        let unsized_window = Window {
            resets_at: Some(NOW + 3_600),
            ..window("7d", 0.5)
        };
        assert_eq!(unsized_window.pressure(NOW), None);
    }

    #[test]
    fn a_length_of_zero_or_less_gives_no_pressure() {
        assert_eq!(timed("7d", 0.5, 3_600, 0).pressure(NOW), None);
        assert_eq!(timed("7d", 0.5, 3_600, -WEEK).pressure(NOW), None);
    }

    #[test]
    fn a_reset_further_away_than_the_window_is_long_counts_as_a_full_window() {
        let used = 0.4;
        let skewed = timed("7d", used, 2 * WEEK, WEEK);
        assert_eq!(skewed.pressure(NOW), Some(1.0 - used));
    }

    #[test]
    fn an_empty_window_has_no_pressure_to_be_used() {
        assert_eq!(timed("7d", 1.0, WEEK / 2, WEEK).pressure(NOW), Some(0.0));
    }

    #[test]
    fn a_reading_without_windows_has_nothing_to_report() {
        let bare = reading(Vec::new());
        assert_eq!(bare.left(NOW), None);
        assert_eq!(bare.pressure(NOW), None);
        assert_eq!(bare.binding(NOW), None);
        assert_eq!(bare.next_reset(NOW), None);
    }

    #[test]
    fn a_reading_is_as_full_as_its_emptiest_window() {
        let (short, long) = (0.34, 0.61);
        let both = reading(vec![window("5h", short), window("7d", long)]);
        assert_eq!(both.left(NOW), Some(1.0 - short.max(long)));
    }

    #[test]
    fn the_binding_window_is_the_one_with_the_least_left() {
        let both = reading(vec![window("5h", 0.34), window("7d", 0.61)]);
        assert_eq!(both.binding(NOW).map(|w| w.name.as_str()), Some("7d"));
    }

    #[test]
    fn the_first_window_binds_on_a_tie() {
        let tied = reading(vec![window("5h", 0.5), window("7d", 0.5)]);
        assert_eq!(tied.binding(NOW).map(|w| w.name.as_str()), Some("5h"));
    }

    #[test]
    fn a_window_whose_reset_has_passed_does_not_bind() {
        let stale = reading(vec![
            timed("5h", 0.99, -60, FIVE_HOURS),
            timed("7d", 0.2, WEEK / 2, WEEK),
        ]);
        assert_eq!(stale.binding(NOW).map(|w| w.name.as_str()), Some("7d"));
    }

    #[test]
    fn a_reading_with_a_window_running_hot_reports_the_lowest_pressure() {
        // Half of each window's time is left. The short one has 0.9 / 0.5,
        // the long one 0.2 / 0.5, which is below 1.0 and so running hot.
        let short = timed("5h", 0.1, FIVE_HOURS / 2, FIVE_HOURS);
        let long = timed("7d", 0.8, WEEK / 2, WEEK);
        let (calm, hot) = (short.pressure(NOW).unwrap(), long.pressure(NOW).unwrap());
        assert!(hot < 1.0 && calm > 1.0, "{hot} {calm}");
        assert_eq!(reading(vec![short, long]).pressure(NOW), Some(hot));
    }

    #[test]
    fn the_hottest_of_several_windows_running_hot_is_reported() {
        let short = timed("5h", 0.9, FIVE_HOURS / 2, FIVE_HOURS);
        let long = timed("7d", 0.8, WEEK / 2, WEEK);
        let expected = short
            .pressure(NOW)
            .unwrap()
            .min(long.pressure(NOW).unwrap());
        assert!(expected < 1.0, "{expected}");
        assert_eq!(reading(vec![long, short]).pressure(NOW), Some(expected));
    }

    #[test]
    fn a_short_window_running_hot_counts_before_a_long_one_about_to_expire() {
        // A tenth of the short window is left for half its time: 0.2. The
        // long one would lose four fifths within its last tenth: 8.0. What
        // can be used now is bounded by the short one.
        let short = timed("5h", 0.9, FIVE_HOURS / 2, FIVE_HOURS);
        let long = timed("7d", 0.2, WEEK / 10, WEEK);
        let expected = short.pressure(NOW);
        assert_eq!(reading(vec![short, long]).pressure(NOW), expected);
    }

    #[test]
    fn with_no_window_running_hot_a_reading_reports_the_pressure_of_its_longest_window() {
        // The short window is barely touched and has most of its time left,
        // so its pressure is close to 1.0. The long one is the quota that
        // expires: 0.8 left for a tenth of the week.
        let short = timed("5h", 0.01, FIVE_HOURS * 9 / 10, FIVE_HOURS);
        let long = timed("7d", 0.2, WEEK / 10, WEEK);
        let (low, expiring) = (short.pressure(NOW).unwrap(), long.pressure(NOW).unwrap());
        assert!(1.0 <= low && low < expiring, "{low} {expiring}");
        assert_eq!(reading(vec![short, long]).pressure(NOW), Some(expiring));
    }

    #[test]
    fn the_longest_window_counts_even_when_a_shorter_one_has_more_pressure() {
        // The short window would lose more, but it comes back in hours; the
        // week is what is paid for and gone at its reset.
        let short = timed("5h", 0.0, FIVE_HOURS / 10, FIVE_HOURS);
        let long = timed("7d", 0.4, WEEK / 2, WEEK);
        let (higher, expected) = (short.pressure(NOW).unwrap(), long.pressure(NOW).unwrap());
        assert!(1.0 <= expected && expected < higher, "{expected} {higher}");
        assert_eq!(reading(vec![short, long]).pressure(NOW), Some(expected));
    }

    #[test]
    fn a_window_exactly_on_pace_is_not_running_hot() {
        // Half used at half time is 1.0 exactly, in binary too.
        let short = timed("5h", 0.5, FIVE_HOURS / 2, FIVE_HOURS);
        let long = timed("7d", 0.2, WEEK / 2, WEEK);
        assert_eq!(short.pressure(NOW), Some(1.0));
        let expected = long.pressure(NOW);
        assert_eq!(reading(vec![short, long]).pressure(NOW), expected);
    }

    #[test]
    fn a_window_whose_reset_has_passed_is_left_out_of_a_readings_pressure() {
        // Read before its reset, the short window was all but empty. It has
        // started afresh since, so only the week says anything.
        let stale = timed("5h", 0.99, -3_600, FIVE_HOURS);
        let long = timed("7d", 0.2, WEEK / 10, WEEK);
        let expected = long.pressure(NOW);
        assert_eq!(reading(vec![stale, long]).pressure(NOW), expected);
    }

    #[test]
    fn a_reading_whose_windows_have_all_passed_their_reset_has_no_pressure() {
        let stale = reading(vec![
            timed("5h", 0.4, -60, FIVE_HOURS),
            timed("7d", 0.4, -60, WEEK),
        ]);
        assert_eq!(stale.pressure(NOW), None);
    }

    #[test]
    fn the_first_of_two_windows_of_the_greatest_length_counts() {
        let first = timed("7d", 0.2, WEEK / 2, WEEK);
        let second = timed("7d-other", 0.4, WEEK / 2, WEEK);
        let expected = first.pressure(NOW);
        assert_ne!(expected, second.pressure(NOW));
        assert_eq!(reading(vec![first, second]).pressure(NOW), expected);
    }

    #[test]
    fn windows_without_pressure_are_skipped_when_a_reading_reports_it() {
        let timed_window = timed("7d", 0.2, WEEK / 2, WEEK);
        let expected = timed_window.pressure(NOW);
        let mixed = reading(vec![window("month", 0.99), timed_window]);
        assert_eq!(mixed.pressure(NOW), expected);
    }

    #[test]
    fn a_reading_has_no_pressure_when_none_of_its_windows_has() {
        assert_eq!(reading(vec![window("month", 0.5)]).pressure(NOW), None);
    }

    #[test]
    fn the_next_reset_is_that_of_the_binding_window() {
        let both = reading(vec![
            timed("5h", 0.1, 3_600, FIVE_HOURS),
            timed("7d", 0.9, 86_400, WEEK),
        ]);
        assert_eq!(both.next_reset(NOW), Some(NOW + 86_400));
    }

    #[test]
    fn a_reset_that_is_not_in_the_future_is_not_a_next_reset() {
        assert_eq!(
            reading(vec![timed("5h", 0.5, 0, FIVE_HOURS)]).next_reset(NOW),
            None
        );
        assert_eq!(
            reading(vec![timed("5h", 0.5, -1, FIVE_HOURS)]).next_reset(NOW),
            None
        );
    }

    #[test]
    fn a_binding_window_without_a_reset_time_gives_no_next_reset() {
        let both = reading(vec![
            timed("5h", 0.1, 3_600, FIVE_HOURS),
            window("month", 0.9),
        ]);
        assert_eq!(both.next_reset(NOW), None);
    }

    /// A reading of `example` whose one window `5h` has used `used` and
    /// resets `resets_in` seconds after [`NOW`].
    fn five_hours(used: f64, resets_in: i64) -> Reading {
        reading(vec![timed("5h", used, resets_in, FIVE_HOURS)])
    }

    #[test]
    fn a_window_with_the_same_reset_keeps_the_larger_share() {
        let stored = five_hours(0.6, 3_600);
        let idle = five_hours(0.4, 3_600);
        assert_eq!(idle.kept_against(Some(&stored)), stored);
        let busy = five_hours(0.7, 3_600);
        assert_eq!(busy.clone().kept_against(Some(&stored)), busy);
    }

    #[test]
    fn a_window_with_a_later_reset_is_taken_as_it_is() {
        let stored = five_hours(0.9, 3_600);
        let fresh = five_hours(0.1, 3_600 + FIVE_HOURS);
        assert_eq!(fresh.clone().kept_against(Some(&stored)), fresh);
    }

    #[test]
    fn a_window_with_an_earlier_reset_leaves_the_stored_one() {
        let stored = five_hours(0.1, 3_600 + FIVE_HOURS);
        let ended = five_hours(0.9, 3_600);
        let kept = ended.kept_against(Some(&stored));
        assert_eq!(kept.windows, stored.windows);
    }

    #[test]
    fn a_window_without_a_counterpart_or_a_reset_is_taken_as_it_is() {
        let stored = reading(vec![timed("7d", 0.9, 3_600, WEEK), window("5h", 0.9)]);
        let fresh = reading(vec![timed("5h", 0.1, 3_600, FIVE_HOURS), window("7d", 0.2)]);
        assert_eq!(fresh.clone().kept_against(Some(&stored)), fresh);
        assert_eq!(fresh.clone().kept_against(None), fresh);
    }

    #[test]
    fn what_is_not_a_window_comes_from_the_new_reading() {
        let stored = Reading {
            note: Some("example note".to_string()),
            ..five_hours(0.6, 3_600)
        };
        let fresh = Reading {
            observed_at: NOW + 60,
            ..five_hours(0.4, 3_600)
        };
        let kept = fresh.kept_against(Some(&stored));
        assert_eq!((kept.observed_at, kept.note), (NOW + 60, None));
    }
}
