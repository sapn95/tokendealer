//! The status table.

use super::*;

// status

#[test]
fn the_status_table_lists_the_pots_in_ranked_order_below_the_profile() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let claude = metered("claude-work", ClientKind::ClaudeCode);
    let ranked = [
        ready(&kiro, 0.98, 3 * DAY + 2 * HOUR, "would expire unused"),
        ready(&claude, 0.664, 2 * HOUR, "billed per use"),
    ];
    let expected = "\
profile: work (remote git.example.com/team/repo matches git.example.com/*)
#  pot           client       left  resets    note
1  kiro-work     kiro         98%   in 3d 2h  would expire unused
2  claude-work*  claude-code  66%   in 2h     billed per use
";
    let shown = status(
        Some(&work()),
        Some(&claude),
        false,
        &ranked,
        &none(),
        &no_spending(),
        NOW,
    );
    assert_eq!(shown, expected);
}

#[test]
fn the_first_line_says_when_no_profile_is_set() {
    let shown = status(None, None, false, &[], &none(), &no_spending(), NOW);
    let first = shown.lines().next().unwrap();
    assert_eq!(
        first,
        "profile: none set (pin one with `tokendealer profile set <name>`)"
    );
}

#[test]
fn without_pots_one_line_replaces_the_table() {
    let expected = "\
profile: work (remote git.example.com/team/repo matches git.example.com/*)
no pots to show
";
    let shown = status(
        Some(&work()),
        None,
        false,
        &[],
        &none(),
        &no_spending(),
        NOW,
    );
    assert_eq!(shown, expected);
}

#[test]
fn only_the_sessions_own_pot_is_marked_with_a_star() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let ranked = [unknown(&kiro, ""), unknown(&copilot, "")];
    let shown = status(
        None,
        Some(&copilot),
        false,
        &ranked,
        &none(),
        &no_spending(),
        NOW,
    );
    let starred: Vec<&str> = shown.lines().filter(|line| line.contains('*')).collect();
    assert_eq!(starred, ["2  copilot-work*  copilot  -     -"]);
}

#[test]
fn the_own_pot_is_marked_with_a_star_and_a_bang_when_its_profile_does_not_fit() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let ranked = [unknown(&kiro, ""), unknown(&claude, "")];
    let shown = status(
        Some(&work()),
        Some(&claude),
        true,
        &ranked,
        &none(),
        &no_spending(),
        NOW,
    );
    let rows = shown.lines().skip(2);
    let marked: Vec<&str> = rows.filter(|row| row.contains('*')).collect();
    assert_eq!(marked, ["2  claude-private*!  claude-code  -     -"]);
}

#[test]
fn what_is_not_known_about_a_pot_is_shown_as_a_dash() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let ranked = [unknown(&copilot, "no reading yet")];
    let shown = status(None, None, false, &ranked, &none(), &no_spending(), NOW);
    let row = shown.lines().last().unwrap();
    assert_eq!(
        row,
        "1  copilot-work  copilot  -     -       no reading yet"
    );
}

#[test]
fn a_reset_that_has_passed_is_shown_as_a_dash() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [ready(&kiro, 0.5, -HOUR, "")];
    let shown = status(None, None, false, &ranked, &none(), &no_spending(), NOW);
    let row = shown.lines().last().unwrap();
    assert_eq!(row, "1  kiro-work  kiro    50%   -");
}

#[test]
fn the_table_stays_aligned_when_a_pot_id_is_longer_than_the_header() {
    let long = pot("copilot-example-team-seat-2026", ClientKind::Copilot);
    let short = pot("k", ClientKind::Kiro);
    let ranked = [
        unknown(&long, "no reading yet"),
        ready(&short, 1.0, DAY, "would expire unused"),
    ];
    let shown = status(
        Some(&work()),
        None,
        false,
        &ranked,
        &none(),
        &no_spending(),
        NOW,
    );
    let expected = "\
profile: work (remote git.example.com/team/repo matches git.example.com/*)
#  pot                             client   left  resets  note
1  copilot-example-team-seat-2026  copilot  -     -       no reading yet
2  k                               kiro     100%  in 1d   would expire unused
";
    assert_eq!(shown, expected);
}

#[test]
fn no_line_of_the_table_ends_in_padding() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let shown = status(
        None,
        None,
        false,
        &[unknown(&kiro, "")],
        &none(),
        &no_spending(),
        NOW,
    );
    assert!(shown.lines().all(|line| line == line.trim_end()), "{shown}");
}

#[test]
fn a_control_character_in_a_remote_cannot_break_the_first_line() {
    let resolved = Resolved {
        profile: "work".to_string(),
        source: Source::Remote {
            pattern: "git.example.com/*".to_string(),
            remote: "git.example.com/a\nb\u{1b}[2J".to_string(),
        },
    };
    let shown = status(
        Some(&resolved),
        None,
        false,
        &[],
        &none(),
        &no_spending(),
        NOW,
    );
    let expected = "\
profile: work (remote git.example.com/a b [2J matches git.example.com/*)
no pots to show
";
    assert_eq!(shown, expected);
}

#[test]
fn what_is_left_gets_a_tilde_when_the_reading_is_an_estimate() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [ready(&kiro, 0.98, DAY, "98% left, resets in 1d")];
    let readings = by_pot([estimate(&kiro, vec![window("month", 0.02, DAY, 30 * DAY)])]);
    let shown = status(None, None, false, &ranked, &readings, &no_spending(), NOW);
    assert_eq!(last_row(&shown).get(3), Some(&"~98%"));
}

#[test]
fn what_is_left_gets_no_tilde_when_the_client_counted_itself() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
    let readings = by_pot([reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])]);
    let shown = status(None, None, false, &ranked, &readings, &no_spending(), NOW);
    assert_eq!(last_row(&shown).get(3), Some(&"66%"));
}

#[test]
fn an_unknown_share_stays_a_dash_when_the_reading_is_an_estimate() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [unknown(&kiro, "nothing known yet")];
    let readings = by_pot([estimate(&kiro, Vec::new())]);
    let shown = status(None, None, false, &ranked, &readings, &no_spending(), NOW);
    assert_eq!(last_row(&shown).get(3), Some(&UNKNOWN));
}

#[test]
fn each_pot_is_shown_with_the_reading_filed_under_its_own_id() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let ranked = [ready(&kiro, 0.98, DAY, ""), ready(&claude, 0.66, DAY, "")];
    let readings = by_pot([
        reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)]),
        estimate(&kiro, vec![window("month", 0.02, DAY, 30 * DAY)]),
    ]);
    let shown = status(None, None, false, &ranked, &readings, &no_spending(), NOW);
    let rows = shown.lines().skip(2);
    let left: Vec<&str> = rows.filter_map(|row| cells(row).get(3).copied()).collect();
    assert_eq!(left, ["~98%", "66%"]);
}

#[test]
fn the_note_of_a_reading_follows_the_reason() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [unknown(&kiro, "nothing known yet")];
    let noted = Reading {
        note: Some("199.4 credits used this month, limit unknown".to_string()),
        ..estimate(&kiro, Vec::new())
    };
    let shown = status(
        None,
        None,
        false,
        &ranked,
        &by_pot([noted]),
        &no_spending(),
        NOW,
    );
    assert_eq!(
        last_row(&shown).last(),
        Some(&"nothing known yet; 199.4 credits used this month, limit unknown")
    );
}

#[test]
fn without_a_note_the_detail_of_the_binding_window_follows_the_reason() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let month = credits(199.4, 10_000.0, 3 * DAY);
    let expected = format!("would expire unused; {}", month.detail.as_deref().unwrap());
    let ranked = [ready(
        &kiro,
        month.left(NOW),
        3 * DAY,
        "would expire unused",
    )];
    // The five-hour window has more left, so the month is the binding one.
    let windows = vec![
        Window {
            detail: Some("not the binding window".to_string()),
            ..window("5h", 0.0, HOUR, 5 * HOUR)
        },
        month,
    ];
    let readings = by_pot([estimate(&kiro, windows)]);
    let shown = status(None, None, false, &ranked, &readings, &no_spending(), NOW);
    assert_eq!(last_row(&shown).last(), Some(&expected.as_str()));
}

#[test]
fn the_note_of_a_reading_is_shown_instead_of_the_detail_of_a_window() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [ready(&kiro, 0.98, DAY, "would expire unused")];
    let noted = Reading {
        note: Some("overage is switched on".to_string()),
        ..estimate(&kiro, vec![credits(199.4, 10_000.0, DAY)])
    };
    let shown = status(
        None,
        None,
        false,
        &ranked,
        &by_pot([noted]),
        &no_spending(),
        NOW,
    );
    assert_eq!(
        last_row(&shown).last(),
        Some(&"would expire unused; overage is switched on")
    );
}

#[test]
fn a_reading_without_note_and_detail_adds_nothing_to_the_reason() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
    let readings = by_pot([reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])]);
    let shown = status(None, None, false, &ranked, &readings, &no_spending(), NOW);
    assert_eq!(last_row(&shown).last(), Some(&"66% left, resets in 1d"));
}

#[test]
fn a_reading_older_than_an_hour_says_how_old_it_is() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
    let age = 3 * DAY + 2 * HOUR;
    let old = Reading {
        observed_at: NOW - age,
        ..reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])
    };
    let shown = status(
        None,
        None,
        false,
        &ranked,
        &by_pot([old]),
        &no_spending(),
        NOW,
    );
    let expected = format!(
        "66% left, resets in 1d; as of {} ago",
        time::human_duration(age)
    );
    assert_eq!(expected, "66% left, resets in 1d; as of 3d 2h ago");
    assert_eq!(last_row(&shown).last(), Some(&expected.as_str()));
}

#[test]
fn a_reading_of_exactly_an_hour_ago_does_not_say_its_age() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
    let recent = Reading {
        observed_at: NOW - HOUR,
        ..reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])
    };
    let shown = status(
        None,
        None,
        false,
        &ranked,
        &by_pot([recent]),
        &no_spending(),
        NOW,
    );
    assert_eq!(last_row(&shown).last(), Some(&"66% left, resets in 1d"));
}

#[test]
fn a_reading_one_second_older_than_an_hour_says_its_age() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
    let old = Reading {
        observed_at: NOW - HOUR - 1,
        ..reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])
    };
    let shown = status(
        None,
        None,
        false,
        &ranked,
        &by_pot([old]),
        &no_spending(),
        NOW,
    );
    assert_eq!(
        last_row(&shown).last(),
        Some(&"66% left, resets in 1d; as of 1h ago")
    );
}

#[test]
fn the_age_of_a_reading_comes_after_what_the_reading_says() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [unknown(&kiro, "nothing known yet")];
    let old = Reading {
        observed_at: NOW - 2 * HOUR,
        note: Some("limit unknown".to_string()),
        ..estimate(&kiro, Vec::new())
    };
    let shown = status(
        None,
        None,
        false,
        &ranked,
        &by_pot([old]),
        &no_spending(),
        NOW,
    );
    assert_eq!(
        last_row(&shown).last(),
        Some(&"nothing known yet; limit unknown; as of 2h ago")
    );
}

#[test]
fn a_control_character_in_the_note_of_a_reading_cannot_break_the_table() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [unknown(&kiro, "nothing known yet")];
    let noted = Reading {
        note: Some("limit\nunknown\u{1b}[2J".to_string()),
        ..estimate(&kiro, Vec::new())
    };
    let shown = status(
        None,
        None,
        false,
        &ranked,
        &by_pot([noted]),
        &no_spending(),
        NOW,
    );
    assert_eq!(shown.lines().count(), 3, "{shown:?}");
    assert_eq!(
        last_row(&shown).last(),
        Some(&"nothing known yet; limit unknown [2J")
    );
}

/// What a pot spends that has used more than half of its quota.
fn spending() -> BTreeMap<String, Spend> {
    let spend = Spend {
        unit: crate::config::Unit::Credits,
        today: 12.0,
        day_limit: Some(40.0),
        last_hour: 0.0,
        per_day: 20.0,
        running: 0,
        warning: Some(50),
    };
    BTreeMap::from([("copilot-work".to_string(), spend)])
}

#[test]
fn the_note_of_a_pot_ends_with_what_it_spends() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let ranked = [unknown(&copilot, "")];
    let text = status(None, None, false, &ranked, &none(), &spending(), NOW);
    let note = "WARNING: over 50% of the period used; today 12 of 40 credits; 20 a day so far";
    assert!(text.trim_end().ends_with(note), "{text}");
}

#[test]
fn the_json_status_has_the_spending_as_numbers() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let ranked = [unknown(&copilot, "")];
    let value = status_json(None, None, false, &ranked, &none(), &spending());
    let expected = json!({
        "unit": "credits",
        "today": 12.0,
        "day_limit": 40.0,
        "last_hour": 0.0,
        "per_day": 20.0,
        "running": 0,
        "warning": 50,
    });
    assert_eq!(value["pots"][0]["spend"], expected);
}
