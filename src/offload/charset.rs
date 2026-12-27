//! The character gate of the scan: which characters a task may hold at all.
//!
//! Look-alike letters from other scripts, full-width forms, zero-width and
//! direction marks can split or disguise a word so that no rule sees it. A
//! normalisation library would have to know them all; refusing every
//! character outside a small set needs to know none of them. The cost is
//! that a task in another script cannot be offloaded and is done where it
//! was asked.

/// Characters outside ASCII and the Latin letters with diacritics that a
/// task may still hold: typographic dashes and quotes, the ellipsis, the euro
/// sign, an arrow and two comparison signs.
const EXTRA: [char; 12] = [
    '\u{2013}', '\u{2014}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2026}', '\u{20AC}',
    '\u{2022}', '\u{2192}', '\u{2264}', '\u{2265}',
];

/// Whether a task may hold `c`: printable ASCII, a line feed, a carriage
/// return or a tab; the Latin-1 punctuation and letters from U+00A1 on,
/// without the soft hyphen; Latin Extended-A and -B (to U+024F); and the few
/// characters of [`EXTRA`]. No-break spaces, every control, format,
/// direction and zero-width character and every other script are refused.
pub(super) fn allowed(c: char) -> bool {
    matches!(c, ' '..='~' | '\n' | '\r' | '\t')
        || (('\u{00A1}'..='\u{024F}').contains(&c) && c != '\u{00AD}')
        || EXTRA.contains(&c)
}

/// How many characters of `text` are not [`allowed`].
pub(super) fn refused(text: &str) -> usize {
    text.chars().filter(|c| !allowed(*c)).count()
}
