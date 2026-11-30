//! The text `tokendealer config check` prints about a configuration it has
//! read.

use std::path::Path;

use crate::config::{self, Config, Cost, Pot, Settings};
use crate::exec;
use crate::profile::{PathRule, PathRules};
use crate::project::Found;
use crate::render;

/// What `config check` prints: the profiles with their rules, the pots with
/// client, profiles and cost, and the settings that are not at their
/// defaults. A `paths` rule whose literal part is spelled otherwise on disk
/// than in the file, because it leads through a link or is written in
/// another letter case, is followed by what it is matched as; `rules` are
/// the rules of `config` as [`crate::dealer::path_rules`] gives them. It never
/// prints a value of a pot's `env`: that is where a user may have put a
/// token.
pub(super) fn config_report(file: &Path, config: &Config, rules: &PathRules) -> String {
    let rerouted = rules.rerouted(config, cfg!(windows));
    let profiles = config
        .profiles
        .iter()
        .map(|profile| profile_line(profile, &rerouted))
        .collect();
    let mut lines = vec![format!("{}: ok", file.display())];
    lines.extend(section("profiles", profiles));
    lines.extend(section("pots", config.pots.iter().map(pot_line).collect()));
    lines.extend(section(
        "settings that differ from the defaults",
        changed_settings(&config.settings),
    ));
    lines
        .iter()
        .map(|line| format!("{}\n", render::printable(line)))
        .collect()
}

/// What `config check` says about the project file of the current directory:
/// one line, and the keys the file sets under it; nothing where there is no
/// file, so that the report of a configuration without one stays as it was.
/// Nothing but names and the values of the allowed settings is printed: a
/// project file is a stranger's text.
pub(super) fn project_report(found: &Found) -> String {
    let lines = match found {
        Found::Nothing => Vec::new(),
        Found::Ignored { file, why } => {
            vec![format!(
                "project file: {} is not read: {why}",
                file.display()
            )]
        }
        Found::Broken { file, message } => {
            vec![format!(
                "project file: {} is not valid: {message}",
                file.display()
            )]
        }
        Found::Applied { file, changes } => {
            let head = format!("project file: {} applies", file.display());
            let sets = changes.iter().map(|change| format!("  {change}"));
            std::iter::once(head).chain(sets).collect()
        }
    };
    lines
        .iter()
        .map(|line| format!("{}\n", render::printable(line)))
        .collect()
}

/// A titled list for [`config_report`], its entries indented, or the title
/// with `none` when the list is empty.
fn section(title: &str, entries: Vec<String>) -> Vec<String> {
    if entries.is_empty() {
        return vec![format!("{title}: none")];
    }
    let entries = entries.into_iter().map(|entry| format!("  {entry}"));
    std::iter::once(format!("{title}:"))
        .chain(entries)
        .collect()
}

/// A profile with its rules, as `work: remotes git.example.com/*; paths
/// ~/work/*`. A `paths` rule among `rerouted` says what it is matched as:
/// `paths /tmp/work/* (matched as /private/tmp/work/*)`.
pub(super) fn profile_line(profile: &config::Profile, rerouted: &[(&str, &PathRule)]) -> String {
    let matched_as = |pattern: &String| {
        let same =
            |(name, rule): &&(&str, &PathRule)| *name == profile.name && rule.pattern == *pattern;
        match rerouted.iter().find(same) {
            Some((_, rule)) => format!("{pattern} (matched as {})", rule.matched),
            None => pattern.clone(),
        }
    };
    let paths: Vec<String> = profile.paths.iter().map(matched_as).collect();
    let rules = [("remotes", &profile.remotes), ("paths", &paths)];
    let rules: Vec<String> = rules
        .into_iter()
        .filter(|(_, globs)| !globs.is_empty())
        .map(|(kind, globs)| format!("{kind} {}", globs.join(", ")))
        .collect();
    if rules.is_empty() {
        format!(
            "{}: no rules, so only a pin or the default selects it",
            profile.name
        )
    } else {
        format!("{}: {}", profile.name, rules.join("; "))
    }
}

/// A pot with its client, its profiles and its cost, as `kiro-work: kiro,
/// profiles work, flat`, and with its longer name where the configuration
/// gives it one: `kiro-work (Kiro (Example team)): kiro, profiles work,
/// flat`.
pub(super) fn pot_line(pot: &Pot) -> String {
    let cost = match pot.cost {
        Cost::Flat => "flat",
        Cost::Metered => "metered",
    };
    let label = pot
        .label
        .as_ref()
        .map_or_else(String::new, |label| format!(" ({label})"));
    format!(
        "{}{label}: {}, profiles {}, {cost}",
        pot.id,
        pot.client,
        pot.profiles.join(", ")
    )
}

/// One setting as [`config_report`] compares and shows it.
#[derive(PartialEq, Eq)]
struct Setting {
    /// Its key in the file.
    key: &'static str,
    /// Its value as text.
    value: String,
    /// Whether the value is a text of sentences, which is said to be changed
    /// and not repeated.
    long: bool,
}

/// The settings of a configuration that are not what [`Settings::default`]
/// gives, one line each: `on_mismatch = block`, and `template: changed` for
/// the texts.
pub(super) fn changed_settings(settings: &Settings) -> Vec<String> {
    let defaults = setting_list(&Settings::default());
    setting_list(settings)
        .into_iter()
        .zip(defaults)
        .filter(|(set, default)| set != default)
        .map(|(set, _)| {
            if set.long {
                format!("{}: changed", set.key)
            } else {
                format!("{} = {}", set.key, set.value)
            }
        })
        .collect()
}

/// Every setting in the order of the example configuration. Two lists made
/// by this function line up key by key, which is how a configuration is
/// compared with the defaults.
fn setting_list(settings: &Settings) -> Vec<Setting> {
    let short = |key, value: String| Setting {
        key,
        value,
        long: false,
    };
    let long = |key, value: &String| Setting {
        key,
        value: value.clone(),
        long: true,
    };
    let texts = &settings.texts;
    let default_profile = settings.default_profile.as_deref().unwrap_or("none");
    vec![
        short(
            "unknown_profile",
            settings.unknown_profile.as_str().to_string(),
        ),
        short("default_profile", default_profile.to_string()),
        short("on_mismatch", settings.on_mismatch.as_str().to_string()),
        short("brief", settings.brief.to_string()),
        short("handover_tools", settings.handover_tools.join(", ")),
        short("override_words", settings.override_words.join(", ")),
        short(
            "override_by_asking",
            settings.override_by_asking.to_string(),
        ),
        short("warn_at", format!("{:?}", settings.warn_at)),
        short("run_timeout_secs", settings.run_timeout_secs.to_string()),
        short("max_mode", exec::mode_name(settings.max_mode).to_string()),
        short("run_metered", settings.run_metered.to_string()),
        short("env_clear", settings.env_clear.join(", ")),
        long("template", &settings.template),
        long("texts.ask", &texts.ask),
        long("texts.block", &texts.block),
        long("texts.block_notice", &texts.block_notice),
        long("texts.mismatch", &texts.mismatch),
        long("texts.unknown_pot", &texts.unknown_pot),
        long("texts.threshold", &texts.threshold),
        long("texts.handover", &texts.handover),
        long("texts.handover_block", &texts.handover_block),
        long("texts.override_notice", &texts.override_notice),
        long("texts.override_ask", &texts.override_ask),
        long("texts.access_read", &texts.access_read),
        long("texts.access_write", &texts.access_write),
        long("texts.access_full", &texts.access_full),
    ]
}
