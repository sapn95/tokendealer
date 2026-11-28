//! The questions about profiles and settings, and the interview that puts
//! every question in order.
//!
//! Each question has a default that is safe to take without thinking about it,
//! so that an interview answered with Enter alone still gives a configuration
//! that works and guesses nothing about which repositories are work and which
//! are not.

use std::path::Path;

use super::answers::{Answers, ProfileAnswer, SettingsAnswer};
use super::ask::{Ask, Choice, choose, pick_many, text, words};
use super::discover::Discovery;
use super::pots::ask_pots;
use super::remotes::RemoteGroup;
use crate::config::{Config, OnMismatch, UnknownProfile};
use crate::dealer::ClientLookup;

/// The profiles taken when nobody names others.
pub const DEFAULT_PROFILES: &str = "work private";

/// Ask everything there is to ask, in order: the profiles, which remotes
/// select each, one pot for each client directory found, and the settings.
pub fn interview(
    ask: &mut dyn Ask,
    clients: ClientLookup,
    found: &Discovery,
    groups: &[RemoteGroup],
    home: &Path,
) -> Answers {
    let names = ask_profile_names(ask);
    let remotes = ask_remotes(ask, &names, groups);
    let profiles = names
        .into_iter()
        .zip(remotes)
        .map(|(name, remotes)| ProfileAnswer { name, remotes })
        .collect::<Vec<_>>();
    let profile_names: Vec<String> = profiles
        .iter()
        .map(|profile| profile.name.clone())
        .collect();
    let pots = ask_pots(ask, clients, found, &profile_names, home);
    let settings = ask_settings(ask);
    Answers {
        settings,
        profiles,
        pots,
    }
}

/// Whether `name` is a name a profile or a pot may have. The configuration
/// loader is asked, so that this rule can never differ from the one that
/// reads the file back.
pub(super) fn valid_name(name: &str) -> bool {
    if name.contains(['"', '\\', '\n']) {
        return false;
    }
    let text = format!("version = 1\n[[profile]]\nname = \"{name}\"\n");
    Config::parse(&text).is_ok()
}

/// Ask for the names of the profiles: a list of valid names, each once.
fn ask_profile_names(ask: &mut dyn Ask) -> Vec<String> {
    ask.menu("A profile is a context that must not mix with the others, such as work and private.");
    let answer = text(
        ask,
        "Profiles, separated by spaces",
        DEFAULT_PROFILES,
        |answer| {
            let names = words(answer);
            if names.is_empty() {
                return Err("Give at least one profile.".to_string());
            }
            if let Some(bad) = names.iter().find(|name| !valid_name(name)) {
                return Err(format!(
                    "{bad:?} is not a name: use a-z, 0-9 and -, up to 32 characters."
                ));
            }
            match names
                .iter()
                .find(|name| names.iter().filter(|n| n == name).count() > 1)
            {
                Some(twice) => Err(format!("{twice:?} is there twice.")),
                None => Ok(()),
            }
        },
    );
    words(&answer)
}

/// Ask which remote patterns belong to which profile. The groups found are
/// numbered and each profile takes some of those that are left; whatever it
/// takes is written as `host/owner/*`. Nothing is taken by default: whether
/// a host is work or private is not something to guess. A pattern of the
/// person's own can be added for each profile.
fn ask_remotes(ask: &mut dyn Ask, profiles: &[String], groups: &[RemoteGroup]) -> Vec<Vec<String>> {
    let mut left: Vec<&RemoteGroup> = groups.iter().collect();
    let mut chosen: Vec<Vec<String>> = Vec::new();
    for profile in profiles {
        let mut patterns: Vec<String> = Vec::new();
        if !left.is_empty() {
            let items: Vec<String> = left.iter().map(|group| group_line(group)).collect();
            let question = format!("Which of these repositories belong to the profile {profile}?");
            let picked = pick_optional(ask, &question, &items);
            patterns.extend(
                picked
                    .iter()
                    .filter_map(|index| left.get(*index))
                    .map(|g| g.pattern.clone()),
            );
            left = left
                .iter()
                .enumerate()
                .filter(|(index, _)| !picked.contains(index))
                .map(|(_, group)| *group)
                .collect();
        }
        let more = text(
            ask,
            &format!("More remote patterns for {profile}, such as git.example.com/team/*"),
            "",
            |_| Ok(()),
        );
        patterns.extend(words(&more));
        chosen.push(patterns);
    }
    chosen
}

/// A line that names a group and how many repositories it holds.
fn group_line(group: &RemoteGroup) -> String {
    let noun = if group.repos == 1 {
        "repository"
    } else {
        "repositories"
    };
    format!("{} ({} {noun})", group.key, group.repos)
}

/// Numbered items of which none, some or all may be picked; Enter picks
/// none. A number there is no item for is asked again.
fn pick_optional(ask: &mut dyn Ask, question: &str, items: &[String]) -> Vec<usize> {
    ask.menu(question);
    for (index, item) in items.iter().enumerate() {
        ask.menu(&format!("  {}) {item}", index + 1));
    }
    loop {
        let answer = ask.line("Numbers, separated by spaces (Enter for none)", "");
        let picked: Option<Vec<usize>> = words(&answer)
            .iter()
            .map(|word| word.parse::<usize>().ok().and_then(|n| n.checked_sub(1)))
            .collect();
        match picked {
            Some(mut picked) if picked.iter().all(|index| *index < items.len()) => {
                picked.sort_unstable();
                picked.dedup();
                return picked;
            }
            _ => ask.say(&format!(
                "  Give numbers from 1 to {}, or nothing.",
                items.len()
            )),
        }
    }
}

/// Ask the two settings that decide what a hook does.
fn ask_settings(ask: &mut dyn Ask) -> SettingsAnswer {
    let unknown = [
        Choice::new("ask", "the assistant asks you which profile applies"),
        Choice::new("block", "prompts are refused until a profile is pinned"),
        Choice::new("ignore", "nothing is said"),
    ];
    let unknown_profile = match choose(
        ask,
        "What should a hook do when no rule names a profile?",
        &unknown,
        0,
    ) {
        1 => UnknownProfile::Block,
        2 => UnknownProfile::Ignore,
        _ => UnknownProfile::Ask,
    };
    let mismatch = [
        Choice::new("warn", "the assistant tells you once per session"),
        Choice::new("block", "prompts are refused on the wrong subscription"),
        Choice::new("ignore", "nothing is said"),
    ];
    let on_mismatch = match choose(
        ask,
        "What should a hook do when a session runs on a pot its profile may not use?",
        &mismatch,
        0,
    ) {
        1 => OnMismatch::Block,
        2 => OnMismatch::Ignore,
        _ => OnMismatch::Warn,
    };
    SettingsAnswer {
        unknown_profile,
        on_mismatch,
    }
}

/// The profiles of `names` as a numbered list for a question, and the indexes
/// of all of them.
pub(super) fn all_of(names: &[String]) -> Vec<usize> {
    (0..names.len()).collect()
}

/// Ask which of `names` take part, all of them being the default.
pub(super) fn ask_profiles_of(
    ask: &mut dyn Ask,
    question: &str,
    names: &[String],
    defaults: &[usize],
) -> Vec<String> {
    let picked = pick_many(ask, question, names, defaults);
    picked
        .into_iter()
        .filter_map(|index| names.get(index).cloned())
        .collect()
}
