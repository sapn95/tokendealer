//! The lexer that decides whether a command is a plain program call.

use super::*;

/// Command lines and the words they split into.
const ACCEPTED: [(&str, &[&str]); 27] = [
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
    // A backslash is an ordinary character inside single quotes only.
    (
        "tokendealer run -- 'a\\\"b'",
        &["tokendealer", "run", "--", "a\\\"b"],
    ),
    // A doubled quote is two empty-joined strings to POSIX and one quote to
    // PowerShell; both end the word at the same place.
    ("\"a\"\"b\"", &["ab"]),
    ("'a''b'", &["ab"]),
    // A typographic quote of the other kind is plain text in both shells.
    ("'it\u{201c}s'", &["it\u{201c}s"]),
    ("\"it\u{2019}s\"", &["it\u{2019}s"]),
    // A quoted program name may hold what an unquoted one may not.
    (
        "'/opt/a*b/tokendealer' run",
        &["/opt/a*b/tokendealer", "run"],
    ),
    (
        "\"/opt/[x]/tokendealer\" run",
        &["/opt/[x]/tokendealer", "run"],
    ),
    ("'~/bin/tokendealer'", &["~/bin/tokendealer"]),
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
const REFUSED: [(&str, Control); 39] = [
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
    ("a\\", Control::Backslash),
    ("a \"b\\", Control::Backslash),
    ("a\\\nb", Control::Backslash),
    ("a\0b", Control::Nul),
    ("a '\0'", Control::Nul),
];

#[test]
fn shell_control_is_refused_with_its_reason() {
    for (command, reason) in REFUSED {
        assert_eq!(plain_words(command), Err(reason), "{command:?}");
    }
}

#[test]
fn a_backslash_is_refused_before_a_nul_after_it_is_looked_at() {
    for command in ["a \\\0", "\"a\\\0\""] {
        assert_eq!(plain_words(command), Err(Control::Backslash), "{command:?}");
    }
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
        Control::Backslash,
        Control::Quote,
        Control::Pattern,
        Control::Unterminated,
        Control::Nul,
    ];
    for reason in reasons {
        let text = reason.to_string();
        assert!(!text.is_empty() && !text.contains('\n'), "{text:?}");
    }
}

/// What a PowerShell breakout looks like to the POSIX lexer: each of these is
/// one quoted word to POSIX, and to PowerShell it ends a string and runs a
/// second command. Every one is refused, whatever the platform.
const POWERSHELL_PAYLOADS: [(&str, Control); 16] = [
    // The backslash does not escape a double quote in PowerShell.
    (
        "tokendealer run -- \"task\\\"; whoami; #\"",
        Control::Backslash,
    ),
    (
        "tokendealer run -- \"task\\\" ; whoami\"",
        Control::Backslash,
    ),
    ("tokendealer run -- task\\\"; whoami; #", Control::Backslash),
    ("tokendealer run -- \"a\\\\\"", Control::Backslash),
    ("tokendealer run -- \\\"", Control::Backslash),
    (
        "tokendealer run -- C:\\Users\\example-user",
        Control::Backslash,
    ),
    // The backtick is the escape character of PowerShell.
    ("tokendealer run -- `\"; whoami; #", Control::Expansion),
    ("tokendealer run -- \"a`\"; whoami; #\"", Control::Expansion),
    ("tokendealer run -- \"a`$b\"", Control::Expansion),
    // `$(...)` and variables run or read inside double quotes.
    ("tokendealer run -- \"$(whoami)\"", Control::Expansion),
    ("tokendealer run -- \"$env:HOME\"", Control::Expansion),
    ("tokendealer run -- $(whoami)", Control::Expansion),
    // Separators and comments after a string a lexer thought was closed.
    ("tokendealer run -- a; whoami", Control::Operator),
    ("tokendealer run -- a ; whoami # b", Control::Operator),
    ("tokendealer run -- 'a\u{2019}; whoami; #'", Control::Quote),
    (
        "tokendealer run -- \"a\u{201d}; whoami; #\"",
        Control::Quote,
    ),
];

#[test]
fn powershell_breakouts_are_refused() {
    for (command, reason) in POWERSHELL_PAYLOADS {
        assert_eq!(plain_words(command), Err(reason), "{command:?}");
    }
}

#[test]
fn a_doubled_quote_cannot_hide_a_separator_from_either_shell() {
    // To POSIX these are joined strings, to PowerShell one string with a
    // quote in it. A separator is inside the quotes for both, or outside for
    // both, and an outside one is refused.
    let inside = ["\"a\"\"; whoami\"", "'a''; whoami'"];
    for command in inside {
        assert!(plain_words(command).is_ok(), "{command:?}");
    }
    assert_eq!(plain_words("\"a\"\" ; whoami"), Err(Control::Unterminated));
    assert_eq!(plain_words("'a'' ; whoami"), Err(Control::Unterminated));
    assert_eq!(plain_words("\"a\"\"\" ; whoami"), Err(Control::Operator));
}

#[test]
fn a_typographic_quote_is_plain_text_where_the_other_kind_is_open() {
    for command in [
        "'say \u{201c}hi\u{201d}'",
        "\"it\u{2018}s\"",
        "\"it\u{201a}s\"",
    ] {
        assert!(plain_words(command).is_ok(), "{command:?}");
    }
    for quote in CURLY_SINGLE.into_iter().chain(CURLY_DOUBLE) {
        let bare = format!("tokendealer run -- a{quote}b");
        assert_eq!(plain_words(&bare), Err(Control::Quote), "{quote:?}");
    }
}

/// Program words that a shell may expand into another program.
const PATTERNS: [&str; 14] = [
    "/opt/*/tokendealer run",
    "/opt/tokendeale? run",
    "/opt/[a]/tokendealer run",
    "/opt/a]/tokendealer run",
    "/opt/{a,b}/tokendealer run",
    "/opt/a}/tokendealer run",
    "~/bin/tokendealer run",
    "~",
    "tokendealer* run",
    "/opt/\"quoted\"/*/tokendealer",
    "'quoted'?",
    "*",
    "?tokendealer",
    "/opt/proj[1]/tokendealer",
];

#[test]
fn an_unquoted_program_word_with_a_pattern_character_is_refused() {
    for command in PATTERNS {
        assert_eq!(plain_words(command), Err(Control::Pattern), "{command:?}");
    }
}

#[test]
fn a_pattern_character_is_fine_after_the_program_word() {
    for command in [
        "tokendealer run -- *.rs",
        "tokendealer ~ ? [a] {b}",
        "a '' ~",
    ] {
        assert!(plain_words(command).is_ok(), "{command:?}");
    }
}
