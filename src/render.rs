//! Text for people: the status table and the status line.
//!
//! Plain text without colour or cursor control, so the output is the same in
//! a terminal, in a pipe and inside another program's status line.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::config::{Cost, Pot};
use crate::profile::Resolved;
use crate::quota::{Reading, Window};
use crate::rank::{self, Ranked, State};
use crate::time::{self, Unix};

/// The column titles of the status table.
const HEADER: [&str; 6] = ["#", "pot", "client", "left", "resets", "note"];

/// What a table cell shows when its value is not known.
const UNKNOWN: &str = "-";

/// The space between two columns of the status table.
const GAP: &str = "  ";

/// The longest status line, in characters.
const STATUSLINE_WIDTH: usize = 80;

/// How old a reading may be, in seconds, before the status table says when it
/// was taken.
const FRESH_SECS: i64 = 3_600;

/// A share as a whole percentage: `0.984` is `98%`. Values are clamped to 0
/// to 100 and rounded half up.
pub fn percent(share: f64) -> String {
    // The conversion saturates: a negative share and one that is not a number
    // both become 0.
    let whole = ((share * 100.0).round() as u64).min(100);
    format!("{whole}%")
}

/// One pot in a sentence: `kiro-work (98% left, resets in 3d 2h)`,
/// `kiro-work (5% left, reserve)` for a pot that is down to its reserve,
/// `claude-work (metered)`, `copilot-work (nothing known yet)`,
/// `kiro-work (empty, resets in 3d 2h)`.
pub fn pot_summary(entry: &Ranked, now: Unix) -> String {
    let mut facts = vec![amount_left(entry)];
    if let Some(span) = until_reset(entry.resets_at, now) {
        facts.push(format!("resets in {span}"));
    }
    format!("{} ({})", entry.pot.id, facts.join(", "))
}

/// How much a pot has left, in the words of [`pot_summary`]. A pot at its
/// reserve says so, because the share alone would read as quota to hand out.
/// A metered pot without a known share is not a pot nobody has looked at yet:
/// it has no quota to report, so it says what it is instead.
fn amount_left(entry: &Ranked) -> String {
    match (entry.state, entry.left) {
        (State::Exhausted, _) => "empty".to_string(),
        (State::Reserved, Some(left)) => format!("{} left, reserve", percent(left)),
        (_, Some(left)) => format!("{} left", percent(left)),
        (_, None) if entry.pot.cost == Cost::Metered => "metered".to_string(),
        (_, None) => "nothing known yet".to_string(),
    }
}

/// The time until a reset, for people. `None` when the reset is unknown or
/// not in the future, so that nothing ever "resets in now".
fn until_reset(resets_at: Option<Unix>, now: Unix) -> Option<String> {
    let seconds = resets_at?.saturating_sub(now);
    (seconds > 0).then(|| time::human_duration(seconds))
}

/// The table `tokendealer status` prints.
///
/// The first line names the profile and why, or says that none is set. Then
/// one row per pot in ranked order with the columns `#`, `pot`, `client`,
/// `left`, `resets` and `note`. Columns are padded with spaces to the widest
/// cell. Without pots the table is replaced by one line saying so.
///
/// - `pot`: the session's own pot is marked with `*` after its name, and with
///   `*!` when `mismatch` says that the session's profile may not use it.
/// - `left`: starts with `~` when the pot's reading is an estimate.
/// - `note`: the ranked reason; then what the reading itself says, its `note`
///   or else the `detail` of its binding window; then `as of 3d 2h ago` for a
///   reading taken more than an hour before `now`. The parts are joined with
///   `; `.
///
/// The reading of a pot is looked up in `readings` by pot id.
pub fn status(
    profile: Option<&Resolved>,
    own: Option<&Pot>,
    mismatch: bool,
    ranked: &[Ranked],
    readings: &BTreeMap<String, Reading>,
    now: Unix,
) -> String {
    let mut lines = vec![profile_line(profile)];
    if ranked.is_empty() {
        lines.push("no pots to show".to_string());
    } else {
        let rows = ranked.iter().zip(1..).map(|(entry, position)| {
            let mark = own_mark(entry, own, mismatch);
            row(position, entry, mark, readings.get(&entry.pot.id), now)
        });
        lines.extend(table(rows.collect()));
    }
    lines.join("\n") + "\n"
}

/// The first line of the status table: the profile and why it applies, or
/// how to set one. The reason may quote a repository's remote, which is not
/// our text, so it is made [`printable`].
fn profile_line(profile: Option<&Resolved>) -> String {
    match profile {
        Some(resolved) => {
            let because = printable(&resolved.because());
            format!("profile: {} ({because})", resolved.profile)
        }
        None => "profile: none set (pin one with `tokendealer profile set <name>`)".to_string(),
    }
}

/// The cells of one pot's row, in the order of [`HEADER`]. `mark` is what
/// [`own_mark`] gave for the pot.
fn row(
    position: usize,
    entry: &Ranked,
    mark: &str,
    reading: Option<&Reading>,
    now: Unix,
) -> [String; 6] {
    let resets = until_reset(entry.resets_at, now).map(|span| format!("in {span}"));
    [
        position.to_string(),
        format!("{}{mark}", entry.pot.id),
        entry.pot.client.to_string(),
        left_cell(entry, reading),
        resets.unwrap_or_else(|| UNKNOWN.to_string()),
        note_cell(entry, reading, now),
    ]
}

/// What follows a pot's name in the table: `*` for the session's own pot,
/// `*!` when that pot is outside the session's profile, nothing for any other.
fn own_mark(entry: &Ranked, own: Option<&Pot>, mismatch: bool) -> &'static str {
    match (is_own(entry, own), mismatch) {
        (false, _) => "",
        (true, false) => "*",
        (true, true) => "*!",
    }
}

/// The `left` cell: the share as a percentage, with `~` in front when it rests
/// on an estimate rather than on the client's own count. An unknown share
/// stays a plain dash, there is nothing to be approximate about.
fn left_cell(entry: &Ranked, reading: Option<&Reading>) -> String {
    let Some(left) = entry.left else {
        return UNKNOWN.to_string();
    };
    let estimated = reading.is_some_and(|reading| reading.estimate);
    let mark = if estimated { "~" } else { "" };
    format!("{mark}{}", percent(left))
}

/// The `note` cell: why the pot stands where it stands, what its reading says
/// in words, and how old the reading is when that matters. What a reading says
/// was written by a client, so the cell is made [`printable`].
fn note_cell(entry: &Ranked, reading: Option<&Reading>, now: Unix) -> String {
    let parts = [
        Some(entry.reason.clone()),
        reading.and_then(|reading| in_words(reading, now)),
        reading.and_then(|reading| age(reading, now)),
    ];
    let parts: Vec<String> = parts
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect();
    printable(&parts.join("; "))
}

/// What a reading says in words: its own note, or without one the amounts
/// behind its binding window, such as `199.4 of 10000 credits`.
fn in_words(reading: &Reading, now: Unix) -> Option<String> {
    let detail = || reading.binding(now)?.detail.clone();
    reading.note.clone().or_else(detail)
}

/// How long ago a reading was taken, as `as of 3d 2h ago`. `None` while it is
/// no older than [`FRESH_SECS`]: only an old reading needs the warning.
fn age(reading: &Reading, now: Unix) -> Option<String> {
    let seconds = now.saturating_sub(reading.observed_at);
    (seconds > FRESH_SECS).then(|| format!("as of {} ago", time::human_duration(seconds)))
}

/// Whether a ranked pot is the one the session draws from.
fn is_own(entry: &Ranked, own: Option<&Pot>) -> bool {
    own.is_some_and(|pot| pot.id == entry.pot.id)
}

/// Lay rows out below the header, each column as wide as its widest cell.
/// Width is counted in characters, and no line ends in padding.
fn table(rows: Vec<[String; 6]>) -> Vec<String> {
    let mut all = vec![HEADER.map(str::to_string)];
    all.extend(rows);
    let mut widths = [0; 6];
    for cells in &all {
        for (width, cell) in widths.iter_mut().zip(cells) {
            *width = (*width).max(cell.chars().count());
        }
    }
    all.iter()
        .map(|cells| {
            let padded = cells.iter().zip(widths);
            let padded: Vec<String> = padded
                .map(|(cell, width)| format!("{cell:<width$}"))
                .collect();
            padded.join(GAP).trim_end().to_string()
        })
        .collect()
}

/// The same facts as [`status`] for programs: an object with `profile`
/// (`name` and `because`, or null), `own_pot` (id or null), `mismatch` (whether
/// the session's profile may not use its own pot) and `pots`, an array in
/// ranked order.
///
/// Each pot is an object with `id`, `label` (the pot's longer name, or null
/// when the configuration gives it none), `client`, `state`, `cost`, `left`,
/// `pressure`, `resets_at` and `reason`, and then what its reading holds:
/// `observed_at`, `estimate`, `source`, `note` and `windows`, an array of
/// objects with `name`, `used` and `resets_at`. Unknown numbers are null.
/// Without a reading, looked up in `readings` by pot id, the reading's values
/// are null and `windows` is empty.
pub fn status_json(
    profile: Option<&Resolved>,
    own: Option<&Pot>,
    mismatch: bool,
    ranked: &[Ranked],
    readings: &BTreeMap<String, Reading>,
) -> Value {
    let profile = profile.map(|resolved| {
        json!({
            "name": resolved.profile,
            "because": resolved.because(),
        })
    });
    let pots = ranked
        .iter()
        .map(|entry| pot_json(entry, readings.get(&entry.pot.id)));
    json!({
        "profile": profile,
        "own_pot": own.map(|pot| pot.id.as_str()),
        "mismatch": mismatch,
        "pots": pots.collect::<Vec<Value>>(),
    })
}

/// One pot of [`status_json`]. Shares are the plain numbers between 0 and 1,
/// not percentages, so a program can do its own arithmetic.
fn pot_json(entry: &Ranked, reading: Option<&Reading>) -> Value {
    let windows = reading.into_iter().flat_map(|reading| &reading.windows);
    json!({
        "id": entry.pot.id,
        "label": entry.pot.label,
        "client": entry.pot.client.as_str(),
        "state": state_name(entry.state),
        "cost": cost_name(entry.pot.cost),
        "left": entry.left,
        "pressure": entry.pressure,
        "resets_at": entry.resets_at,
        "reason": entry.reason,
        "observed_at": reading.map(|reading| reading.observed_at),
        "estimate": reading.map(|reading| reading.estimate),
        "source": reading.map(|reading| reading.source.as_str()),
        "note": reading.and_then(|reading| reading.note.as_deref()),
        "windows": windows.map(window_json).collect::<Vec<Value>>(),
    })
}

/// One window of a pot in [`status_json`]: its name, the share used as the
/// client reported it, and when it starts afresh.
fn window_json(window: &Window) -> Value {
    json!({
        "name": window.name,
        "used": window.used,
        "resets_at": window.resets_at,
    })
}

/// A state as it is written in JSON.
fn state_name(state: State) -> &'static str {
    match state {
        State::Ready => "ready",
        State::Unknown => "unknown",
        State::Reserved => "reserved",
        State::Exhausted => "exhausted",
    }
}

/// A cost as it is written in JSON, which is also how the configuration
/// spells it.
fn cost_name(cost: Cost) -> &'static str {
    match cost {
        Cost::Flat => "flat",
        Cost::Metered => "metered",
    }
}

/// The status line segment: one line, no newline, at most about 80 columns.
///
/// `private | claude-private 5h 66% 7d 39% left | next kiro-private 98%` when
/// all is known. The profile is `?` when none is set. The middle part lists
/// the windows of the session's own pot, from its reading in `readings`, and
/// is left out without one. The last part names the best usable pot and is
/// left out when that is the session's own pot or when there is none.
///
/// When `mismatch` says that the session's profile may not use its pot, the
/// first part is a warning instead of the profile alone:
/// `!! work on claude-private | claude-private 5h 66% left | next kiro-work 98%`,
/// or `!! work on an unknown account | next kiro-work 98%` without an own pot.
/// The warning names the pot a second time, so such a line reaches the width
/// limit sooner; what is cut is its end, never the warning.
pub fn statusline(
    profile: Option<&Resolved>,
    own: Option<&Pot>,
    mismatch: bool,
    ranked: &[Ranked],
    readings: &BTreeMap<String, Reading>,
    now: Unix,
) -> String {
    let reading = own.and_then(|pot| readings.get(&pot.id));
    compose(profile, own, &shares_left(reading, now), mismatch, ranked)
}

/// A window's name and the share it has left.
type Share<'a> = (&'a str, f64);

/// What each window of a reading has left at `now`; nothing without a
/// reading. This is the one place where the status line asks the quota rules,
/// so that everything after it works on plain numbers.
fn shares_left(reading: Option<&Reading>, now: Unix) -> Vec<Share<'_>> {
    let windows = reading.into_iter().flat_map(|reading| &reading.windows);
    windows
        .map(|window| (window.name.as_str(), window.left(now)))
        .collect()
}

/// Put the status line together from its up to three parts. `shares` are
/// those of the session's own pot.
fn compose(
    profile: Option<&Resolved>,
    own: Option<&Pot>,
    shares: &[Share],
    mismatch: bool,
    ranked: &[Ranked],
) -> String {
    let profile = profile.map_or("?", |resolved| resolved.profile.as_str());
    let line = |shown: usize| {
        let parts = [
            Some(first_part(profile, own, mismatch)),
            own.and_then(|pot| window_list(&pot.id, shares)),
            next_part(own, ranked, shown),
        ];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        parts.join(" | ")
    };
    // The second pot of the last part goes before anything is cut.
    let full = line(NEXT_SHOWN);
    if printable(&full).chars().count() <= STATUSLINE_WIDTH {
        return one_line(&full);
    }
    one_line(&line(1))
}

/// The first part of the status line: the profile, or with a mismatch the
/// warning that this profile is being worked on from the wrong pot. It comes
/// first so that the cut at the width limit can never take it away.
fn first_part(profile: &str, own: Option<&Pot>, mismatch: bool) -> String {
    match (mismatch, own) {
        (false, _) => profile.to_string(),
        (true, Some(pot)) => format!("!! {profile} on {}", pot.id),
        (true, None) => format!("!! {profile} on an unknown account"),
    }
}

/// A pot and the share left in each of its windows, as
/// `claude-private 5h 66% 7d 39% left`. `None` without windows: a pot's name
/// followed by `left` alone would say nothing.
fn window_list(pot_id: &str, shares: &[Share]) -> Option<String> {
    if shares.is_empty() {
        return None;
    }
    let windows: Vec<String> = shares
        .iter()
        .map(|(name, left)| format!("{name} {}", percent(*left)))
        .collect();
    Some(format!("{pot_id} {} left", windows.join(" ")))
}

/// The last part of the status line: the pots to turn to next, as
/// `next kiro-work 98%, copilot-work`. The first is the one of
/// `tokendealer next`, [`rank::best`], the first usable pot in ranked order;
/// up to `shown` usable pots follow it in that order, the session's own pot
/// left out. A pot without a known share is named alone.
///
/// `None` when no pot is usable, and when the best one is the session's own,
/// because then there is nowhere better to go. Where `run` would send a task
/// is another question; see [`crate::exec::handover_pot`].
fn next_part(own: Option<&Pot>, ranked: &[Ranked], shown: usize) -> Option<String> {
    let best = rank::best(ranked).filter(|best| !is_own(best, own))?;
    let shown: Vec<String> = ranked
        .iter()
        .filter(|entry| entry.state.usable() && !is_own(entry, own))
        .take(shown)
        .map(|entry| match entry.left {
            Some(left) => format!("{} {}", entry.pot.id, percent(left)),
            None => entry.pot.id.clone(),
        })
        .collect();
    debug_assert!(
        shown
            .first()
            .is_some_and(|first| first.starts_with(&best.pot.id))
    );
    Some(format!("next {}", shown.join(", ")))
}

/// How many pots the last part of the status line names at most.
const NEXT_SHOWN: usize = 2;

/// Make text fit a status line: [`printable`], and cut to
/// [`STATUSLINE_WIDTH`] characters with a `…` in the last place when it is
/// longer. Window names come from a client, so neither their number nor their
/// length is ours to trust.
fn one_line(text: &str) -> String {
    let text = printable(text);
    if text.chars().count() <= STATUSLINE_WIDTH {
        return text;
    }
    let kept = text.chars().take(STATUSLINE_WIDTH - 1);
    kept.chain(['…']).collect()
}

/// `text` with every control character, line separator, bidirectional
/// control and invisible formatting character (zero-width characters, the
/// soft hyphen, invisible operators, interlinear annotation marks, the tag
/// characters and fillers that draw nothing) replaced by a space, so that text from a
/// repository, a client or the system can neither start a line of its own,
/// nor steer a terminal, nor show other text than it holds. This is the one
/// statement of the rule: every line a hook, a table, `doctor` or an error
/// message writes goes through here.
pub(crate) fn printable(text: &str) -> String {
    let breaks = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{2028}'
                    | '\u{2029}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{061c}'
                    | '\u{200b}'..='\u{200d}'
                    | '\u{2060}'..='\u{2064}'
                    | '\u{206a}'..='\u{206f}'
                    | '\u{00ad}'
                    | '\u{180e}'
                    | '\u{3164}'
                    | '\u{fff9}'..='\u{fffb}'
                    | '\u{feff}'
                    | '\u{e0000}'..='\u{e007f}'
            )
    };
    text.chars()
        .map(|c| if breaks(c) { ' ' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clients::ClientKind;
    use crate::profile::Source;

    #[test]
    fn bidi_controls_and_zero_width_characters_are_written_as_spaces() {
        let hidden = [
            '\u{202a}',
            '\u{202b}',
            '\u{202c}',
            '\u{202d}',
            '\u{202e}',
            '\u{2066}',
            '\u{2067}',
            '\u{2068}',
            '\u{2069}',
            '\u{200b}',
            '\u{200c}',
            '\u{200d}',
            '\u{2060}',
            '\u{feff}',
            '\u{200e}',
            '\u{200f}',
            '\u{061c}',
            '\u{00ad}',
            '\u{2061}',
            '\u{2064}',
            '\u{206a}',
            '\u{206f}',
            '\u{180e}',
            '\u{3164}',
            '\u{fff9}',
            '\u{fffb}',
            '\u{e0000}',
            '\u{e0041}',
            '\u{e007f}',
        ];
        for c in hidden {
            assert_eq!(printable(&format!("a{c}b")), "a b", "{:04x}", u32::from(c));
        }
        assert_eq!(printable("rëpo \u{2014} ok"), "rëpo \u{2014} ok");
    }

    /// The moment every test looks at the pots.
    const NOW: Unix = 1_800_000_000;
    /// An hour in seconds.
    const HOUR: i64 = 3_600;
    /// A day in seconds.
    const DAY: i64 = 24 * HOUR;

    /// A flat-rate pot of one profile with nothing special about it.
    fn pot_of(profile: &str, id: &str, client: ClientKind) -> Pot {
        Pot {
            id: id.to_string(),
            client,
            profiles: vec![profile.to_string()],
            label: None,
            cost: Cost::Flat,
            priority: 0,
            reserve_percent: 0,
            limit: None,
            home: None,
            when_env: BTreeMap::new(),
            env: BTreeMap::new(),
            env_pass: Vec::new(),
            args: Vec::new(),
            read_tools: Vec::new(),
            executor: true,
            require: Vec::new(),
        }
    }

    /// A flat-rate pot of the `work` profile.
    fn pot(id: &str, client: ClientKind) -> Pot {
        pot_of("work", id, client)
    }

    /// A flat-rate pot of the `private` profile.
    fn private_pot(id: &str, client: ClientKind) -> Pot {
        pot_of("private", id, client)
    }

    /// A pot that bills every use.
    fn metered(id: &str, client: ClientKind) -> Pot {
        Pot {
            cost: Cost::Metered,
            ..pot(id, client)
        }
    }

    /// A pot that can take work, with a share left and a reset after `resets_in`.
    fn ready<'a>(pot: &'a Pot, left: f64, resets_in: i64, reason: &str) -> Ranked<'a> {
        Ranked {
            pot,
            state: State::Ready,
            left: Some(left),
            pressure: Some(1.5),
            resets_at: Some(NOW + resets_in),
            reason: reason.to_string(),
        }
    }

    /// A pot nothing is known about.
    fn unknown<'a>(pot: &'a Pot, reason: &str) -> Ranked<'a> {
        Ranked {
            pot,
            state: State::Unknown,
            left: None,
            pressure: None,
            resets_at: None,
            reason: reason.to_string(),
        }
    }

    /// A pot with nothing left until a reset after `resets_in`.
    fn exhausted<'a>(pot: &'a Pot, resets_in: i64) -> Ranked<'a> {
        Ranked {
            state: State::Exhausted,
            ..ready(pot, 0.0, resets_in, "nothing left")
        }
    }

    /// A pot that is down to its reserve, with a reset after `resets_in`.
    fn reserved<'a>(pot: &'a Pot, left: f64, resets_in: i64) -> Ranked<'a> {
        Ranked {
            state: State::Reserved,
            ..ready(pot, left, resets_in, "only the reserve is left")
        }
    }

    /// The `work` profile, chosen because a remote matched a rule.
    fn work() -> Resolved {
        Resolved {
            profile: "work".to_string(),
            source: Source::Remote {
                pattern: "git.example.com/*".to_string(),
                remote: "git.example.com/team/repo".to_string(),
            },
        }
    }

    /// The `private` profile, chosen because the directory matched a rule.
    fn private() -> Resolved {
        Resolved {
            profile: "private".to_string(),
            source: Source::Path {
                pattern: "~/private/*".to_string(),
            },
        }
    }

    /// A window as Claude Code reports one: a share and a reset, no amounts.
    fn window(name: &str, used: f64, resets_in: i64, length_secs: i64) -> Window {
        Window {
            name: name.to_string(),
            used,
            resets_at: Some(NOW + resets_in),
            length_secs: Some(length_secs),
            detail: None,
        }
    }

    /// A month of credits that resets after `resets_in`, with the amounts
    /// behind the share spelled out the way an adapter does.
    fn credits(used: f64, limit: f64, resets_in: i64) -> Window {
        Window {
            detail: Some(format!("{used} of {limit} credits")),
            ..window("month", used / limit, resets_in, 30 * DAY)
        }
    }

    /// The client's own count for a pot, taken a minute ago.
    fn reading(pot: &Pot, windows: Vec<Window>) -> Reading {
        Reading {
            pot: pot.id.clone(),
            observed_at: NOW - 60,
            source: "claude-statusline".to_string(),
            estimate: false,
            windows,
            note: None,
        }
    }

    /// An estimate for a pot from its session logs, taken a minute ago.
    fn estimate(pot: &Pot, windows: Vec<Window>) -> Reading {
        Reading {
            source: "kiro-sessions".to_string(),
            estimate: true,
            ..reading(pot, windows)
        }
    }

    /// Readings the way the callers hand them over: by pot id.
    fn by_pot<const N: usize>(readings: [Reading; N]) -> BTreeMap<String, Reading> {
        readings
            .into_iter()
            .map(|reading| (reading.pot.clone(), reading))
            .collect()
    }

    /// No readings at all.
    fn none() -> BTreeMap<String, Reading> {
        BTreeMap::new()
    }

    /// The cells of one row of a status table. Cells stand at least two spaces
    /// apart, and none of the fixtures holds two spaces in a row.
    fn cells(row: &str) -> Vec<&str> {
        let cells = row.split(GAP).map(str::trim);
        cells.filter(|cell| !cell.is_empty()).collect()
    }

    /// The cells of the last row of a status table.
    fn last_row(table: &str) -> Vec<&str> {
        let row = table.lines().last().unwrap();
        cells(row)
    }

    // percent

    #[test]
    fn nothing_is_zero_percent() {
        assert_eq!(percent(0.0), "0%");
    }

    #[test]
    fn a_share_below_half_a_percent_rounds_down() {
        assert_eq!(percent(0.004), "0%");
        assert_eq!(percent(0.984), "98%");
    }

    #[test]
    fn a_share_of_half_a_percent_rounds_up() {
        assert_eq!(percent(0.005), "1%");
    }

    #[test]
    fn everything_is_a_hundred_percent() {
        assert_eq!(percent(1.0), "100%");
    }

    #[test]
    fn a_share_above_one_is_a_hundred_percent() {
        assert_eq!(percent(1.7), "100%");
        assert_eq!(percent(f64::INFINITY), "100%");
    }

    #[test]
    fn a_negative_share_is_zero_percent() {
        assert_eq!(percent(-0.3), "0%");
        assert_eq!(percent(-0.0), "0%");
    }

    #[test]
    fn a_share_that_is_not_a_number_is_zero_percent() {
        assert_eq!(percent(f64::NAN), "0%");
    }

    // pot_summary

    #[test]
    fn a_pot_with_quota_says_what_is_left_and_when_it_resets() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let entry = ready(&kiro, 0.984, 3 * DAY + 2 * HOUR, "");
        assert_eq!(
            pot_summary(&entry, NOW),
            "kiro-work (98% left, resets in 3d 2h)"
        );
    }

    #[test]
    fn a_pot_at_its_reserve_says_what_is_left_and_that_it_is_the_reserve() {
        let kiro = Pot {
            reserve_percent: 5,
            ..pot("kiro-work", ClientKind::Kiro)
        };
        let entry = Ranked {
            resets_at: None,
            ..reserved(&kiro, 0.05, 0)
        };
        assert_eq!(pot_summary(&entry, NOW), "kiro-work (5% left, reserve)");
    }

    #[test]
    fn a_pot_at_its_reserve_still_says_when_it_resets() {
        let kiro = Pot {
            reserve_percent: 5,
            ..pot("kiro-work", ClientKind::Kiro)
        };
        let entry = reserved(&kiro, 0.03, 3 * DAY + 2 * HOUR);
        assert_eq!(
            pot_summary(&entry, NOW),
            "kiro-work (3% left, reserve, resets in 3d 2h)"
        );
    }

    #[test]
    fn a_metered_pot_without_quota_says_metered() {
        let claude = metered("claude-work", ClientKind::ClaudeCode);
        let entry = unknown(&claude, "");
        assert_eq!(pot_summary(&entry, NOW), "claude-work (metered)");
    }

    #[test]
    fn a_flat_pot_without_a_reading_says_nothing_known_yet() {
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let entry = unknown(&copilot, "");
        assert_eq!(pot_summary(&entry, NOW), "copilot-work (nothing known yet)");
    }

    #[test]
    fn an_exhausted_pot_says_empty_and_when_it_resets() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let entry = exhausted(&kiro, 3 * DAY + 2 * HOUR);
        assert_eq!(
            pot_summary(&entry, NOW),
            "kiro-work (empty, resets in 3d 2h)"
        );
    }

    #[test]
    fn a_reset_that_is_not_in_the_future_is_not_mentioned() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let entry = ready(&kiro, 0.5, 0, "");
        assert_eq!(pot_summary(&entry, NOW), "kiro-work (50% left)");
    }

    // status

    #[test]
    fn the_status_table_lists_the_pots_in_ranked_order_below_the_profile() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let claude = metered("claude-work", ClientKind::ClaudeCode);
        let ranked = [
            ready(&kiro, 0.98, 3 * DAY + 2 * HOUR, "would expire unused"),
            ready(&claude, 0.664, 2 * HOUR, "billed per use"),
        ];
        let expected = "\
profile: work (remote git.example.com/team/repo matches git.example.com/*)
#  pot           client       left  resets    note
1  kiro-work     kiro         98%   in 3d 2h  would expire unused
2  claude-work*  claude-code  66%   in 2h     billed per use
";
        let shown = status(Some(&work()), Some(&claude), false, &ranked, &none(), NOW);
        assert_eq!(shown, expected);
    }

    #[test]
    fn the_first_line_says_when_no_profile_is_set() {
        let shown = status(None, None, false, &[], &none(), NOW);
        let first = shown.lines().next().unwrap();
        assert_eq!(
            first,
            "profile: none set (pin one with `tokendealer profile set <name>`)"
        );
    }

    #[test]
    fn without_pots_one_line_replaces_the_table() {
        let expected = "\
profile: work (remote git.example.com/team/repo matches git.example.com/*)
no pots to show
";
        let shown = status(Some(&work()), None, false, &[], &none(), NOW);
        assert_eq!(shown, expected);
    }

    #[test]
    fn only_the_sessions_own_pot_is_marked_with_a_star() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let ranked = [unknown(&kiro, ""), unknown(&copilot, "")];
        let shown = status(None, Some(&copilot), false, &ranked, &none(), NOW);
        let starred: Vec<&str> = shown.lines().filter(|line| line.contains('*')).collect();
        assert_eq!(starred, ["2  copilot-work*  copilot  -     -"]);
    }

    #[test]
    fn the_own_pot_is_marked_with_a_star_and_a_bang_when_its_profile_does_not_fit() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let claude = private_pot("claude-private", ClientKind::ClaudeCode);
        let ranked = [unknown(&kiro, ""), unknown(&claude, "")];
        let shown = status(Some(&work()), Some(&claude), true, &ranked, &none(), NOW);
        let rows = shown.lines().skip(2);
        let marked: Vec<&str> = rows.filter(|row| row.contains('*')).collect();
        assert_eq!(marked, ["2  claude-private*!  claude-code  -     -"]);
    }

    #[test]
    fn what_is_not_known_about_a_pot_is_shown_as_a_dash() {
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let ranked = [unknown(&copilot, "no reading yet")];
        let shown = status(None, None, false, &ranked, &none(), NOW);
        let row = shown.lines().last().unwrap();
        assert_eq!(
            row,
            "1  copilot-work  copilot  -     -       no reading yet"
        );
    }

    #[test]
    fn a_reset_that_has_passed_is_shown_as_a_dash() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [ready(&kiro, 0.5, -HOUR, "")];
        let shown = status(None, None, false, &ranked, &none(), NOW);
        let row = shown.lines().last().unwrap();
        assert_eq!(row, "1  kiro-work  kiro    50%   -");
    }

    #[test]
    fn the_table_stays_aligned_when_a_pot_id_is_longer_than_the_header() {
        let long = pot("copilot-example-team-seat-2026", ClientKind::Copilot);
        let short = pot("k", ClientKind::Kiro);
        let ranked = [
            unknown(&long, "no reading yet"),
            ready(&short, 1.0, DAY, "would expire unused"),
        ];
        let shown = status(Some(&work()), None, false, &ranked, &none(), NOW);
        let expected = "\
profile: work (remote git.example.com/team/repo matches git.example.com/*)
#  pot                             client   left  resets  note
1  copilot-example-team-seat-2026  copilot  -     -       no reading yet
2  k                               kiro     100%  in 1d   would expire unused
";
        assert_eq!(shown, expected);
    }

    #[test]
    fn no_line_of_the_table_ends_in_padding() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let shown = status(None, None, false, &[unknown(&kiro, "")], &none(), NOW);
        assert!(shown.lines().all(|line| line == line.trim_end()), "{shown}");
    }

    #[test]
    fn a_control_character_in_a_remote_cannot_break_the_first_line() {
        let resolved = Resolved {
            profile: "work".to_string(),
            source: Source::Remote {
                pattern: "git.example.com/*".to_string(),
                remote: "git.example.com/a\nb\u{1b}[2J".to_string(),
            },
        };
        let shown = status(Some(&resolved), None, false, &[], &none(), NOW);
        let expected = "\
profile: work (remote git.example.com/a b [2J matches git.example.com/*)
no pots to show
";
        assert_eq!(shown, expected);
    }

    #[test]
    fn what_is_left_gets_a_tilde_when_the_reading_is_an_estimate() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [ready(&kiro, 0.98, DAY, "98% left, resets in 1d")];
        let readings = by_pot([estimate(&kiro, vec![window("month", 0.02, DAY, 30 * DAY)])]);
        let shown = status(None, None, false, &ranked, &readings, NOW);
        assert_eq!(last_row(&shown).get(3), Some(&"~98%"));
    }

    #[test]
    fn what_is_left_gets_no_tilde_when_the_client_counted_itself() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
        let readings = by_pot([reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])]);
        let shown = status(None, None, false, &ranked, &readings, NOW);
        assert_eq!(last_row(&shown).get(3), Some(&"66%"));
    }

    #[test]
    fn an_unknown_share_stays_a_dash_when_the_reading_is_an_estimate() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [unknown(&kiro, "nothing known yet")];
        let readings = by_pot([estimate(&kiro, Vec::new())]);
        let shown = status(None, None, false, &ranked, &readings, NOW);
        assert_eq!(last_row(&shown).get(3), Some(&UNKNOWN));
    }

    #[test]
    fn each_pot_is_shown_with_the_reading_filed_under_its_own_id() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let ranked = [ready(&kiro, 0.98, DAY, ""), ready(&claude, 0.66, DAY, "")];
        let readings = by_pot([
            reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)]),
            estimate(&kiro, vec![window("month", 0.02, DAY, 30 * DAY)]),
        ]);
        let shown = status(None, None, false, &ranked, &readings, NOW);
        let rows = shown.lines().skip(2);
        let left: Vec<&str> = rows.filter_map(|row| cells(row).get(3).copied()).collect();
        assert_eq!(left, ["~98%", "66%"]);
    }

    #[test]
    fn the_note_of_a_reading_follows_the_reason() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [unknown(&kiro, "nothing known yet")];
        let noted = Reading {
            note: Some("199.4 credits used this month, limit unknown".to_string()),
            ..estimate(&kiro, Vec::new())
        };
        let shown = status(None, None, false, &ranked, &by_pot([noted]), NOW);
        assert_eq!(
            last_row(&shown).last(),
            Some(&"nothing known yet; 199.4 credits used this month, limit unknown")
        );
    }

    #[test]
    fn without_a_note_the_detail_of_the_binding_window_follows_the_reason() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let month = credits(199.4, 10_000.0, 3 * DAY);
        let expected = format!("would expire unused; {}", month.detail.as_deref().unwrap());
        let ranked = [ready(
            &kiro,
            month.left(NOW),
            3 * DAY,
            "would expire unused",
        )];
        // The five-hour window has more left, so the month is the binding one.
        let windows = vec![
            Window {
                detail: Some("not the binding window".to_string()),
                ..window("5h", 0.0, HOUR, 5 * HOUR)
            },
            month,
        ];
        let readings = by_pot([estimate(&kiro, windows)]);
        let shown = status(None, None, false, &ranked, &readings, NOW);
        assert_eq!(last_row(&shown).last(), Some(&expected.as_str()));
    }

    #[test]
    fn the_note_of_a_reading_is_shown_instead_of_the_detail_of_a_window() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [ready(&kiro, 0.98, DAY, "would expire unused")];
        let noted = Reading {
            note: Some("overage is switched on".to_string()),
            ..estimate(&kiro, vec![credits(199.4, 10_000.0, DAY)])
        };
        let shown = status(None, None, false, &ranked, &by_pot([noted]), NOW);
        assert_eq!(
            last_row(&shown).last(),
            Some(&"would expire unused; overage is switched on")
        );
    }

    #[test]
    fn a_reading_without_note_and_detail_adds_nothing_to_the_reason() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
        let readings = by_pot([reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])]);
        let shown = status(None, None, false, &ranked, &readings, NOW);
        assert_eq!(last_row(&shown).last(), Some(&"66% left, resets in 1d"));
    }

    #[test]
    fn a_reading_older_than_an_hour_says_how_old_it_is() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
        let age = 3 * DAY + 2 * HOUR;
        let old = Reading {
            observed_at: NOW - age,
            ..reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])
        };
        let shown = status(None, None, false, &ranked, &by_pot([old]), NOW);
        let expected = format!(
            "66% left, resets in 1d; as of {} ago",
            time::human_duration(age)
        );
        assert_eq!(expected, "66% left, resets in 1d; as of 3d 2h ago");
        assert_eq!(last_row(&shown).last(), Some(&expected.as_str()));
    }

    #[test]
    fn a_reading_of_exactly_an_hour_ago_does_not_say_its_age() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
        let recent = Reading {
            observed_at: NOW - HOUR,
            ..reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])
        };
        let shown = status(None, None, false, &ranked, &by_pot([recent]), NOW);
        assert_eq!(last_row(&shown).last(), Some(&"66% left, resets in 1d"));
    }

    #[test]
    fn a_reading_one_second_older_than_an_hour_says_its_age() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
        let old = Reading {
            observed_at: NOW - HOUR - 1,
            ..reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])
        };
        let shown = status(None, None, false, &ranked, &by_pot([old]), NOW);
        assert_eq!(
            last_row(&shown).last(),
            Some(&"66% left, resets in 1d; as of 1h ago")
        );
    }

    #[test]
    fn the_age_of_a_reading_comes_after_what_the_reading_says() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [unknown(&kiro, "nothing known yet")];
        let old = Reading {
            observed_at: NOW - 2 * HOUR,
            note: Some("limit unknown".to_string()),
            ..estimate(&kiro, Vec::new())
        };
        let shown = status(None, None, false, &ranked, &by_pot([old]), NOW);
        assert_eq!(
            last_row(&shown).last(),
            Some(&"nothing known yet; limit unknown; as of 2h ago")
        );
    }

    #[test]
    fn a_control_character_in_the_note_of_a_reading_cannot_break_the_table() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [unknown(&kiro, "nothing known yet")];
        let noted = Reading {
            note: Some("limit\nunknown\u{1b}[2J".to_string()),
            ..estimate(&kiro, Vec::new())
        };
        let shown = status(None, None, false, &ranked, &by_pot([noted]), NOW);
        assert_eq!(shown.lines().count(), 3, "{shown:?}");
        assert_eq!(
            last_row(&shown).last(),
            Some(&"nothing known yet; limit unknown [2J")
        );
    }

    // status_json

    #[test]
    fn the_json_status_holds_the_profile_the_own_pot_and_every_pot_in_order() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let claude = metered("claude-work", ClientKind::ClaudeCode);
        let reset = NOW + DAY;
        let month = credits(2_500.0, 10_000.0, DAY);
        let ranked = [
            ready(&kiro, month.left(NOW), DAY, "would expire unused"),
            unknown(&claude, "billed per use"),
        ];
        let readings = by_pot([estimate(&kiro, vec![month.clone()])]);
        let expected = json!({
            "profile": {
                "name": "work",
                "because": "remote git.example.com/team/repo matches git.example.com/*",
            },
            "own_pot": "claude-work",
            "mismatch": false,
            "pots": [
                {
                    "id": "kiro-work",
                    "label": null,
                    "client": "kiro",
                    "state": "ready",
                    "cost": "flat",
                    "left": 0.75,
                    "pressure": 1.5,
                    "resets_at": reset,
                    "reason": "would expire unused",
                    "observed_at": NOW - 60,
                    "estimate": true,
                    "source": "kiro-sessions",
                    "note": null,
                    "windows": [{ "name": "month", "used": month.used, "resets_at": reset }],
                },
                {
                    "id": "claude-work",
                    "label": null,
                    "client": "claude-code",
                    "state": "unknown",
                    "cost": "metered",
                    "left": null,
                    "pressure": null,
                    "resets_at": null,
                    "reason": "billed per use",
                    "observed_at": null,
                    "estimate": null,
                    "source": null,
                    "note": null,
                    "windows": [],
                },
            ],
        });
        let value = status_json(Some(&work()), Some(&claude), false, &ranked, &readings);
        assert_eq!(value, expected);
    }

    #[test]
    fn a_mismatch_is_stated_at_the_top_of_the_json_status() {
        let claude = private_pot("claude-private", ClientKind::ClaudeCode);
        let ranked = [unknown(&claude, "")];
        let value = status_json(Some(&work()), Some(&claude), true, &ranked, &none());
        assert_eq!(value["mismatch"], Value::Bool(true));
    }

    #[test]
    fn unknown_numbers_are_null_in_json() {
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let value = status_json(None, None, false, &[unknown(&copilot, "")], &none());
        for key in ["left", "pressure", "resets_at"] {
            assert_eq!(value["pots"][0].get(key), Some(&Value::Null), "{key}");
        }
    }

    #[test]
    fn a_pot_without_a_reading_has_null_for_what_a_reading_would_say() {
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let value = status_json(None, None, false, &[unknown(&copilot, "")], &none());
        for key in ["observed_at", "estimate", "source", "note"] {
            assert_eq!(value["pots"][0].get(key), Some(&Value::Null), "{key}");
        }
    }

    #[test]
    fn the_label_of_a_pot_is_part_of_the_json_status() {
        let labelled = Pot {
            label: Some("Kiro (Example team)".to_string()),
            ..pot("kiro-work", ClientKind::Kiro)
        };
        let value = status_json(None, None, false, &[unknown(&labelled, "")], &none());
        assert_eq!(
            value["pots"][0].get("label"),
            Some(&json!("Kiro (Example team)"))
        );
    }

    #[test]
    fn a_pot_without_a_label_has_null_for_it_in_json() {
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let value = status_json(None, None, false, &[unknown(&copilot, "")], &none());
        assert_eq!(value["pots"][0].get("label"), Some(&Value::Null));
    }

    #[test]
    fn a_line_separator_is_made_a_space_like_a_control_character() {
        assert_eq!(printable("a\u{2028}b\u{2029}c\nd\u{1b}e"), "a b c d e");
    }

    #[test]
    fn a_pot_without_a_reading_has_an_empty_list_of_windows() {
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let value = status_json(None, None, false, &[unknown(&copilot, "")], &none());
        assert_eq!(value["pots"][0].get("windows"), Some(&json!([])));
    }

    #[test]
    fn the_note_of_a_reading_is_part_of_the_json_status() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let noted = Reading {
            note: Some("199.4 credits used this month, limit unknown".to_string()),
            ..estimate(&kiro, Vec::new())
        };
        let ranked = [unknown(&kiro, "")];
        let value = status_json(None, None, false, &ranked, &by_pot([noted]));
        assert_eq!(
            value["pots"][0]["note"],
            "199.4 credits used this month, limit unknown"
        );
    }

    #[test]
    fn every_window_of_a_reading_is_listed_with_name_use_and_reset() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let ranked = [ready(&claude, 0.39, 3 * DAY, "")];
        let windows = vec![
            window("5h", 0.34, 2 * HOUR, 5 * HOUR),
            Window {
                resets_at: None,
                ..window("7d", 0.61, 0, 7 * DAY)
            },
        ];
        let readings = by_pot([reading(&claude, windows)]);
        let value = status_json(None, None, false, &ranked, &readings);
        let expected = json!([
            { "name": "5h", "used": 0.34, "resets_at": NOW + 2 * HOUR },
            { "name": "7d", "used": 0.61, "resets_at": null },
        ]);
        assert_eq!(value["pots"][0]["windows"], expected);
    }

    #[test]
    fn a_number_that_json_cannot_hold_is_null() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let entry = Ranked {
            pressure: Some(f64::NAN),
            ..ready(&kiro, 0.5, DAY, "")
        };
        let value = status_json(None, None, false, &[entry], &none());
        assert_eq!(value["pots"][0]["pressure"], Value::Null);
    }

    #[test]
    fn no_profile_and_no_own_pot_are_null_in_json() {
        let expected = json!({
            "profile": null,
            "own_pot": null,
            "mismatch": false,
            "pots": [],
        });
        assert_eq!(status_json(None, None, false, &[], &none()), expected);
    }

    #[test]
    fn the_keys_of_the_json_status_come_in_the_documented_order() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [unknown(&kiro, "")];
        let readings = by_pot([estimate(&kiro, vec![window("month", 0.5, DAY, 30 * DAY)])]);
        let text = status_json(None, None, false, &ranked, &readings).to_string();
        let expected = format!(
            concat!(
                r#"{{"profile":null,"own_pot":null,"mismatch":false,"pots":[{{"id":"kiro-work","#,
                r#""label":null,"#,
                r#""client":"kiro","state":"unknown","cost":"flat","left":null,"pressure":null,"#,
                r#""resets_at":null,"reason":"","observed_at":{observed},"estimate":true,"#,
                r#""source":"kiro-sessions","note":null,"#,
                r#""windows":[{{"name":"month","used":0.5,"resets_at":{reset}}}]}}]}}"#,
            ),
            observed = NOW - 60,
            reset = NOW + DAY,
        );
        assert_eq!(text, expected);
    }

    #[test]
    fn every_state_has_its_own_name_in_json() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let states = [
            State::Ready,
            State::Unknown,
            State::Reserved,
            State::Exhausted,
        ];
        let ranked = states.map(|state| Ranked {
            state,
            ..unknown(&kiro, "")
        });
        let value = status_json(None, None, false, &ranked, &none());
        let names: Vec<&Value> = (0..states.len())
            .map(|at| &value["pots"][at]["state"])
            .collect();
        assert_eq!(names, ["ready", "unknown", "reserved", "exhausted"]);
    }

    // statusline

    #[test]
    fn the_status_line_reads_what_is_left_from_the_windows_of_the_reading() {
        let claude = private_pot("claude-private", ClientKind::ClaudeCode);
        let kiro = private_pot("kiro-private", ClientKind::Kiro);
        let windows = vec![
            window("5h", 0.34, 2 * HOUR, 5 * HOUR),
            window("7d", 0.61, 3 * DAY, 7 * DAY),
        ];
        let readings = by_pot([reading(&claude, windows)]);
        let ranked = [ready(&kiro, 0.98, DAY, ""), ready(&claude, 0.39, DAY, "")];
        let line = statusline(
            Some(&private()),
            Some(&claude),
            false,
            &ranked,
            &readings,
            NOW,
        );
        assert_eq!(
            line,
            "private | claude-private 5h 66% 7d 39% left | next kiro-private 98%"
        );
    }

    #[test]
    fn the_status_line_shows_the_windows_of_the_own_pot_and_of_no_other() {
        let claude = private_pot("claude-private", ClientKind::ClaudeCode);
        let kiro = private_pot("kiro-private", ClientKind::Kiro);
        let readings = by_pot([
            reading(&claude, vec![window("5h", 0.34, 2 * HOUR, 5 * HOUR)]),
            estimate(&kiro, vec![window("month", 0.02, DAY, 30 * DAY)]),
        ]);
        let line = statusline(Some(&private()), Some(&kiro), false, &[], &readings, NOW);
        assert_eq!(line, "private | kiro-private month 98% left");
    }

    #[test]
    fn the_status_line_with_everything_known_has_three_parts() {
        let claude = private_pot("claude-private", ClientKind::ClaudeCode);
        let kiro = private_pot("kiro-private", ClientKind::Kiro);
        let shares = [("5h", 0.66), ("7d", 0.39)];
        let ranked = [ready(&kiro, 0.98, DAY, ""), ready(&claude, 0.39, DAY, "")];
        let line = compose(Some(&private()), Some(&claude), &shares, false, &ranked);
        assert_eq!(
            line,
            "private | claude-private 5h 66% 7d 39% left | next kiro-private 98%"
        );
    }

    #[test]
    fn a_mismatch_starts_the_status_line_with_a_warning_that_names_profile_and_pot() {
        let claude = private_pot("claude-private", ClientKind::ClaudeCode);
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let shares = [("5h", 0.66)];
        let ranked = [ready(&kiro, 0.98, DAY, "")];
        let line = compose(Some(&work()), Some(&claude), &shares, true, &ranked);
        assert_eq!(
            line,
            "!! work on claude-private | claude-private 5h 66% left | next kiro-work 98%"
        );
    }

    #[test]
    fn a_mismatch_without_a_known_pot_warns_of_an_unknown_account() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [ready(&kiro, 0.98, DAY, "")];
        let line = statusline(Some(&work()), None, true, &ranked, &none(), NOW);
        assert_eq!(line, "!! work on an unknown account | next kiro-work 98%");
    }

    #[test]
    fn the_status_line_names_the_second_usable_pot_too_and_no_third() {
        let claude = private_pot("claude-private", ClientKind::ClaudeCode);
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let bedrock = metered("claude-bedrock", ClientKind::ClaudeCode);
        let mut unknown = ready(&copilot, 0.5, DAY, "");
        unknown.left = None;
        let ranked = [
            ready(&kiro, 0.98, DAY, ""),
            ready(&claude, 0.66, DAY, ""),
            unknown,
            ready(&bedrock, 0.9, DAY, ""),
        ];
        let line = compose(Some(&work()), Some(&claude), &[], true, &ranked);
        assert_eq!(
            line,
            "!! work on claude-private | next kiro-work 98%, copilot-work"
        );
    }

    #[test]
    fn the_second_pot_goes_before_the_line_is_cut() {
        let claude = private_pot("claude-private", ClientKind::ClaudeCode);
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let copilot = pot("copilot-work-long", ClientKind::Copilot);
        let shares = [("5h", 0.66)];
        let ranked = [ready(&kiro, 0.98, DAY, ""), ready(&copilot, 0.5, DAY, "")];
        let line = compose(Some(&work()), Some(&claude), &shares, true, &ranked);
        assert_eq!(
            line,
            "!! work on claude-private | claude-private 5h 66% left | next kiro-work 98%"
        );
    }

    #[test]
    fn the_own_pot_is_shown_with_its_windows_even_when_it_is_the_best() {
        let claude = private_pot("claude-private", ClientKind::ClaudeCode);
        let shares = [("5h", 0.66)];
        let ranked = [ready(&claude, 0.66, DAY, "")];
        let line = compose(Some(&private()), Some(&claude), &shares, false, &ranked);
        assert_eq!(line, "private | claude-private 5h 66% left");
    }

    #[test]
    fn the_status_line_shows_a_question_mark_when_no_profile_is_set() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [ready(&kiro, 0.98, DAY, "")];
        assert_eq!(
            statusline(None, None, false, &ranked, &none(), NOW),
            "? | next kiro-work 98%"
        );
    }

    #[test]
    fn the_status_line_leaves_the_own_pot_out_without_a_reading() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [ready(&kiro, 0.98, DAY, ""), unknown(&claude, "")];
        let line = statusline(Some(&work()), Some(&claude), false, &ranked, &none(), NOW);
        assert_eq!(line, "work | next kiro-work 98%");
    }

    #[test]
    fn the_status_line_leaves_the_own_pot_out_when_its_reading_has_no_windows() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let readings = by_pot([reading(&claude, Vec::new())]);
        let line = statusline(Some(&work()), Some(&claude), false, &[], &readings, NOW);
        assert_eq!(line, "work");
    }

    #[test]
    fn the_status_line_names_no_next_pot_when_the_best_is_the_sessions_own() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [ready(&claude, 0.66, DAY, ""), ready(&kiro, 0.98, DAY, "")];
        let line = statusline(Some(&work()), Some(&claude), false, &ranked, &none(), NOW);
        assert_eq!(line, "work");
    }

    #[test]
    fn the_status_line_names_no_next_pot_when_none_is_usable() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let ranked = [exhausted(&kiro, DAY)];
        let line = statusline(Some(&work()), None, false, &ranked, &none(), NOW);
        assert_eq!(line, "work");
    }

    #[test]
    fn the_next_pot_is_the_first_usable_one_not_the_first_one() {
        let kiro = pot("kiro-work", ClientKind::Kiro);
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let ranked = [exhausted(&kiro, DAY), ready(&copilot, 0.5, DAY, "")];
        let line = statusline(Some(&work()), None, false, &ranked, &none(), NOW);
        assert_eq!(line, "work | next copilot-work 50%");
    }

    #[test]
    fn a_next_pot_of_unknown_quota_is_named_without_a_percentage() {
        let copilot = pot("copilot-work", ClientKind::Copilot);
        let ranked = [unknown(&copilot, "")];
        let line = statusline(Some(&work()), None, false, &ranked, &none(), NOW);
        assert_eq!(line, "work | next copilot-work");
    }

    #[test]
    fn a_status_line_at_the_width_limit_is_kept_whole() {
        let text = "x".repeat(STATUSLINE_WIDTH);
        assert_eq!(one_line(&text), text);
    }

    #[test]
    fn a_status_line_above_the_width_limit_is_cut_and_says_so() {
        let text = "x".repeat(STATUSLINE_WIDTH + 1);
        let expected = format!("{}…", "x".repeat(STATUSLINE_WIDTH - 1));
        assert_eq!(one_line(&text), expected);
    }

    #[test]
    fn window_names_from_a_client_cannot_make_the_status_line_wider_than_the_limit() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let shares = [("a-window-name-from-a-client", 0.5); 4];
        let line = compose(Some(&work()), Some(&claude), &shares, false, &[]);
        let expected =
            "work | claude-work a-window-name-from-a-client 50% a-window-name-from-a-client …";
        assert_eq!(expected.chars().count(), STATUSLINE_WIDTH);
        assert_eq!(line, expected);
    }

    #[test]
    fn a_window_name_from_a_client_cannot_break_the_status_line() {
        let claude = pot("claude-work", ClientKind::ClaudeCode);
        let shares = [("5h\n\u{1b}[2J", 0.66)];
        let line = compose(Some(&work()), Some(&claude), &shares, false, &[]);
        assert_eq!(line, "work | claude-work 5h  [2J 66% left");
    }
}
