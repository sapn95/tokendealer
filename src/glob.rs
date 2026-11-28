//! Wildcard matching for profile rules.
//!
//! Two wildcards and nothing else: `*` is any run of characters, a slash
//! included, and `?` is exactly one character. A rule such as
//! `git.example.com/team/*` therefore covers every repository below `team`.

/// Whether `text` matches `pattern` in full. With `ignore_case` the comparison
/// folds ASCII case, which is what host names and Windows paths need.
///
/// Runs in time proportional to `pattern.len() * text.len()` at worst and never
/// recurses, so a rule with many stars cannot stall a hook.
pub fn matches(pattern: &str, text: &str, ignore_case: bool) -> bool {
    let pattern = fold(pattern, ignore_case);
    let text = fold(text, ignore_case);
    let (mut p, mut t) = (0, 0);
    // Where to pick up again after the last star, once a later character fails.
    let mut star: Option<(usize, usize)> = None;
    while let Some(&actual) = text.get(t) {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&wanted) if wanted == '?' || wanted == actual => {
                p += 1;
                t += 1;
            }
            _ => match star {
                // Let the star take one more character and try again from there.
                Some((star_p, star_t)) => {
                    star = Some((star_p, star_t + 1));
                    p = star_p + 1;
                    t = star_t + 1;
                }
                None => return false,
            },
        }
    }
    // The text is used up; only stars may be left in the pattern.
    pattern.iter().skip(p).all(|&c| c == '*')
}

/// The characters of `text`, in lower case if case does not matter.
fn fold(text: &str, ignore_case: bool) -> Vec<char> {
    text.chars()
        .map(|c| {
            if ignore_case {
                c.to_ascii_lowercase()
            } else {
                c
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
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
}
