//! The character gate and the views of a task.

use super::super::charset::{allowed, refused};
use super::super::views::Views;

#[test]
fn ascii_latin_letters_and_a_few_signs_are_allowed() {
    for c in [
        'a', '~', '\n', '\t', '\r', 'é', 'ß', 'Ł', '«', '–', '€', '→',
    ] {
        assert!(allowed(c), "{c:?}");
    }
}

#[test]
fn controls_format_characters_and_other_scripts_are_refused() {
    let refused_chars = [
        '\u{0}',
        '\u{7f}',
        '\u{a0}',
        '\u{ad}',
        '\u{200b}',
        '\u{202e}',
        '\u{2066}',
        '\u{e0041}',
        'а',
        'ο',
        'ａ',
        '中',
    ];
    for c in refused_chars {
        assert!(!allowed(c), "{c:?}");
    }
    assert_eq!(refused("a\u{200b}b\u{202e}c"), 2);
}

#[test]
fn the_lower_view_is_the_task_in_lower_case() {
    assert_eq!(Views::of("Hello World").lower, "hello world");
}

#[test]
fn percent_encoding_is_decoded_once() {
    let views = Views::of("git%2Eexample%2ecom and 100%");
    assert_eq!(views.decoded, "git.example.com and 100%");
}

#[test]
fn a_percent_sequence_that_is_not_utf8_leaves_the_text_as_it_is() {
    assert_eq!(Views::of("a%FFb").decoded, "a%ffb");
}

#[test]
fn html_entities_are_decoded() {
    let views = Views::of(
        "example&#46;com &#x2E; &amp; &lt;&gt;&quot;&apos;&period;&sol;&colon;&commat; &bogus; &#xZZ; & x",
    );
    assert_eq!(
        views.decoded,
        "example.com . & <>\"'./:@ &bogus; &#xzz; & x"
    );
}

#[test]
fn escapes_are_decoded() {
    let views = Views::of(r"example\u002ecom \u{2e} \x2e \q \u12");
    assert_eq!(views.decoded, r"example.com . . \q \u12");
}

#[test]
fn defanged_spellings_are_undone() {
    let views = Views::of("hxxps://example[.]com (dot) [at] x[:]y");
    assert_eq!(views.decoded, "https://example.com . @ x:y");
}

#[test]
fn base64_and_hex_runs_are_unpacked_when_they_spell_text() {
    // "git.example.com" in base64 and "example-team" in hex.
    let views = Views::of("a Z2l0LmV4YW1wbGUuY29t b 6578616d706c652d7465616d c");
    assert!(views.unpacked.contains("git.example.com"), "{views:?}");
    assert!(views.unpacked.contains("example-team"), "{views:?}");
}

#[test]
fn url_safe_base64_without_padding_is_unpacked() {
    // "example.com/a?b" in the URL alphabet.
    let views = Views::of("ZXhhbXBsZS5jb20vYT9i");
    assert_eq!(views.unpacked, "example.com/a?b");
}

#[test]
fn runs_that_spell_no_text_are_not_unpacked() {
    let views = Views::of("0011223344556677 ////////////////// short");
    assert_eq!(views.unpacked, "");
}

#[test]
fn the_squashed_view_keeps_letters_and_digits_only() {
    let views = Views::of("e x-a.m_p l e");
    assert_eq!(views.squashed, "example");
}

#[test]
fn the_plain_views_are_lower_decoded_and_unpacked() {
    let views = Views::of("A%2E");
    assert_eq!(views.plain(), ["a%2e", "a.", ""]);
}
