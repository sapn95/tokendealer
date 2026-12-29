use super::estimate::*;
use super::ledger::*;
use super::limits::*;
use super::*;
use crate::clients::{Model, Tally};
use crate::config::{Budget, Config, Pot, Unit};
use crate::time::{self, Unix};

mod alive;
mod estimate;
mod guard;
mod ledger;
mod limits;
mod spend;

/// Tuesday, 2026-12-01, 12:00 UTC. The month has 23 working days from here.
const NOW: Unix = 1_796_126_400;

/// A pot of 1000 credits.
const COPILOT: &str = r#"
[[pot]]
id = "copilot-work"
client = "copilot"
profiles = ["work"]
limit = { amount = 1000 }
require = [{ file = "~/.copilot/config.json", contains = "example-user" }]
"#;

/// The first pot of a configuration with these pots.
fn pot(pots: &str) -> Pot {
    let text = format!("version = 1\n[[profile]]\nname = \"work\"\n{pots}");
    Config::parse(&text).unwrap().pots.remove(0)
}

/// A run on `model` that is under way and expected to use ten.
fn active(id: &str, model: &str) -> Run {
    Run {
        id: id.to_string(),
        started: NOW - 60,
        model: Some(model.to_string()),
        expensive: false,
        estimate: 10.0,
        cap: 50.0,
        ended: None,
        used: None,
        session: None,
    }
}

/// A run on `model` that ended `ago` seconds before [`NOW`] and used `used`.
fn done(model: &str, ago: i64, used: f64) -> Run {
    Run {
        ended: Some(NOW - ago),
        used: Some(used),
        ..active("done", model)
    }
}

/// A ledger of these runs.
fn ledger(runs: impl IntoIterator<Item = Run>) -> Ledger {
    Ledger {
        runs: runs.into_iter().collect(),
    }
}

/// Counts of a client that has used `used` in the month, `today` of it today.
fn tally(used: f64, today: f64) -> Tally {
    Tally {
        used,
        today,
        limit: Some(1000.0),
        start: time::month_start(NOW),
        reset: time::next_month_start(NOW),
        runs_missing_from: None,
    }
}

#[test]
fn an_amount_has_one_decimal_or_none() {
    assert_eq!(amount(12.0), "12");
    assert_eq!(amount(12.34), "12.3");
    assert_eq!(amount(0.04), "0");
}
