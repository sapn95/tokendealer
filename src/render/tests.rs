use super::*;
use crate::clients::ClientKind;
use crate::profile::Source;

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
        budget: None,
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

/// No pot spends anything.
fn no_spending() -> BTreeMap<String, Spend> {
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

mod json;
mod statusline;
mod table;
mod text;
