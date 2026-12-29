//! Text for people: the status table and the status line.
//!
//! Plain text without colour or cursor control, so the output is the same in
//! a terminal, in a pipe and inside another program's status line.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::budget::{Spend, unit_name};
use crate::config::{Cost, Pot};
use crate::profile::Resolved;
use crate::quota::{Reading, Window};
use crate::rank::{self, Ranked, State};
use crate::time::{self, Unix};

/// The column titles of the status table.
const HEADER: [&str; COLUMNS] = ["#", "pot", "client", "left", "resets", "note"];

/// How many columns the status table has.
const COLUMNS: usize = 6;

/// The cells of one row of the status table, in the order of [`HEADER`].
type Row = [String; COLUMNS];

/// What a table cell shows when its value is not known.
const UNKNOWN: &str = "-";

/// The space between two columns of the status table.
const GAP: &str = "  ";

/// The longest status line, in characters.
const STATUSLINE_WIDTH: usize = 80;

/// How many pots the last part of the status line names at most.
const NEXT_SHOWN: usize = 2;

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
///   reading taken more than an hour before `now`; then what the pot spends,
///   as [`Spend::in_words`] puts it. The parts are joined with `; `.
///
/// The reading of a pot is looked up in `readings` by pot id, and what it
/// spends in `spending`.
pub fn status(
    profile: Option<&Resolved>,
    own: Option<&Pot>,
    mismatch: bool,
    ranked: &[Ranked],
    readings: &BTreeMap<String, Reading>,
    spending: &BTreeMap<String, Spend>,
    now: Unix,
) -> String {
    let mut lines = vec![profile_line(profile)];
    if ranked.is_empty() {
        lines.push("no pots to show".to_string());
    } else {
        let rows = ranked.iter().zip(1..).map(|(entry, position)| {
            let mark = own_mark(entry, own, mismatch);
            let known = (readings.get(&entry.pot.id), spending.get(&entry.pot.id));
            row(position, entry, mark, known, now)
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

/// What is known of a pot besides its rank: its reading and its spending.
type Known<'a> = (Option<&'a Reading>, Option<&'a Spend>);

/// The cells of one pot's row. `mark` is what [`own_mark`] gave for the pot.
fn row(position: usize, entry: &Ranked, mark: &str, known: Known, now: Unix) -> Row {
    let resets = until_reset(entry.resets_at, now).map(|span| format!("in {span}"));
    [
        position.to_string(),
        format!("{}{mark}", entry.pot.id),
        entry.pot.client.to_string(),
        left_cell(entry, known.0),
        resets.unwrap_or_else(|| UNKNOWN.to_string()),
        note_cell(entry, known, now),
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
/// in words, how old the reading is when that matters, and how fast the pot is
/// being used up. What a reading says
/// was written by a client, so the cell is made [`printable`].
fn note_cell(entry: &Ranked, (reading, spend): Known, now: Unix) -> String {
    let parts = [
        Some(entry.reason.clone()),
        reading.and_then(|reading| in_words(reading, now)),
        reading.and_then(|reading| age(reading, now)),
        spend.map(Spend::in_words),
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
fn table(rows: Vec<Row>) -> Vec<String> {
    let mut all = vec![HEADER.map(str::to_string)];
    all.extend(rows);
    let mut widths = [0; COLUMNS];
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
/// are null and `windows` is empty. `spend` is what the pot spends, looked up
/// in `spending`: an object with `unit`, `today`, `day_limit`, `last_hour`,
/// `per_day`, `running` and `warning` (50, 80 or null), or null for a pot
/// that counts no amounts.
pub fn status_json(
    profile: Option<&Resolved>,
    own: Option<&Pot>,
    mismatch: bool,
    ranked: &[Ranked],
    readings: &BTreeMap<String, Reading>,
    spending: &BTreeMap<String, Spend>,
) -> Value {
    let profile = profile.map(|resolved| {
        json!({
            "name": resolved.profile,
            "because": resolved.because(),
        })
    });
    let pots = ranked.iter().map(|entry| {
        let id = &entry.pot.id;
        pot_json(entry, (readings.get(id), spending.get(id)))
    });
    json!({
        "profile": profile,
        "own_pot": own.map(|pot| pot.id.as_str()),
        "mismatch": mismatch,
        "pots": pots.collect::<Vec<Value>>(),
    })
}

/// One pot of [`status_json`]. Shares are the plain numbers between 0 and 1,
/// not percentages, so a program can do its own arithmetic.
fn pot_json(entry: &Ranked, (reading, spend): Known) -> Value {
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
        "spend": spend.map(spend_json),
    })
}

/// What a pot spends in [`status_json`].
fn spend_json(spend: &Spend) -> Value {
    json!({
        "unit": unit_name(spend.unit),
        "today": spend.today,
        "day_limit": spend.day_limit,
        "last_hour": spend.last_hour,
        "per_day": spend.per_day,
        "running": spend.running,
        "warning": spend.warning,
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
/// up to `count` usable pots follow it in that order, the session's own pot
/// left out. A pot without a known share is named alone.
///
/// `None` when no pot is usable, and when the best one is the session's own,
/// because then there is nowhere better to go. Where `run` would send a task
/// is another question; see [`crate::exec::handover_pot`].
fn next_part(own: Option<&Pot>, ranked: &[Ranked], count: usize) -> Option<String> {
    let best = rank::best(ranked).filter(|best| !is_own(best, own))?;
    let named: Vec<String> = ranked
        .iter()
        .filter(|entry| entry.state.usable() && !is_own(entry, own))
        .take(count)
        .map(|entry| match entry.left {
            Some(left) => format!("{} {}", entry.pot.id, percent(left)),
            None => entry.pot.id.clone(),
        })
        .collect();
    debug_assert!(
        named
            .first()
            .is_some_and(|first| first.starts_with(&best.pot.id))
    );
    Some(format!("next {}", named.join(", ")))
}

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
/// control and invisible formatting character replaced by a space, so that
/// text from a repository, a client or the system can neither start a line of
/// its own, nor steer a terminal, nor show other text than it holds. See
/// [`hides_or_steers`] for what counts. This is the one statement of the
/// rule: every line a hook, a table, `doctor` or an error message writes goes
/// through here.
pub(crate) fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if hides_or_steers(c) { ' ' } else { c })
        .collect()
}

/// Whether `c` is a control character, a line separator, a bidirectional
/// control or an invisible formatting character: zero-width characters, the
/// soft hyphen, invisible operators, interlinear annotation marks, the tag
/// characters and fillers that draw nothing.
fn hides_or_steers(c: char) -> bool {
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
}

#[cfg(test)]
mod tests;
