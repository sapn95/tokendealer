
use super::*;

#[test]
fn text_without_wildcards_matches_itself() {
    assert!(matches(
        "git.example.com/team/repo",
        "git.example.com/team/repo",
        false
    ));
}

#[test]
fn a_pattern_must_match_the_whole_text() {
    assert!(!matches("team", "team/repo", false));
    assert!(!matches("repo", "team/repo", false));
    assert!(!matches("team/repo/extra", "team/repo", false));
}

#[test]
fn a_star_is_any_run_of_characters() {
    assert!(matches("git.example.com/*", "git.example.com/team", false));
    assert!(matches("*.example.com/team", "git.example.com/team", false));
    assert!(matches("git.*.com/team", "git.example.com/team", false));
}

#[test]
fn a_star_crosses_slashes() {
    assert!(matches(
        "git.example.com/team/*",
        "git.example.com/team/group/repo",
        false
    ));
    assert!(matches("*", "a/b/c", false));
}

#[test]
fn a_star_may_be_an_empty_run() {
    assert!(matches("team/*", "team/", false));
    assert!(matches("*team*", "team", false));
}

#[test]
fn a_star_does_not_stand_in_for_the_text_around_it() {
    assert!(!matches(
        "git.example.com/team/*",
        "git.example.com/other/repo",
        false
    ));
    assert!(!matches("team/*", "team", false));
}

#[test]
fn a_star_gives_characters_back_when_the_rest_needs_them() {
    assert!(matches("*ab", "aab", false));
    assert!(matches("*/repo", "team/repo/repo", false));
    assert!(matches("a*b*c", "a-b-b-c", false));
    assert!(!matches("a*b*c", "a-c-b", false));
}

#[test]
fn several_stars_in_a_row_are_one_star() {
    assert!(matches("team/***", "team/repo", false));
    assert!(matches("**", "", false));
}

#[test]
fn a_question_mark_is_exactly_one_character() {
    assert!(matches("repo-?", "repo-1", false));
    assert!(!matches("repo-?", "repo-", false));
    assert!(!matches("repo-?", "repo-12", false));
}

#[test]
fn a_question_mark_may_be_a_slash() {
    assert!(matches("team?repo", "team/repo", false));
}

#[test]
fn an_empty_pattern_matches_only_empty_text() {
    assert!(matches("", "", false));
    assert!(!matches("", "a", false));
}

#[test]
fn a_pattern_that_is_longer_than_empty_text_does_not_match_it() {
    assert!(!matches("a", "", false));
    assert!(!matches("?", "", false));
    assert!(!matches("*a", "", false));
}

#[test]
fn case_matters_unless_it_is_ignored() {
    assert!(!matches(
        "git.example.com/Team/*",
        "git.example.com/team/repo",
        false
    ));
    assert!(!matches("c:/users/*", "C:/Users/example-user", false));
}

#[test]
fn ignoring_case_folds_both_sides() {
    assert!(matches(
        "git.example.com/Team/*",
        "GIT.example.com/team/Repo",
        true
    ));
    assert!(matches("c:/users/*", "C:/Users/example-user", true));
}

#[test]
fn ignoring_case_folds_ascii_letters_only() {
    assert!(matches("é", "é", true));
    assert!(!matches("É", "é", true));
}

#[test]
fn a_question_mark_is_one_character_of_any_width() {
    // One, two, three and four bytes in UTF-8.
    for one in ["a", "ü", "語", "🙂"] {
        assert!(matches("z?rich", &format!("z{one}rich"), false), "{one}");
    }
    assert!(!matches("?", "üü", false));
}

#[test]
fn text_outside_ascii_matches_itself_and_a_star() {
    assert!(matches("~/projekte/zürich", "~/projekte/zürich", false));
    assert!(matches("*/zürich/*", "~/projekte/zürich/日本語", false));
    assert!(!matches("*/zurich/*", "~/projekte/zürich/日本語", false));
}

#[test]
fn wildcard_characters_in_the_text_have_no_special_meaning() {
    assert!(matches("a?c", "a*c", false));
    assert!(matches("a*c", "a?c", false));
    assert!(!matches("abc", "a*c", false));
    assert!(!matches("abc", "a?c", false));
}

#[test]
fn many_stars_against_a_long_text_that_does_not_match_are_not_exponential() {
    // Each of the 40 stars could take any share of the text. A matcher
    // that tried every split would not finish, so this test ending is the
    // proof; at pattern length times text length it is a few million steps.
    let pattern = format!("{}b", "a*".repeat(40));
    let text = "a".repeat(50_000);
    assert!(!matches(&pattern, &text, false));
    assert!(matches(&pattern, &format!("{text}b"), false));
}
