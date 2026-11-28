//! The numeric and naming rules of a file.

use super::*;

#[test]
fn a_version_other_than_this_builds_is_refused() {
    let newer = VERSION + 1;
    let message = refusal(&with("version = 1", &format!("version = {newer}")));
    assert!(
        message.contains(&format!("version is {newer}")),
        "{message}"
    );
}

#[test]
fn a_file_without_a_version_is_refused() {
    let message = refusal(&with("version = 1", ""));
    assert!(
        message.ends_with("the key `version` is missing"),
        "{message}"
    );
}

#[test]
fn a_profile_name_used_twice_is_refused_by_name() {
    let message = refusal(&with("name = \"private\"", "name = \"work\""));
    assert_eq!(message, "profile name \"work\" is used twice");
}

#[test]
fn a_pot_id_used_twice_is_refused_by_id() {
    let message = refusal(&with("id = \"claude-private\"", "id = \"kiro-work\""));
    assert_eq!(message, "pot id \"kiro-work\" is used twice");
}

#[test]
fn a_malformed_profile_name_is_refused_by_name() {
    let message = refusal(&with("name = \"private\"", "name = \"Private\""));
    assert!(
        message.starts_with("profile name \"Private\" is not valid"),
        "{message}"
    );
}

#[test]
fn a_malformed_pot_id_is_refused_by_id() {
    let message = refusal(&with("id = \"kiro-work\"", "id = \"kiro_work\""));
    assert!(
        message.starts_with("pot id \"kiro_work\" is not valid"),
        "{message}"
    );
}

#[test]
fn a_name_is_made_of_lower_case_letters_digits_and_dashes() {
    assert!(valid_name("kiro-work-2"));
}

#[test]
fn a_name_may_start_with_a_digit() {
    assert!(valid_name("2nd-seat"));
}

#[test]
fn a_name_may_be_a_single_character() {
    assert!(valid_name("w"));
}

#[test]
fn an_empty_name_is_refused() {
    assert!(!valid_name(""));
}

#[test]
fn a_name_may_not_start_with_a_dash() {
    assert!(!valid_name("-work"));
}

#[test]
fn a_name_may_be_as_long_as_the_limit_and_no_longer() {
    assert!(valid_name(&"a".repeat(MAX_NAME_CHARS)));
    assert!(!valid_name(&"a".repeat(MAX_NAME_CHARS + 1)));
}

#[test]
fn a_name_with_any_other_character_is_refused() {
    let refused = [
        "Work",
        "wOrk",
        "my_pot",
        "a.b",
        "a b",
        "a/b",
        "caf\u{e9}",
        "a\n",
    ];
    for name in refused {
        assert!(!valid_name(name), "{name:?}");
    }
}

#[test]
fn a_pot_without_a_profile_is_refused_by_id() {
    let message = refusal(&with("profiles = [\"work\"]", "profiles = []"));
    assert_eq!(
        message,
        "pot \"kiro-work\": profiles is empty; list at least one profile"
    );
}

#[test]
fn a_pot_without_the_profiles_key_is_refused() {
    let message = refusal(&with("profiles = [\"work\"]", ""));
    assert!(
        message.ends_with("the key `profiles` is missing"),
        "{message}"
    );
}

#[test]
fn a_pot_that_lists_an_unknown_profile_is_refused_by_id_and_profile() {
    let message = refusal(&with(
        "profiles = [\"work\"]",
        "profiles = [\"work\", \"hobby\"]",
    ));
    assert_eq!(
        message,
        "pot \"kiro-work\": profiles names \"hobby\", which is not a profile"
    );
}

#[test]
fn a_default_profile_that_does_not_exist_is_refused_by_name() {
    let message = refusal(&with("warn_at = [80, 95]", "default_profile = \"hobby\""));
    assert_eq!(
        message,
        "settings.default_profile names \"hobby\", which is not a profile"
    );
}

#[test]
fn a_default_profile_that_exists_is_accepted() {
    let text = with("warn_at = [80, 95]", "default_profile = \"private\"");
    let config = Config::parse(&text).unwrap();
    assert_eq!(config.settings.default_profile.as_deref(), Some("private"));
}

#[test]
fn a_reserve_above_the_maximum_is_refused_by_pot_id() {
    let too_much = MAX_RESERVE_PERCENT + 1;
    let line = format!("reserve_percent = {too_much}");
    let message = refusal(&with("limit = { amount = 1000 }", &line));
    assert!(
        message.starts_with("pot \"kiro-work\": reserve_percent is "),
        "{message}"
    );
    assert!(message.contains(&too_much.to_string()), "{message}");
}

#[test]
fn a_reserve_at_the_maximum_is_accepted() {
    let line = format!("reserve_percent = {MAX_RESERVE_PERCENT}");
    let pot = first_pot(&with("limit = { amount = 1000 }", &line));
    assert_eq!(pot.reserve_percent, MAX_RESERVE_PERCENT);
}

#[test]
fn a_warning_at_zero_percent_is_refused() {
    let message = refusal(&with("warn_at = [80, 95]", "warn_at = [0, 80]"));
    assert_eq!(
        message,
        "settings.warn_at holds 0; each value must be 1 to 99"
    );
}

#[test]
fn a_warning_at_a_hundred_percent_is_refused() {
    let message = refusal(&with("warn_at = [80, 95]", "warn_at = [80, 100]"));
    assert_eq!(
        message,
        "settings.warn_at holds 100; each value must be 1 to 99"
    );
}

#[test]
fn warnings_at_one_and_ninety_nine_percent_are_accepted() {
    let config = Config::parse(&with("warn_at = [80, 95]", "warn_at = [1, 99]")).unwrap();
    assert_eq!(config.settings.warn_at, [1, 99]);
}

#[test]
fn warn_at_is_sorted_by_parse() {
    let config = Config::parse(&with("warn_at = [80, 95]", "warn_at = [95, 50, 80]")).unwrap();
    assert_eq!(config.settings.warn_at, [50, 80, 95]);
}

#[test]
fn warn_at_loses_its_duplicates_even_when_they_are_apart() {
    let config = Config::parse(&with("warn_at = [80, 95]", "warn_at = [80, 95, 80]")).unwrap();
    assert_eq!(config.settings.warn_at, [80, 95]);
}

#[test]
fn no_warnings_at_all_is_accepted() {
    let config = Config::parse(&with("warn_at = [80, 95]", "warn_at = []")).unwrap();
    assert!(config.settings.warn_at.is_empty());
}

#[test]
fn a_limit_of_zero_is_refused_by_pot_id() {
    let message = refusal(&with("amount = 1000", "amount = 0"));
    assert!(
        message.starts_with("pot \"kiro-work\": limit.amount is 0;"),
        "{message}"
    );
}

#[test]
fn a_negative_limit_is_refused() {
    let message = refusal(&with("amount = 1000", "amount = -5.5"));
    assert!(message.contains("limit.amount is -5.5;"), "{message}");
}

#[test]
fn a_limit_that_is_not_a_number_is_refused() {
    let message = refusal(&with("amount = 1000", "amount = nan"));
    assert!(message.contains("limit.amount is NaN;"), "{message}");
}

#[test]
fn an_infinite_limit_is_refused() {
    let message = refusal(&with("amount = 1000", "amount = inf"));
    assert!(message.contains("limit.amount is inf;"), "{message}");
}

#[test]
fn a_limit_may_be_a_fraction() {
    let pot = first_pot(&with("amount = 1000", "amount = 0.5"));
    assert_eq!(pot.limit.map(|limit| limit.amount), Some(0.5));
}

#[test]
fn a_timeout_of_zero_seconds_is_refused() {
    let message = refusal(&with("warn_at = [80, 95]", "run_timeout_secs = 0"));
    assert_eq!(
        message,
        "settings.run_timeout_secs is 0; it must be at least 1"
    );
}

#[test]
fn a_timeout_of_one_second_is_accepted() {
    let config = Config::parse(&with("warn_at = [80, 95]", "run_timeout_secs = 1")).unwrap();
    assert_eq!(config.settings.run_timeout_secs, 1);
}
