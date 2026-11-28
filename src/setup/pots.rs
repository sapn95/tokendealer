//! The questions about pots: one for each directory a client was found in.

use std::path::Path;

use super::answers::PotAnswer;
use super::ask::{Ask, Choice, choose, confirm, text};
use super::discover::{ClientFinding, Discovery, HomeFinding, tilde};
use super::flow::{all_of, ask_profiles_of, valid_name};
use super::render;
use crate::clients::ClientKind;
use crate::config::{Cost, Limit, Require, Unit};
use crate::dealer::ClientLookup;
use crate::render::printable;

/// The longest pot id.
const MAX_ID_CHARS: usize = 32;

/// Ask about every directory of every client found. A pot that the
/// configuration loader refuses next to the profiles, which the person
/// cannot know in advance, is left out with the loader's reason.
pub(super) fn ask_pots(
    ask: &mut dyn Ask,
    clients: ClientLookup,
    found: &Discovery,
    profiles: &[String],
    home: &Path,
) -> Vec<PotAnswer> {
    let mut pots: Vec<PotAnswer> = Vec::new();
    for client in &found.clients {
        for finding in &client.homes {
            let shown = printable(&tilde(&finding.dir, home));
            ask.menu("");
            let question = format!("Set up a pot for {} in {shown}?", client.kind);
            if !confirm(ask, &question, client.program.is_some()) {
                continue;
            }
            let used: Vec<String> = pots.iter().map(|pot| pot.id.clone()).collect();
            let pot = ask_pot(ask, clients, (client, finding), profiles, (&used, home));
            match render::check_pot(profiles, &pot) {
                Ok(()) => pots.push(pot),
                Err(error) => ask.say(&format!(
                    "Left out the pot {} in {shown}: {error}\nSign in with the client, or fix the \
                     cause, and run setup again to add it.",
                    pot.id
                )),
            }
        }
    }
    pots
}

/// Ask what there is to know about one pot.
fn ask_pot(
    ask: &mut dyn Ask,
    clients: ClientLookup,
    (client, finding): (&ClientFinding, &HomeFinding),
    profiles: &[String],
    (used, home): (&[String], &Path),
) -> PotAnswer {
    let adapter = clients(client.kind);
    let suffix = suffix_of(&finding.dir, finding.is_default);
    let id = text(
        ask,
        "Name of this pot",
        &default_id(client.kind, &suffix, used),
        |answer| {
            if !valid_name(answer) {
                return Err("Use a-z, 0-9 and -, up to 32 characters.".to_string());
            }
            match used.iter().any(|id| id == answer) {
                true => Err("Another pot has that name.".to_string()),
                false => Ok(()),
            }
        },
    );
    let allowed = match profiles {
        [only] => vec![only.clone()],
        _ => {
            let defaults = default_profiles(profiles, &suffix);
            let question = format!("Which profiles may use {id}?");
            ask_profiles_of(ask, &question, profiles, &defaults)
        }
    };
    let cost = [
        Choice::new("flat", "paid for whether it is used or not"),
        Choice::new("metered", "paid per use, so it comes after every flat pot"),
    ];
    let cost = match choose(ask, "Is it flat-rate or metered?", &cost, 0) {
        1 => Cost::Metered,
        _ => Cost::Flat,
    };
    let priority = ask_priority(ask);
    let limit = ask_limit(ask, &id, adapter.limit_units());
    let require = ask_require(
        ask,
        &id,
        adapter.account_file(&finding.dir),
        &finding.accounts,
        home,
    );
    PotAnswer {
        id,
        client: client.kind,
        found_at: tilde(&finding.dir, home),
        home: (!finding.is_default).then(|| tilde(&finding.dir, home)),
        profiles: allowed,
        cost,
        priority,
        limit,
        require,
    }
}

/// What distinguishes a directory from the client's default one: the part of
/// its name after the first dash (`.copilot-work` is `work`), or the name
/// itself, cut down to what a pot id may hold. Empty for the default one.
fn suffix_of(dir: &Path, is_default: bool) -> String {
    if is_default {
        return String::new();
    }
    let name = dir
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase());
    let name = name.unwrap_or_default();
    let name = name.trim_start_matches('.');
    let tail = name.split_once('-').map_or(name, |(_, tail)| tail);
    let cleaned: String = tail
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    cleaned.trim_matches('-').to_string()
}

/// The id taken on Enter: the client's name, with the suffix of its
/// directory behind it, and a number where that name is taken.
fn default_id(kind: ClientKind, suffix: &str, used: &[String]) -> String {
    let base = if suffix.is_empty() {
        kind.to_string()
    } else {
        format!("{kind}-{suffix}")
    };
    let base: String = base.chars().take(MAX_ID_CHARS - 3).collect();
    let mut id = base.clone();
    let mut count = 1;
    while used.contains(&id) {
        count += 1;
        id = format!("{base}-{count}");
    }
    id
}

/// The profiles a pot is offered to by default: the one its directory is
/// named after, when there is one, and else every profile. A subscription
/// is not told to be work or private by guessing.
fn default_profiles(profiles: &[String], suffix: &str) -> Vec<usize> {
    match profiles
        .iter()
        .position(|name| !suffix.is_empty() && name == suffix)
    {
        Some(index) => vec![index],
        None => all_of(profiles),
    }
}

/// Ask for the priority: a whole number, 0 unless said.
fn ask_priority(ask: &mut dyn Ask) -> i32 {
    let answer = text(
        ask,
        "Priority (a higher number goes first)",
        "0",
        |answer| {
            answer
                .parse::<i32>()
                .map(|_| ())
                .map_err(|_| "Give a whole number.".to_string())
        },
    );
    answer.parse().unwrap_or_default()
}

/// Ask for the monthly limit of a pot whose client can be told one. Without
/// a number there is none.
fn ask_limit(ask: &mut dyn Ask, id: &str, units: &[Unit]) -> Option<Limit> {
    let first = units.first()?;
    let question = format!("Monthly limit of {id}, a number (Enter for none)");
    let answer = text(ask, &question, "", |answer| match answer.parse::<f64>() {
        _ if answer.is_empty() => Ok(()),
        Ok(amount) if amount.is_finite() && amount > 0.0 => Ok(()),
        _ => Err("Give a number greater than zero.".to_string()),
    });
    let amount = answer.parse::<f64>().ok()?;
    let unit = match units {
        [_, _, ..] => {
            let choices: Vec<Choice> = units
                .iter()
                .map(|unit| Choice::new(unit_name(*unit), ""))
                .collect();
            units
                .get(choose(ask, "What does it count?", &choices, 0))
                .unwrap_or(first)
        }
        _ => first,
    };
    Some(Limit {
        amount,
        unit: *unit,
    })
}

/// The word a unit is written as.
pub(super) fn unit_name(unit: Unit) -> &'static str {
    match unit {
        Unit::Credits => "credits",
        Unit::Requests => "requests",
    }
}

/// Ask for the proof of an account, for a client that keeps its accounts in a
/// file. With one account known it is taken, with several one is picked, and
/// with none the person may name the account to expect; Enter leaves it out,
/// and the loader says whether the pot can do without.
fn ask_require(
    ask: &mut dyn Ask,
    id: &str,
    file: Option<std::path::PathBuf>,
    accounts: &[String],
    home: &Path,
) -> Option<Require> {
    let file = file?;
    let account = match accounts {
        [] => {
            let question = format!(
                "Account that {} must name for {id} (Enter if not signed in yet)",
                tilde(&file, home)
            );
            Some(text(ask, &question, "", |_| Ok(()))).filter(|account| !account.is_empty())
        }
        [only] => Some(only.clone()),
        several => {
            let choices: Vec<Choice> = several
                .iter()
                .map(|account| Choice::new(account, ""))
                .collect();
            let picked = choose(ask, &format!("Which account is {id}?"), &choices, 0);
            several.get(picked).cloned()
        }
    }?;
    Some(Require {
        file: tilde(&file, home),
        contains: Some(account),
    })
}
