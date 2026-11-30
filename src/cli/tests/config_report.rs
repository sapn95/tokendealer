//! `config check`: the report on a configuration that was read.

use std::path::{Path, PathBuf};

use super::support::CONFIG;
use crate::cli::config_report::{changed_settings, config_report, pot_line, profile_line};
use crate::config::Config;
use crate::profile::PathRules;

#[test]
fn a_configuration_at_its_defaults_lists_no_setting() {
    let config = Config::parse(CONFIG).unwrap();
    assert_eq!(changed_settings(&config.settings), Vec::<String>::new());
}

#[test]
fn every_setting_that_differs_from_its_default_is_listed_with_its_value() {
    let text = "version = 1\n[settings]\nunknown_profile = \"block\"\n\
                    on_mismatch = \"ignore\"\nbrief = false\nwarn_at = [50]\n\
                    run_timeout_secs = 60\nmax_mode = \"full\"\nrun_metered = true\n\
                    env_clear = [\"EXAMPLE_*\"]\ndefault_profile = \"work\"\n\
                    override_words = [\"example\"]\noverride_by_asking = true\n\
                    [[profile]]\nname = \"work\"\n";
    let config = Config::parse(text).unwrap();
    let expected = [
        "unknown_profile = block",
        "default_profile = work",
        "on_mismatch = ignore",
        "brief = false",
        "override_words = example",
        "override_by_asking = true",
        "warn_at = [50]",
        "run_timeout_secs = 60",
        "max_mode = full",
        "run_metered = true",
        "env_clear = EXAMPLE_*",
    ];
    assert_eq!(changed_settings(&config.settings), expected);
}

/// The home directory of the invented user, for rules read on text.
const HOME: &str = "/home/example-user";

/// The rules of `config` on a machine where `/home` is a link to
/// `/var/home`.
fn rules_behind_a_link(config: &Config) -> PathRules {
    // Worked out on the text, so that the answer is a Unix path on every
    // system the test runs on.
    let resolve = |path: &Path| {
        let text = path.to_string_lossy();
        match text.strip_prefix("/home/") {
            Some(below) => PathBuf::from(format!("/var/home/{below}")),
            None => path.to_path_buf(),
        }
    };
    PathRules::new(config, Path::new(HOME), false, &resolve, &|_| false)
}

/// What `config check` reports for `config` on a machine where every
/// rule is spelled on disk as it is written.
fn report_of(config: &Config) -> String {
    let as_written = &Path::to_path_buf;
    let rules = PathRules::new(config, Path::new(HOME), false, as_written, &|_| false);
    let file = Path::new("/home/example-user/config.toml");
    config_report(file, config, &rules)
}

#[test]
fn a_paths_rule_that_is_spelled_otherwise_on_disk_says_what_it_is_matched_as() {
    let config = Config::parse(CONFIG).unwrap();
    let rules = rules_behind_a_link(&config);
    let rerouted = rules.rerouted(&config, false);
    let line = profile_line(&config.profiles[0], &rerouted);
    let expected = "work: paths ~/work/* (matched as /var/home/example-user/work/*)";
    assert_eq!(line, expected);
}

#[test]
fn a_paths_rule_that_is_spelled_on_disk_as_written_is_shown_alone() {
    let config = Config::parse(CONFIG).unwrap();
    assert!(report_of(&config).contains("  work: paths ~/work/*\n"));
}

#[test]
fn a_pot_with_a_label_is_listed_with_it() {
    let text = CONFIG.replace(
        "id = \"kiro-work\"",
        "id = \"kiro-work\"\nlabel = \"Kiro (Example team)\"",
    );
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        pot_line(&config.pots[0]),
        "kiro-work (Kiro (Example team)): kiro, profiles work, flat"
    );
}

#[test]
fn a_pot_without_a_label_is_listed_by_its_id_alone() {
    let config = Config::parse(CONFIG).unwrap();
    assert_eq!(
        pot_line(&config.pots[0]),
        "kiro-work: kiro, profiles work, flat"
    );
}

#[test]
fn a_changed_text_is_named_and_never_repeated() {
    let text = "version = 1\n[settings]\ntemplate = \"Example wrapper: {task}\"\n\
                    [settings.texts]\nask = \"Example question: {profiles}\"\n";
    let config = Config::parse(text).unwrap();
    let report = report_of(&config);
    assert!(
        report.ends_with("  template: changed\n  texts.ask: changed\n"),
        "{report}"
    );
    assert!(!report.contains("Example wrapper") && !report.contains("Example question"));
}

#[test]
fn a_configuration_without_profiles_and_pots_says_none() {
    let config = Config::parse("version = 1\n").unwrap();
    let report = report_of(&config);
    let expected = "/home/example-user/config.toml: ok\nprofiles: none\npots: none\n\
                        settings that differ from the defaults: none\n";
    assert_eq!(report, expected);
}

#[test]
fn a_profile_without_rules_is_said_to_need_a_pin_or_the_default() {
    let config = Config::parse("version = 1\n[[profile]]\nname = \"work\"\n").unwrap();
    let line = profile_line(&config.profiles[0], &[]);
    assert_eq!(
        line,
        "work: no rules, so only a pin or the default selects it"
    );
}
