use super::*;

#[test]
fn an_entry_that_is_a_name_covers_that_variable_only() {
    assert!(covers_on("EXAMPLE_TOKEN", "EXAMPLE_TOKEN", false));
    assert!(!covers_on("EXAMPLE_TOKEN", "EXAMPLE_TOKEN_FILE", false));
    assert!(!covers_on("EXAMPLE_TOKEN", "EXAMPLE", false));
}

#[test]
fn an_entry_that_ends_in_a_star_covers_every_name_with_that_start() {
    assert!(covers_on("EXAMPLE_*", "EXAMPLE_TOKEN", false));
    assert!(covers_on("EXAMPLE_*", "EXAMPLE_", false));
    assert!(!covers_on("EXAMPLE_*", "EXAMPLE", false));
    assert!(!covers_on("EXAMPLE_*", "MY_EXAMPLE_TOKEN", false));
}

#[test]
fn an_entry_that_is_only_a_star_covers_nothing() {
    for windows in [false, true] {
        assert!(!covers_on("*", "EXAMPLE_TOKEN", windows));
        assert!(!covers_on("*", "*", windows));
        assert!(!covers_on("*", "", windows));
    }
}

#[test]
fn an_empty_entry_covers_nothing() {
    assert!(!covers_on("", "", false));
    assert!(!covers_on("", "EXAMPLE_TOKEN", false));
}

#[test]
fn case_matters_off_windows() {
    assert!(!covers_on("Example_Token", "EXAMPLE_TOKEN", false));
    assert!(!covers_on("example_*", "EXAMPLE_TOKEN", false));
}

#[test]
fn case_is_ignored_on_windows() {
    assert!(covers_on("Example_Token", "EXAMPLE_TOKEN", true));
    assert!(covers_on("example_*", "EXAMPLE_TOKEN", true));
    assert!(covers_on("EXAMPLE_*", "example_token", true));
    assert!(!covers_on("example_*", "EXAMPLE", true));
}

#[test]
fn covers_applies_the_rule_of_the_system_it_runs_on() {
    assert_eq!(covers("example_*", "EXAMPLE_TOKEN"), cfg!(windows));
    assert!(covers("EXAMPLE_*", "EXAMPLE_TOKEN"));
}

#[test]
fn the_covered_names_come_back_sorted_and_the_others_not_at_all() {
    let names = [
        "HOME",
        "EXAMPLE_TOKEN",
        "AWS_REGION",
        "EXAMPLE",
        "AWS_PROFILE",
    ];
    let entries = ["AWS_*".to_string(), "EXAMPLE_TOKEN".to_string()];
    let mut expected: Vec<String> = names
        .iter()
        .filter(|name| name.starts_with("AWS_") || **name == "EXAMPLE_TOKEN")
        .map(ToString::to_string)
        .collect();
    expected.sort();
    let covered = removed_names(names.iter().map(ToString::to_string), &entries, &[], false);
    assert_eq!(covered, expected);
    assert_eq!(covered, ["AWS_PROFILE", "AWS_REGION", "EXAMPLE_TOKEN"]);
}

#[test]
fn a_name_two_entries_cover_is_listed_once() {
    let entries = ["EXAMPLE_*".to_string(), "EXAMPLE_TOKEN".to_string()];
    let names = ["EXAMPLE_TOKEN".to_string()];
    assert_eq!(
        removed_names(names.into_iter(), &entries, &[], false),
        ["EXAMPLE_TOKEN"]
    );
}

/// What is taken away from an environment that holds three cloud
/// variables and a token, when `remove` is to go and `keep` is to stay.
fn removed_of(remove: &[&str], keep: &[&str], windows: bool) -> Vec<String> {
    let names = ["AWS_PROFILE", "AWS_REGION", "AWS_SESSION", "EXAMPLE_TOKEN"];
    let owned = |entries: &[&str]| entries.iter().map(ToString::to_string).collect::<Vec<_>>();
    removed_names(
        owned(&names).into_iter(),
        &owned(remove),
        &owned(keep),
        windows,
    )
}

#[test]
fn a_kept_name_is_spared_from_the_prefix_that_removes_it() {
    assert_eq!(
        removed_of(&["AWS_*"], &["AWS_PROFILE"], false),
        ["AWS_REGION", "AWS_SESSION"]
    );
}

#[test]
fn a_kept_prefix_spares_a_variable_that_is_removed_by_name() {
    assert_eq!(
        removed_of(&["AWS_REGION", "EXAMPLE_TOKEN"], &["AWS_*"], false),
        ["EXAMPLE_TOKEN"]
    );
}

#[test]
fn a_kept_entry_spares_nothing_it_does_not_cover() {
    assert_eq!(
        removed_of(
            &["AWS_*", "EXAMPLE_TOKEN"],
            &["AWS_PROFILE_*", "EXAMPLE"],
            false
        ),
        ["AWS_PROFILE", "AWS_REGION", "AWS_SESSION", "EXAMPLE_TOKEN"]
    );
}

#[test]
fn a_kept_variable_that_nothing_removes_is_not_listed() {
    assert_eq!(
        removed_of(&[], &["AWS_PROFILE"], false),
        Vec::<String>::new()
    );
}

#[test]
fn a_kept_name_is_matched_without_regard_to_case_on_windows_only() {
    assert_eq!(removed_of(&["AWS_*"], &["aws_profile"], false).len(), 3);
    assert_eq!(
        removed_of(&["AWS_*"], &["aws_profile"], true),
        ["AWS_REGION", "AWS_SESSION"]
    );
}

#[test]
fn removed_variables_are_looked_up_in_the_real_environment() {
    // The one variable a test run cannot be without.
    let mut plan = plan_for("example-tool");
    plan.env_remove = vec!["PATH".to_string(), "EXAMPLE_ABSENT_*".to_string()];
    let removed = removed_variables(&plan);
    assert_eq!(removed.len(), 1);
    assert!(removed.iter().all(|name| name.eq_ignore_ascii_case("PATH")));
}
