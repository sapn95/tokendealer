//! Percentages, one-pot summaries and the one rule for what is printable.

use super::*;

#[test]
fn bidi_controls_and_zero_width_characters_are_written_as_spaces() {
    let hidden = [
        '\u{202a}',
        '\u{202b}',
        '\u{202c}',
        '\u{202d}',
        '\u{202e}',
        '\u{2066}',
        '\u{2067}',
        '\u{2068}',
        '\u{2069}',
        '\u{200b}',
        '\u{200c}',
        '\u{200d}',
        '\u{2060}',
        '\u{feff}',
        '\u{200e}',
        '\u{200f}',
        '\u{061c}',
        '\u{00ad}',
        '\u{2061}',
        '\u{2064}',
        '\u{206a}',
        '\u{206f}',
        '\u{180e}',
        '\u{3164}',
        '\u{fff9}',
        '\u{fffb}',
        '\u{e0000}',
        '\u{e0041}',
        '\u{e007f}',
    ];
    for c in hidden {
        assert_eq!(printable(&format!("a{c}b")), "a b", "{:04x}", u32::from(c));
    }
    assert_eq!(printable("rëpo \u{2014} ok"), "rëpo \u{2014} ok");
}

// percent

#[test]
fn nothing_is_zero_percent() {
    assert_eq!(percent(0.0), "0%");
}

#[test]
fn a_share_below_half_a_percent_rounds_down() {
    assert_eq!(percent(0.004), "0%");
    assert_eq!(percent(0.984), "98%");
}

#[test]
fn a_share_of_half_a_percent_rounds_up() {
    assert_eq!(percent(0.005), "1%");
}

#[test]
fn everything_is_a_hundred_percent() {
    assert_eq!(percent(1.0), "100%");
}

#[test]
fn a_share_above_one_is_a_hundred_percent() {
    assert_eq!(percent(1.7), "100%");
    assert_eq!(percent(f64::INFINITY), "100%");
}

#[test]
fn a_negative_share_is_zero_percent() {
    assert_eq!(percent(-0.3), "0%");
    assert_eq!(percent(-0.0), "0%");
}

#[test]
fn a_share_that_is_not_a_number_is_zero_percent() {
    assert_eq!(percent(f64::NAN), "0%");
}

// pot_summary

#[test]
fn a_pot_with_quota_says_what_is_left_and_when_it_resets() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let entry = ready(&kiro, 0.984, 3 * DAY + 2 * HOUR, "");
    assert_eq!(
        pot_summary(&entry, NOW),
        "kiro-work (98% left, resets in 3d 2h)"
    );
}

#[test]
fn a_pot_at_its_reserve_says_what_is_left_and_that_it_is_the_reserve() {
    let kiro = Pot {
        reserve_percent: 5,
        ..pot("kiro-work", ClientKind::Kiro)
    };
    let entry = Ranked {
        resets_at: None,
        ..reserved(&kiro, 0.05, 0)
    };
    assert_eq!(pot_summary(&entry, NOW), "kiro-work (5% left, reserve)");
}

#[test]
fn a_pot_at_its_reserve_still_says_when_it_resets() {
    let kiro = Pot {
        reserve_percent: 5,
        ..pot("kiro-work", ClientKind::Kiro)
    };
    let entry = reserved(&kiro, 0.03, 3 * DAY + 2 * HOUR);
    assert_eq!(
        pot_summary(&entry, NOW),
        "kiro-work (3% left, reserve, resets in 3d 2h)"
    );
}

#[test]
fn a_metered_pot_without_quota_says_metered() {
    let claude = metered("claude-work", ClientKind::ClaudeCode);
    let entry = unknown(&claude, "");
    assert_eq!(pot_summary(&entry, NOW), "claude-work (metered)");
}

#[test]
fn a_flat_pot_without_a_reading_says_nothing_known_yet() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let entry = unknown(&copilot, "");
    assert_eq!(pot_summary(&entry, NOW), "copilot-work (nothing known yet)");
}

#[test]
fn an_exhausted_pot_says_empty_and_when_it_resets() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let entry = exhausted(&kiro, 3 * DAY + 2 * HOUR);
    assert_eq!(
        pot_summary(&entry, NOW),
        "kiro-work (empty, resets in 3d 2h)"
    );
}

#[test]
fn a_reset_that_is_not_in_the_future_is_not_mentioned() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let entry = ready(&kiro, 0.5, 0, "");
    assert_eq!(pot_summary(&entry, NOW), "kiro-work (50% left)");
}

#[test]
fn a_line_separator_is_made_a_space_like_a_control_character() {
    assert_eq!(printable("a\u{2028}b\u{2029}c\nd\u{1b}e"), "a b c d e");
}
