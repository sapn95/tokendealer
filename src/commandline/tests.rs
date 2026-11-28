//! The grammar that decides whether a command is a plain program call.

use super::*;

/// Command lines and the words they split into.
const ACCEPTED: &[(&str, &[&str])] = &[
    ("", &[]),
    ("   \t ", &[]),
    ("tokendealer", &["tokendealer"]),
    ("tokendealer status", &["tokendealer", "status"]),
    ("tokendealer models", &["tokendealer", "models"]),
    ("  tokendealer \t run  ", &["tokendealer", "run"]),
    (
        "tokendealer run --pot kiro-sbb --mode write -- 'Fix the build.\nThen run the tests.'",
        &[
            "tokendealer",
            "run",
            "--pot",
            "kiro-sbb",
            "--mode",
            "write",
            "--",
            "Fix the build.\nThen run the tests.",
        ],
    ),
    (
        "tokendealer profile set work --client claude-code --session 1234-abcd",
        &[
            "tokendealer",
            "profile",
            "set",
            "work",
            "--client",
            "claude-code",
            "--session",
            "1234-abcd",
        ],
    ),
    // Single quotes hide everything the grammar would refuse outside them.
    (
        "tokendealer run -- 'a; b && c | d > e < f $(g) `h` (i) \"j\" # k \\ l'",
        &[
            "tokendealer",
            "run",
            "--",
            "a; b && c | d > e < f $(g) `h` (i) \"j\" # k \\ l",
        ],
    ),
    (
        "tokendealer run -- '*.rs ~ {a,b} 100% @x [y] ?'",
        &["tokendealer", "run", "--", "*.rs ~ {a,b} 100% @x [y] ?"],
    ),
    (
        "tokendealer run -- 'tab\there'",
        &["tokendealer", "run", "--", "tab\there"],
    ),
    // Quotes alone make an empty word.
    ("tokendealer ''", &["tokendealer", ""]),
    ("tokendealer a '' b", &["tokendealer", "a", "", "b"]),
    // A typographic double quote is plain text in a single-quoted word.
    (
        "tokendealer '\u{201c}x\u{201d}'",
        &["tokendealer", "\u{201c}x\u{201d}"],
    ),
    ("/opt/bin/tokendealer run", &["/opt/bin/tokendealer", "run"]),
    (
        "tokendealer run --pot=kiro-sbb A-Za-z0-9_./:=+-",
        &["tokendealer", "run", "--pot=kiro-sbb", "A-Za-z0-9_./:=+-"],
    ),
];

#[test]
fn plain_commands_are_split_into_their_words() {
    for &(command, expected) in ACCEPTED {
        let words = plain_words(command).unwrap_or_else(|reason| panic!("{command:?}: {reason}"));
        assert_eq!(words, expected, "{command:?}");
    }
}

/// Command lines and the reason each is refused.
const REFUSED: &[(&str, Refusal)] = &[
    // The breakout of a double-quoted word through a backslash.
    (
        "tokendealer run -- \"task\\\"; whoami; #\"",
        Refusal::DoubleQuote,
    ),
    ("tokendealer run -- task\\\"; whoami; #", Refusal::Character),
    ("tokendealer run -- 'a'\\\"; whoami; #'", Refusal::Glued),
    // Backslash outside single quotes.
    (
        "tokendealer run -- C:\\Users\\example-user",
        Refusal::Character,
    ),
    ("tokendealer run -- a\\ b", Refusal::Character),
    ("a\\", Refusal::Character),
    // Backtick and expansion.
    ("tokendealer run -- `whoami`", Refusal::Character),
    ("tokendealer run -- a`b", Refusal::Character),
    ("tokendealer run -- $(whoami)", Refusal::Character),
    ("tokendealer run -- $HOME", Refusal::Character),
    ("tokendealer run -- ${HOME}", Refusal::Character),
    ("tokendealer run -- $env:HOME", Refusal::Character),
    ("tokendealer run -- 'ok'$(whoami)", Refusal::Glued),
    ("$(echo tokendealer) run", Refusal::Character),
    // Separators, redirections, background jobs and groups.
    ("tokendealer run -- a; whoami", Refusal::Character),
    ("tokendealer run -- a ;whoami", Refusal::Character),
    ("tokendealer run -- a ; whoami", Refusal::Character),
    ("tokendealer;", Refusal::Character),
    ("tokendealer run -- a && b", Refusal::Character),
    ("tokendealer run -- a & b", Refusal::Character),
    ("tokendealer run -- a &", Refusal::Character),
    ("tokendealer run -- a || b", Refusal::Character),
    ("tokendealer run -- a | sh", Refusal::Character),
    ("tokendealer run -- a > f", Refusal::Character),
    ("tokendealer run -- a >> f", Refusal::Character),
    ("tokendealer run -- a >f", Refusal::Character),
    ("tokendealer run -- a < f", Refusal::Character),
    ("tokendealer run -- a <(b)", Refusal::Character),
    ("tokendealer run -- a 2>&1", Refusal::Character),
    ("tokendealer run <<EOF", Refusal::Character),
    ("tokendealer run -- (rm x)", Refusal::Character),
    ("tokendealer run -- =(rm x)", Refusal::Character),
    ("tokendealer run -- a )", Refusal::Character),
    // A comment, and a comment that hides the end of a quote.
    ("tokendealer run -- #1", Refusal::Character),
    ("tokendealer run -- a #b", Refusal::Character),
    ("tokendealer run -- a # 'b\nc'", Refusal::Character),
    ("tokendealer run -- a;# 'b\nwhoami\n'", Refusal::Character),
    // Line breaks and other control characters outside quotes.
    ("tokendealer run -- go\nrm x", Refusal::Control),
    ("tokendealer run -- go\r\nrm x", Refusal::Control),
    ("tokendealer run -- go\rrm x", Refusal::Control),
    ("tokendealer\n", Refusal::Control),
    ("\ntokendealer", Refusal::Control),
    ("tokendealer\r", Refusal::Control),
    ("tokendealer run\u{b}x", Refusal::Control),
    ("tokendealer run\u{c}x", Refusal::Control),
    ("tokendealer run\u{1b}[0m", Refusal::Control),
    ("tokendealer run\u{7f}", Refusal::Control),
    ("tokendealer run\u{85}", Refusal::Control),
    ("tokendealer run\0", Refusal::Control),
    // Control characters inside a quoted word, except a line feed and a tab.
    ("tokendealer 'a\rb'", Refusal::Control),
    ("tokendealer 'a\r\nb'", Refusal::Control),
    ("tokendealer 'a\u{0}b'", Refusal::Control),
    ("tokendealer 'a\u{1b}b'", Refusal::Control),
    ("tokendealer 'a\u{b}b'", Refusal::Control),
    ("tokendealer 'a\u{85}b'", Refusal::Control),
    // The stop-parsing token of PowerShell holds a `%`.
    ("tokendealer --%", Refusal::Character),
    ("tokendealer run --% %PATH%", Refusal::Character),
    ("--% tokendealer", Refusal::Character),
    // The same token in single quotes, which PowerShell acts on as well.
    ("tokendealer '--%'", Refusal::StopParsing),
    ("tokendealer run '--%' %PATH%", Refusal::StopParsing),
    ("tokendealer run -- '--%'", Refusal::StopParsing),
    // Typographic quotes, in a quoted word and outside.
    ("tokendealer run -- 'a\u{2019}; whoami; #'", Refusal::Quote),
    ("tokendealer run -- 'a\u{2018}; whoami; #'", Refusal::Quote),
    ("tokendealer run -- 'a\u{201a}b'", Refusal::Quote),
    ("tokendealer run -- 'a\u{201b}b'", Refusal::Quote),
    ("tokendealer run -- a\u{2019}b", Refusal::Character),
    ("tokendealer run -- \u{2018}a\u{2019}", Refusal::Character),
    ("tokendealer run -- \u{201c}a\u{201d}", Refusal::Character),
    ("tokendealer run -- \u{201e}a", Refusal::Character),
    // Other non-ASCII characters.
    ("tokendealer run -- caf\u{e9}", Refusal::Character),
    ("tokendealer\u{a0}run", Refusal::Character),
    ("tokendealer\u{2028}run", Refusal::Character),
    // Patterns, in any word.
    ("tokendealer run -- *.rs", Refusal::Character),
    ("tokendealer run -- a?", Refusal::Character),
    ("tokendealer run -- [ab]", Refusal::Character),
    ("tokendealer run -- a]", Refusal::Character),
    ("tokendealer run -- {a,b}", Refusal::Character),
    ("tokendealer run -- }", Refusal::Character),
    ("tokendealer run -- ~", Refusal::Character),
    ("tokendealer run -- ~/x", Refusal::Character),
    ("*okendealer run", Refusal::Character),
    ("tokendeal?r run", Refusal::Character),
    ("[t]okendealer run", Refusal::Character),
    ("{tokendealer,rm} run", Refusal::Character),
    ("~/bin/tokendealer run", Refusal::Character),
    // Characters of PowerShell and `cmd`.
    ("tokendealer run -- @x", Refusal::Character),
    ("tokendealer run -- @(x)", Refusal::Character),
    ("tokendealer run -- 100%", Refusal::Character),
    ("tokendealer run -- %PATH%", Refusal::Character),
    ("tokendealer run -- a,b", Refusal::Character),
    ("tokendealer run -- a^b", Refusal::Character),
    ("tokendealer run -- !x", Refusal::Character),
    // Double quotes anywhere.
    ("tokendealer run -- \"task\"", Refusal::DoubleQuote),
    ("tokendealer run -- \"\"", Refusal::DoubleQuote),
    ("tokendealer run -- a\"b\"", Refusal::DoubleQuote),
    ("tokendealer run -- \"a", Refusal::DoubleQuote),
    ("\"tokendealer\" run", Refusal::DoubleQuote),
    // A quote that is not closed, or that touches something.
    ("tokendealer run -- 'unclosed", Refusal::Unterminated),
    ("tokendealer '", Refusal::Unterminated),
    ("tokendealer 'a\nb", Refusal::Unterminated),
    ("tokendealer 'it''s'", Refusal::Glued),
    ("tokendealer 'a''b'", Refusal::Glued),
    ("tokendealer 'a'b", Refusal::Glued),
    ("tokendealer a'b'", Refusal::Glued),
    ("tokendealer a'b", Refusal::Glued),
    ("tokendealer 'it's fine'", Refusal::Glued),
    // A quoted program name.
    ("'tokendealer' run", Refusal::QuotedProgram),
    ("'/opt/a b/tokendealer' run", Refusal::QuotedProgram),
    ("''", Refusal::QuotedProgram),
    ("  'tokendealer'", Refusal::QuotedProgram),
];

#[test]
fn everything_outside_the_grammar_is_refused_with_its_reason() {
    for &(command, reason) in REFUSED {
        assert_eq!(plain_words(command), Err(reason), "{command:?}");
    }
}

#[test]
fn every_ascii_character_outside_the_plain_set_is_refused_in_an_unquoted_word() {
    for byte in 0u8..=127 {
        let c = char::from(byte);
        if c == ' ' || c == '\t' {
            continue;
        }
        let command = format!("tokendealer a{c}b");
        let plain = c.is_ascii_alphanumeric() || PLAIN_PUNCTUATION.contains(&c);
        assert_eq!(plain_words(&command).is_ok(), plain, "{c:?}");
    }
}

#[test]
fn a_quoted_word_that_only_contains_part_of_the_token_is_a_plain_word() {
    for word in ["--%x", "x--%", "-- %", "--"] {
        let command = format!("tokendealer run -- '{word}'");
        assert_eq!(plain_words(&command).map(|w| w.len()), Ok(4), "{word}");
    }
}

#[test]
fn every_unquoted_plain_character_is_accepted_in_any_word() {
    for word in ["a", "-", "--", "-x", "a=b", "a+b", "a:b", "./x", "_", "9"] {
        let command = format!("tokendealer {word}");
        assert_eq!(
            plain_words(&command),
            Ok(vec!["tokendealer".into(), word.into()])
        );
    }
}

#[test]
fn a_refusal_in_the_last_word_is_not_missed_for_a_good_first_one() {
    assert_eq!(
        plain_words("tokendealer run -- ok 'fine' fine ; rm x"),
        Err(Refusal::Character)
    );
}

#[test]
fn every_reason_has_words_that_quote_nothing() {
    let reasons = [
        Refusal::Character,
        Refusal::DoubleQuote,
        Refusal::Control,
        Refusal::Quote,
        Refusal::Glued,
        Refusal::Unterminated,
        Refusal::QuotedProgram,
        Refusal::StopParsing,
    ];
    for reason in reasons {
        let text = reason.to_string();
        assert!(!text.is_empty() && !text.contains('\n'), "{text:?}");
    }
}
