//! The status line of Claude Code: where its usage comes from.

use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::config::Pot;
use crate::quota::{Reading, Window};
use crate::render::percent;
use crate::time::Unix;

/// The source name of readings taken from the status line.
pub const SOURCE: &str = "claude-statusline";

/// A member of `rate_limits` that becomes a window.
struct WindowSpec {
    /// The member's name in the status line JSON.
    member: &'static str,
    /// The name of the window.
    name: &'static str,
    /// The length of the window in seconds.
    length_secs: i64,
}

/// The members of `rate_limits` that become windows, in the order the
/// windows are given.
const WINDOWS: [WindowSpec; 2] = [
    WindowSpec {
        member: "five_hour",
        name: "5h",
        length_secs: 5 * 3_600,
    },
    WindowSpec {
        member: "seven_day",
        name: "7d",
        length_secs: 7 * 86_400,
    },
];

/// The most extras kept from one status line. The client sends a handful; the
/// limit keeps a made-up payload from filling a state file.
const MAX_EXTRAS: usize = 8;

/// The longest member name kept as an extra, in characters.
const MAX_EXTRA_NAME_CHARS: usize = 40;

/// What the status line JSON says that tokendealer uses.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusInput {
    /// The session the status line belongs to.
    pub session_id: Option<String>,
    /// The session's directory: `workspace.current_dir`, else `cwd`.
    pub cwd: Option<PathBuf>,
    /// The windows of the subscription as a whole: `5h`, then `7d`.
    pub windows: Vec<Window>,
    /// Every other member of `rate_limits` that reports a share: its name as
    /// the client wrote it and the share used, sorted by name. These count
    /// one model or one kind of use, so they are remarks and never windows.
    pub extras: Vec<(String, f64)>,
}

/// Read the status line JSON. Anything that is not a JSON object gives an
/// input with nothing in it, and a member of an unexpected shape is skipped:
/// this never fails.
///
/// Of `rate_limits`, `five_hour` becomes the window `5h`, 18000 seconds long,
/// and `seven_day` the window `7d`, 604800 seconds long, each when it is an
/// object with a numeric `used_percentage`. `used` is the percentage divided
/// by 100, and `resets_at` is taken when it is a number.
///
/// Every other member that is an object with a numeric `used_percentage` goes
/// into `extras` with its name and its share, sorted by name. A window of one
/// model at 100% must not make the whole pot look empty while the general
/// week still has room. The name is text from outside, so a name that is
/// empty or longer than 40 characters is skipped, and at most 8 are kept.
///
/// A session id and a directory count only when they are text that is not
/// empty.
pub fn parse_statusline(payload: &str) -> StatusInput {
    let root: Value = serde_json::from_str(payload).unwrap_or(Value::Null);
    let limits = root.get("rate_limits").and_then(Value::as_object);
    let workspace_dir = text(root.pointer("/workspace/current_dir"));
    StatusInput {
        session_id: text(root.get("session_id")),
        cwd: workspace_dir
            .or_else(|| text(root.get("cwd")))
            .map(PathBuf::from),
        windows: limits.map(windows).unwrap_or_default(),
        extras: limits.map(extras).unwrap_or_default(),
    }
}

/// A member of the status line JSON as text, when it is text and not empty.
/// An empty id or directory names nothing, so it counts as absent.
fn text(member: Option<&Value>) -> Option<String> {
    let text = member?.as_str()?;
    (!text.is_empty()).then(|| text.to_string())
}

/// The windows of the subscription as a whole, in the order of [`WINDOWS`]
/// whatever order the client wrote them in.
fn windows(limits: &Map<String, Value>) -> Vec<Window> {
    let window = |spec: &WindowSpec| {
        let limit = limits.get(spec.member)?;
        Some(Window {
            name: spec.name.to_string(),
            used: used_share(limit)?,
            resets_at: limit.get("resets_at").and_then(unix_seconds),
            length_secs: Some(spec.length_secs),
            detail: None,
        })
    };
    WINDOWS.iter().filter_map(window).collect()
}

/// The members of `rate_limits` that report a share and are not one of the
/// [`WINDOWS`], by name. See [`parse_statusline`] for why they are kept apart
/// and why they are bounded.
fn extras(limits: &Map<String, Value>) -> Vec<(String, f64)> {
    let mut extras: Vec<(String, f64)> = limits
        .iter()
        .filter(|(name, _)| is_extra_name(name))
        .filter_map(|(name, limit)| Some((name.clone(), used_share(limit)?)))
        .collect();
    extras.sort_by(|a, b| a.0.cmp(&b.0));
    extras.truncate(MAX_EXTRAS);
    extras
}

/// Whether a member of `rate_limits` may be kept as an extra: it is not one
/// of the [`WINDOWS`], and its name is short enough to be shown to a person.
fn is_extra_name(name: &str) -> bool {
    let is_window = WINDOWS.iter().any(|spec| spec.member == name);
    !is_window && (1..=MAX_EXTRA_NAME_CHARS).contains(&name.chars().count())
}

/// The share one member of `rate_limits` reports as used: its
/// `used_percentage` divided by 100. `None` when the member is not an object
/// or the percentage is not a number.
fn used_share(limit: &Value) -> Option<f64> {
    let percentage = limit.get("used_percentage")?.as_f64()?;
    Some(percentage / 100.0)
}

/// A JSON number as a time in Unix seconds; `None` for anything else.
fn unix_seconds(value: &Value) -> Option<Unix> {
    if let Some(whole) = value.as_i64() {
        return Some(whole);
    }
    // A time with a fraction is cut to its second. The comparison keeps out
    // what an i64 cannot hold; the conversion would pin that to its limit.
    let seconds = value.as_f64()?;
    (seconds.abs() < i64::MAX as f64).then_some(seconds as i64)
}

/// The reading that follows from a status line, or `None` when it shows no
/// window. The caller must then keep the reading it has: the JSON carries no
/// limits before the first answer of a session.
///
/// The reading is the client's own count, so it is no estimate and its source
/// is [`SOURCE`]. The windows are the parsed ones, without a `detail`, and
/// without a reset time that lies further ahead of `now` than twice the
/// length of its window, which cannot be the reset of that window. The
/// extras go into the `note`, as `seven_day_opus 100% used`, several joined
/// with `, `: a person sees them, and the ranking does not.
pub fn reading(pot: &Pot, input: &StatusInput, now: Unix) -> Option<Reading> {
    if input.windows.is_empty() {
        return None;
    }
    let as_read = |window: &Window| Window {
        detail: None,
        resets_at: window
            .resets_at
            .filter(|reset| can_be_the_reset(*reset, window.length_secs, now)),
        ..window.clone()
    };
    Some(Reading {
        pot: pot.id.clone(),
        observed_at: now,
        source: SOURCE.to_string(),
        estimate: false,
        windows: input.windows.iter().map(as_read).collect(),
        note: extras_note(&input.extras),
    })
}

/// Whether `reset` can be the time a window of `length_secs` starts afresh,
/// seen at `now`: it lies no further ahead than twice the length of the
/// window. A window ends within its own length; the second length is room
/// for a clock that is off.
///
/// A time beyond that is not a reset of this window, whatever it is: a time
/// in milliseconds is one such. Kept, it would stand in the store as the
/// latest reset there is, every reading after it would look like one of a
/// window that has ended ([`Reading::kept_against`]), and the window would
/// never change again. So the window is read without a reset instead.
fn can_be_the_reset(reset: Unix, length_secs: Option<i64>, now: Unix) -> bool {
    length_secs.is_none_or(|length| reset.saturating_sub(now) <= length.saturating_mul(2))
}

/// The extras of a status line in words, or `None` when there are none.
fn extras_note(extras: &[(String, f64)]) -> Option<String> {
    let parts: Vec<String> = extras
        .iter()
        .map(|(name, used)| format!("{name} {} used", percent(*used)))
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}
