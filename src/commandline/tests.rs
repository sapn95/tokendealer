//! The lexer that decides whether a command is a plain program call.

use super::*;

/// Command lines and the words they split into.
const ACCEPTED: [(&str, &[&str]); 29] = [
    ("", &[]),
    ("   \t ", &[]),
    ("tokendealer", &["tokendealer"]),
    ("tokendealer run", &["tokendealer", "run"]),
    ("  tokendealer   run  ", &["tokendealer", "run"]),
    ("tokendealer\trun", &["tokendealer", "run"]),
    (
        "tokendealer run -- fix the bug",
        &["tokendealer", "run", "--", "fix", "the", "bug"],
    ),
    // Single quotes hide everything.
    (
        "tokendealer run -- 'a; b && c | d > e < f $(g) `h` (i)'",
        &[
            "tokendealer",
            "run",
            "--",
            "a; b && c | d > e < f $(g) `h` (i)",
        ],
    ),
    (
        "tokendealer run -- 'two\nlines'",
        &["tokendealer", "run", "--", "two\nlines"],
    ),
    ("'it''s'", &["its"]),
    ("'a\\b'", &["a\\b"]),
    // Double quotes hide the separators but not the expansions.
    (
        "tokendealer run -- \"a; b && c | d > e < f (g)\"",
        &["tokendealer", "run", "--", "a; b && c | d > e < f (g)"],
    ),
    (
        "tokendealer run -- \"line one\nline two\"",
        &["tokendealer", "run", "--", "line one\nline two"],
    ),
    ("\"say \\\"hi\\\"\"", &["say \"hi\""]),
    ("\"cost: \\$5\"", &["cost: $5"]),
    ("\"tick \\` tock\"", &["tick ` tock"]),
    ("\"back \\\\ slash\"", &["back \\ slash"]),
    ("\"keeps \\n\"", &["keeps \\n"]),
    ("\"joined\\\nline\"", &["joinedline"]),
    // A backslash outside quotes makes the next character plain.
    ("a\\ b", &["a b"]),
    ("a\\;b", &["a;b"]),
    ("a\\$b a\\`b a\\(b", &["a$b", "a`b", "a(b"]),
    ("\\\\", &["\\"]),
    // Quotes alone make a word; quotes inside a word join.
    ("''", &[""]),
    ("a '' b", &["a", "", "b"]),
    ("\"\"", &[""]),
    ("pre'fix'\"ed\"", &["prefixed"]),
    // Characters that mean nothing to this lexer.
    (
        "tokendealer run -- #1 *.rs ~ {a,b} 100%",
        &[
            "tokendealer",
            "run",
            "--",
            "#1",
            "*.rs",
            "~",
            "{a,b}",
            "100%",
        ],
    ),
    ("/opt/bin/tokendealer run", &["/opt/bin/tokendealer", "run"]),
];

#[test]
fn plain_commands_are_split_into_their_words() {
    for (command, expected) in ACCEPTED {
        let words = plain_words(command).unwrap_or_else(|reason| panic!("{command:?}: {reason}"));
        assert_eq!(words, expected, "{command:?}");
    }
}

/// Command lines and the reason each is refused.
const REFUSED: [(&str, Control); 40] = [
    ("a; b", Control::Operator),
    ("a ;b", Control::Operator),
    ("a;", Control::Operator),
    ("a && b", Control::Operator),
    ("a & b", Control::Operator),
    ("a &", Control::Operator),
    ("a || b", Control::Operator),
    ("a | b", Control::Operator),
    ("a > f", Control::Operator),
    ("a >> f", Control::Operator),
    ("a >f", Control::Operator),
    ("a < f", Control::Operator),
    ("a <(b)", Control::Operator),
    ("a 2>&1", Control::Operator),
    ("a\nb", Control::Newline),
    ("a\n", Control::Newline),
    ("\na", Control::Newline),
    ("a\\\nb", Control::Newline),
    ("a $HOME", Control::Expansion),
    ("a ${HOME}", Control::Expansion),
    ("a $(b)", Control::Expansion),
    ("a `b`", Control::Expansion),
    ("a $", Control::Expansion),
    ("$HOME/bin/tokendealer", Control::Expansion),
    ("a \"$(b)\"", Control::Expansion),
    ("a \"`b`\"", Control::Expansion),
    ("a \"$HOME\"", Control::Expansion),
    ("a \"x $ y\"", Control::Expansion),
    ("a 'x'$(b)", Control::Expansion),
    ("a (b)", Control::Grouping),
    ("(a)", Control::Grouping),
    ("a =(b)", Control::Grouping),
    ("a )", Control::Grouping),
    ("a 'b", Control::Unterminated),
    ("a \"b", Control::Unterminated),
    ("a \"b\\", Control::Unterminated),
    ("a\\", Control::Unterminated),
    ("a\0b", Control::Nul),
    ("a '\0'", Control::Nul),
    ("a \\\0", Control::Nul),
];

#[test]
fn shell_control_is_refused_with_its_reason() {
    for (command, reason) in REFUSED {
        assert_eq!(plain_words(command), Err(reason), "{command:?}");
    }
}

#[test]
fn a_nul_after_a_backslash_in_double_quotes_is_refused() {
    assert_eq!(plain_words("\"a\\\0\""), Err(Control::Nul));
}

#[test]
fn a_refusal_in_the_last_word_is_not_missed_for_a_good_first_one() {
    assert_eq!(
        plain_words("tokendealer run -- ok 'fine' \"fine\" ; rm x"),
        Err(Control::Operator)
    );
}

#[test]
fn every_reason_has_words_that_quote_nothing() {
    let reasons = [
        Control::Operator,
        Control::Expansion,
        Control::Grouping,
        Control::Newline,
        Control::Unterminated,
        Control::Nul,
    ];
    for reason in reasons {
        let text = reason.to_string();
        assert!(!text.is_empty() && !text.contains('\n'), "{text:?}");
    }
}
