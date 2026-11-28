
use super::*;
use crate::clients::ClientKind;
use crate::profile::Source;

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

/// The moment every test looks at the pots.
const NOW: Unix = 1_800_000_000;
/// An hour in seconds.
const HOUR: i64 = 3_600;
/// A day in seconds.
const DAY: i64 = 24 * HOUR;

/// A flat-rate pot of one profile with nothing special about it.
fn pot_of(profile: &str, id: &str, client: ClientKind) -> Pot {
    Pot {
        id: id.to_string(),
        client,
        profiles: vec![profile.to_string()],
        label: None,
        cost: Cost::Flat,
        priority: 0,
        reserve_percent: 0,
        limit: None,
        home: None,
        when_env: BTreeMap::new(),
        env: BTreeMap::new(),
        env_pass: Vec::new(),
        args: Vec::new(),
        read_tools: Vec::new(),
        executor: true,
        require: Vec::new(),
    }
}

/// A flat-rate pot of the `work` profile.
fn pot(id: &str, client: ClientKind) -> Pot {
    pot_of("work", id, client)
}

/// A flat-rate pot of the `private` profile.
fn private_pot(id: &str, client: ClientKind) -> Pot {
    pot_of("private", id, client)
}

/// A pot that bills every use.
fn metered(id: &str, client: ClientKind) -> Pot {
    Pot {
        cost: Cost::Metered,
        ..pot(id, client)
    }
}

/// A pot that can take work, with a share left and a reset after `resets_in`.
fn ready<'a>(pot: &'a Pot, left: f64, resets_in: i64, reason: &str) -> Ranked<'a> {
    Ranked {
        pot,
        state: State::Ready,
        left: Some(left),
        pressure: Some(1.5),
        resets_at: Some(NOW + resets_in),
        reason: reason.to_string(),
    }
}

/// A pot nothing is known about.
fn unknown<'a>(pot: &'a Pot, reason: &str) -> Ranked<'a> {
    Ranked {
        pot,
        state: State::Unknown,
        left: None,
        pressure: None,
        resets_at: None,
        reason: reason.to_string(),
    }
}

/// A pot with nothing left until a reset after `resets_in`.
fn exhausted<'a>(pot: &'a Pot, resets_in: i64) -> Ranked<'a> {
    Ranked {
        state: State::Exhausted,
        ..ready(pot, 0.0, resets_in, "nothing left")
    }
}

/// A pot that is down to its reserve, with a reset after `resets_in`.
fn reserved<'a>(pot: &'a Pot, left: f64, resets_in: i64) -> Ranked<'a> {
    Ranked {
        state: State::Reserved,
        ..ready(pot, left, resets_in, "only the reserve is left")
    }
}

/// The `work` profile, chosen because a remote matched a rule.
fn work() -> Resolved {
    Resolved {
        profile: "work".to_string(),
        source: Source::Remote {
            pattern: "git.example.com/*".to_string(),
            remote: "git.example.com/team/repo".to_string(),
        },
    }
}

/// The `private` profile, chosen because the directory matched a rule.
fn private() -> Resolved {
    Resolved {
        profile: "private".to_string(),
        source: Source::Path {
            pattern: "~/private/*".to_string(),
        },
    }
}

/// A window as Claude Code reports one: a share and a reset, no amounts.
fn window(name: &str, used: f64, resets_in: i64, length_secs: i64) -> Window {
    Window {
        name: name.to_string(),
        used,
        resets_at: Some(NOW + resets_in),
        length_secs: Some(length_secs),
        detail: None,
    }
}

/// A month of credits that resets after `resets_in`, with the amounts
/// behind the share spelled out the way an adapter does.
fn credits(used: f64, limit: f64, resets_in: i64) -> Window {
    Window {
        detail: Some(format!("{used} of {limit} credits")),
        ..window("month", used / limit, resets_in, 30 * DAY)
    }
}

/// The client's own count for a pot, taken a minute ago.
fn reading(pot: &Pot, windows: Vec<Window>) -> Reading {
    Reading {
        pot: pot.id.clone(),
        observed_at: NOW - 60,
        source: "claude-statusline".to_string(),
        estimate: false,
        windows,
        note: None,
    }
}

/// An estimate for a pot from its session logs, taken a minute ago.
fn estimate(pot: &Pot, windows: Vec<Window>) -> Reading {
    Reading {
        source: "kiro-sessions".to_string(),
        estimate: true,
        ..reading(pot, windows)
    }
}

/// Readings the way the callers hand them over: by pot id.
fn by_pot<const N: usize>(readings: [Reading; N]) -> BTreeMap<String, Reading> {
    readings
        .into_iter()
        .map(|reading| (reading.pot.clone(), reading))
        .collect()
}

/// No readings at all.
fn none() -> BTreeMap<String, Reading> {
    BTreeMap::new()
}

/// The cells of one row of a status table. Cells stand at least two spaces
/// apart, and none of the fixtures holds two spaces in a row.
fn cells(row: &str) -> Vec<&str> {
    let cells = row.split(GAP).map(str::trim);
    cells.filter(|cell| !cell.is_empty()).collect()
}

/// The cells of the last row of a status table.
fn last_row(table: &str) -> Vec<&str> {
    let row = table.lines().last().unwrap();
    cells(row)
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
    let shown = status(Some(&work()), Some(&claude), false, &ranked, &none(), NOW);
    assert_eq!(shown, expected);
}

#[test]
fn the_first_line_says_when_no_profile_is_set() {
    let shown = status(None, None, false, &[], &none(), NOW);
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
    let shown = status(Some(&work()), None, false, &[], &none(), NOW);
    assert_eq!(shown, expected);
}

#[test]
fn only_the_sessions_own_pot_is_marked_with_a_star() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let ranked = [unknown(&kiro, ""), unknown(&copilot, "")];
    let shown = status(None, Some(&copilot), false, &ranked, &none(), NOW);
    let starred: Vec<&str> = shown.lines().filter(|line| line.contains('*')).collect();
    assert_eq!(starred, ["2  copilot-work*  copilot  -     -"]);
}

#[test]
fn the_own_pot_is_marked_with_a_star_and_a_bang_when_its_profile_does_not_fit() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let ranked = [unknown(&kiro, ""), unknown(&claude, "")];
    let shown = status(Some(&work()), Some(&claude), true, &ranked, &none(), NOW);
    let rows = shown.lines().skip(2);
    let marked: Vec<&str> = rows.filter(|row| row.contains('*')).collect();
    assert_eq!(marked, ["2  claude-private*!  claude-code  -     -"]);
}

#[test]
fn what_is_not_known_about_a_pot_is_shown_as_a_dash() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let ranked = [unknown(&copilot, "no reading yet")];
    let shown = status(None, None, false, &ranked, &none(), NOW);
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
    let shown = status(None, None, false, &ranked, &none(), NOW);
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
    let shown = status(Some(&work()), None, false, &ranked, &none(), NOW);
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
    let shown = status(None, None, false, &[unknown(&kiro, "")], &none(), NOW);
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
    let shown = status(Some(&resolved), None, false, &[], &none(), NOW);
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
    let shown = status(None, None, false, &ranked, &readings, NOW);
    assert_eq!(last_row(&shown).get(3), Some(&"~98%"));
}

#[test]
fn what_is_left_gets_no_tilde_when_the_client_counted_itself() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let ranked = [ready(&claude, 0.66, DAY, "66% left, resets in 1d")];
    let readings = by_pot([reading(&claude, vec![window("7d", 0.34, DAY, 7 * DAY)])]);
    let shown = status(None, None, false, &ranked, &readings, NOW);
    assert_eq!(last_row(&shown).get(3), Some(&"66%"));
}

#[test]
fn an_unknown_share_stays_a_dash_when_the_reading_is_an_estimate() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [unknown(&kiro, "nothing known yet")];
    let readings = by_pot([estimate(&kiro, Vec::new())]);
    let shown = status(None, None, false, &ranked, &readings, NOW);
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
    let shown = status(None, None, false, &ranked, &readings, NOW);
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
    let shown = status(None, None, false, &ranked, &by_pot([noted]), NOW);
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
    let shown = status(None, None, false, &ranked, &readings, NOW);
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
    let shown = status(None, None, false, &ranked, &by_pot([noted]), NOW);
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
    let shown = status(None, None, false, &ranked, &readings, NOW);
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
    let shown = status(None, None, false, &ranked, &by_pot([old]), NOW);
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
    let shown = status(None, None, false, &ranked, &by_pot([recent]), NOW);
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
    let shown = status(None, None, false, &ranked, &by_pot([old]), NOW);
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
    let shown = status(None, None, false, &ranked, &by_pot([old]), NOW);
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
    let shown = status(None, None, false, &ranked, &by_pot([noted]), NOW);
    assert_eq!(shown.lines().count(), 3, "{shown:?}");
    assert_eq!(
        last_row(&shown).last(),
        Some(&"nothing known yet; limit unknown [2J")
    );
}

// status_json

#[test]
fn the_json_status_holds_the_profile_the_own_pot_and_every_pot_in_order() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let claude = metered("claude-work", ClientKind::ClaudeCode);
    let reset = NOW + DAY;
    let month = credits(2_500.0, 10_000.0, DAY);
    let ranked = [
        ready(&kiro, month.left(NOW), DAY, "would expire unused"),
        unknown(&claude, "billed per use"),
    ];
    let readings = by_pot([estimate(&kiro, vec![month.clone()])]);
    let expected = json!({
        "profile": {
            "name": "work",
            "because": "remote git.example.com/team/repo matches git.example.com/*",
        },
        "own_pot": "claude-work",
        "mismatch": false,
        "pots": [
            {
                "id": "kiro-work",
                "label": null,
                "client": "kiro",
                "state": "ready",
                "cost": "flat",
                "left": 0.75,
                "pressure": 1.5,
                "resets_at": reset,
                "reason": "would expire unused",
                "observed_at": NOW - 60,
                "estimate": true,
                "source": "kiro-sessions",
                "note": null,
                "windows": [{ "name": "month", "used": month.used, "resets_at": reset }],
            },
            {
                "id": "claude-work",
                "label": null,
                "client": "claude-code",
                "state": "unknown",
                "cost": "metered",
                "left": null,
                "pressure": null,
                "resets_at": null,
                "reason": "billed per use",
                "observed_at": null,
                "estimate": null,
                "source": null,
                "note": null,
                "windows": [],
            },
        ],
    });
    let value = status_json(Some(&work()), Some(&claude), false, &ranked, &readings);
    assert_eq!(value, expected);
}

#[test]
fn a_mismatch_is_stated_at_the_top_of_the_json_status() {
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let ranked = [unknown(&claude, "")];
    let value = status_json(Some(&work()), Some(&claude), true, &ranked, &none());
    assert_eq!(value["mismatch"], Value::Bool(true));
}

#[test]
fn unknown_numbers_are_null_in_json() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let value = status_json(None, None, false, &[unknown(&copilot, "")], &none());
    for key in ["left", "pressure", "resets_at"] {
        assert_eq!(value["pots"][0].get(key), Some(&Value::Null), "{key}");
    }
}

#[test]
fn a_pot_without_a_reading_has_null_for_what_a_reading_would_say() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let value = status_json(None, None, false, &[unknown(&copilot, "")], &none());
    for key in ["observed_at", "estimate", "source", "note"] {
        assert_eq!(value["pots"][0].get(key), Some(&Value::Null), "{key}");
    }
}

#[test]
fn the_label_of_a_pot_is_part_of_the_json_status() {
    let labelled = Pot {
        label: Some("Kiro (Example team)".to_string()),
        ..pot("kiro-work", ClientKind::Kiro)
    };
    let value = status_json(None, None, false, &[unknown(&labelled, "")], &none());
    assert_eq!(
        value["pots"][0].get("label"),
        Some(&json!("Kiro (Example team)"))
    );
}

#[test]
fn a_pot_without_a_label_has_null_for_it_in_json() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let value = status_json(None, None, false, &[unknown(&copilot, "")], &none());
    assert_eq!(value["pots"][0].get("label"), Some(&Value::Null));
}

#[test]
fn a_line_separator_is_made_a_space_like_a_control_character() {
    assert_eq!(printable("a\u{2028}b\u{2029}c\nd\u{1b}e"), "a b c d e");
}

#[test]
fn a_pot_without_a_reading_has_an_empty_list_of_windows() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let value = status_json(None, None, false, &[unknown(&copilot, "")], &none());
    assert_eq!(value["pots"][0].get("windows"), Some(&json!([])));
}

#[test]
fn the_note_of_a_reading_is_part_of_the_json_status() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let noted = Reading {
        note: Some("199.4 credits used this month, limit unknown".to_string()),
        ..estimate(&kiro, Vec::new())
    };
    let ranked = [unknown(&kiro, "")];
    let value = status_json(None, None, false, &ranked, &by_pot([noted]));
    assert_eq!(
        value["pots"][0]["note"],
        "199.4 credits used this month, limit unknown"
    );
}

#[test]
fn every_window_of_a_reading_is_listed_with_name_use_and_reset() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let ranked = [ready(&claude, 0.39, 3 * DAY, "")];
    let windows = vec![
        window("5h", 0.34, 2 * HOUR, 5 * HOUR),
        Window {
            resets_at: None,
            ..window("7d", 0.61, 0, 7 * DAY)
        },
    ];
    let readings = by_pot([reading(&claude, windows)]);
    let value = status_json(None, None, false, &ranked, &readings);
    let expected = json!([
        { "name": "5h", "used": 0.34, "resets_at": NOW + 2 * HOUR },
        { "name": "7d", "used": 0.61, "resets_at": null },
    ]);
    assert_eq!(value["pots"][0]["windows"], expected);
}

#[test]
fn a_number_that_json_cannot_hold_is_null() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let entry = Ranked {
        pressure: Some(f64::NAN),
        ..ready(&kiro, 0.5, DAY, "")
    };
    let value = status_json(None, None, false, &[entry], &none());
    assert_eq!(value["pots"][0]["pressure"], Value::Null);
}

#[test]
fn no_profile_and_no_own_pot_are_null_in_json() {
    let expected = json!({
        "profile": null,
        "own_pot": null,
        "mismatch": false,
        "pots": [],
    });
    assert_eq!(status_json(None, None, false, &[], &none()), expected);
}

#[test]
fn the_keys_of_the_json_status_come_in_the_documented_order() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [unknown(&kiro, "")];
    let readings = by_pot([estimate(&kiro, vec![window("month", 0.5, DAY, 30 * DAY)])]);
    let text = status_json(None, None, false, &ranked, &readings).to_string();
    let expected = format!(
        concat!(
            r#"{{"profile":null,"own_pot":null,"mismatch":false,"pots":[{{"id":"kiro-work","#,
            r#""label":null,"#,
            r#""client":"kiro","state":"unknown","cost":"flat","left":null,"pressure":null,"#,
            r#""resets_at":null,"reason":"","observed_at":{observed},"estimate":true,"#,
            r#""source":"kiro-sessions","note":null,"#,
            r#""windows":[{{"name":"month","used":0.5,"resets_at":{reset}}}]}}]}}"#,
        ),
        observed = NOW - 60,
        reset = NOW + DAY,
    );
    assert_eq!(text, expected);
}

#[test]
fn every_state_has_its_own_name_in_json() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let states = [
        State::Ready,
        State::Unknown,
        State::Reserved,
        State::Exhausted,
    ];
    let ranked = states.map(|state| Ranked {
        state,
        ..unknown(&kiro, "")
    });
    let value = status_json(None, None, false, &ranked, &none());
    let names: Vec<&Value> = (0..states.len())
        .map(|at| &value["pots"][at]["state"])
        .collect();
    assert_eq!(names, ["ready", "unknown", "reserved", "exhausted"]);
}

// statusline

#[test]
fn the_status_line_reads_what_is_left_from_the_windows_of_the_reading() {
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let kiro = private_pot("kiro-private", ClientKind::Kiro);
    let windows = vec![
        window("5h", 0.34, 2 * HOUR, 5 * HOUR),
        window("7d", 0.61, 3 * DAY, 7 * DAY),
    ];
    let readings = by_pot([reading(&claude, windows)]);
    let ranked = [ready(&kiro, 0.98, DAY, ""), ready(&claude, 0.39, DAY, "")];
    let line = statusline(
        Some(&private()),
        Some(&claude),
        false,
        &ranked,
        &readings,
        NOW,
    );
    assert_eq!(
        line,
        "private | claude-private 5h 66% 7d 39% left | next kiro-private 98%"
    );
}

#[test]
fn the_status_line_shows_the_windows_of_the_own_pot_and_of_no_other() {
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let kiro = private_pot("kiro-private", ClientKind::Kiro);
    let readings = by_pot([
        reading(&claude, vec![window("5h", 0.34, 2 * HOUR, 5 * HOUR)]),
        estimate(&kiro, vec![window("month", 0.02, DAY, 30 * DAY)]),
    ]);
    let line = statusline(Some(&private()), Some(&kiro), false, &[], &readings, NOW);
    assert_eq!(line, "private | kiro-private month 98% left");
}

#[test]
fn the_status_line_with_everything_known_has_three_parts() {
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let kiro = private_pot("kiro-private", ClientKind::Kiro);
    let shares = [("5h", 0.66), ("7d", 0.39)];
    let ranked = [ready(&kiro, 0.98, DAY, ""), ready(&claude, 0.39, DAY, "")];
    let line = compose(Some(&private()), Some(&claude), &shares, false, &ranked);
    assert_eq!(
        line,
        "private | claude-private 5h 66% 7d 39% left | next kiro-private 98%"
    );
}

#[test]
fn a_mismatch_starts_the_status_line_with_a_warning_that_names_profile_and_pot() {
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let shares = [("5h", 0.66)];
    let ranked = [ready(&kiro, 0.98, DAY, "")];
    let line = compose(Some(&work()), Some(&claude), &shares, true, &ranked);
    assert_eq!(
        line,
        "!! work on claude-private | claude-private 5h 66% left | next kiro-work 98%"
    );
}

#[test]
fn a_mismatch_without_a_known_pot_warns_of_an_unknown_account() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [ready(&kiro, 0.98, DAY, "")];
    let line = statusline(Some(&work()), None, true, &ranked, &none(), NOW);
    assert_eq!(line, "!! work on an unknown account | next kiro-work 98%");
}

#[test]
fn the_status_line_names_the_second_usable_pot_too_and_no_third() {
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let bedrock = metered("claude-bedrock", ClientKind::ClaudeCode);
    let mut unknown = ready(&copilot, 0.5, DAY, "");
    unknown.left = None;
    let ranked = [
        ready(&kiro, 0.98, DAY, ""),
        ready(&claude, 0.66, DAY, ""),
        unknown,
        ready(&bedrock, 0.9, DAY, ""),
    ];
    let line = compose(Some(&work()), Some(&claude), &[], true, &ranked);
    assert_eq!(
        line,
        "!! work on claude-private | next kiro-work 98%, copilot-work"
    );
}

#[test]
fn the_second_pot_goes_before_the_line_is_cut() {
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let copilot = pot("copilot-work-long", ClientKind::Copilot);
    let shares = [("5h", 0.66)];
    let ranked = [ready(&kiro, 0.98, DAY, ""), ready(&copilot, 0.5, DAY, "")];
    let line = compose(Some(&work()), Some(&claude), &shares, true, &ranked);
    assert_eq!(
        line,
        "!! work on claude-private | claude-private 5h 66% left | next kiro-work 98%"
    );
}

#[test]
fn the_own_pot_is_shown_with_its_windows_even_when_it_is_the_best() {
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let shares = [("5h", 0.66)];
    let ranked = [ready(&claude, 0.66, DAY, "")];
    let line = compose(Some(&private()), Some(&claude), &shares, false, &ranked);
    assert_eq!(line, "private | claude-private 5h 66% left");
}

#[test]
fn the_status_line_shows_a_question_mark_when_no_profile_is_set() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [ready(&kiro, 0.98, DAY, "")];
    assert_eq!(
        statusline(None, None, false, &ranked, &none(), NOW),
        "? | next kiro-work 98%"
    );
}

#[test]
fn the_status_line_leaves_the_own_pot_out_without_a_reading() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [ready(&kiro, 0.98, DAY, ""), unknown(&claude, "")];
    let line = statusline(Some(&work()), Some(&claude), false, &ranked, &none(), NOW);
    assert_eq!(line, "work | next kiro-work 98%");
}

#[test]
fn the_status_line_leaves_the_own_pot_out_when_its_reading_has_no_windows() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let readings = by_pot([reading(&claude, Vec::new())]);
    let line = statusline(Some(&work()), Some(&claude), false, &[], &readings, NOW);
    assert_eq!(line, "work");
}

#[test]
fn the_status_line_names_no_next_pot_when_the_best_is_the_sessions_own() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [ready(&claude, 0.66, DAY, ""), ready(&kiro, 0.98, DAY, "")];
    let line = statusline(Some(&work()), Some(&claude), false, &ranked, &none(), NOW);
    assert_eq!(line, "work");
}

#[test]
fn the_status_line_names_no_next_pot_when_none_is_usable() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [exhausted(&kiro, DAY)];
    let line = statusline(Some(&work()), None, false, &ranked, &none(), NOW);
    assert_eq!(line, "work");
}

#[test]
fn the_next_pot_is_the_first_usable_one_not_the_first_one() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let ranked = [exhausted(&kiro, DAY), ready(&copilot, 0.5, DAY, "")];
    let line = statusline(Some(&work()), None, false, &ranked, &none(), NOW);
    assert_eq!(line, "work | next copilot-work 50%");
}

#[test]
fn a_next_pot_of_unknown_quota_is_named_without_a_percentage() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let ranked = [unknown(&copilot, "")];
    let line = statusline(Some(&work()), None, false, &ranked, &none(), NOW);
    assert_eq!(line, "work | next copilot-work");
}

#[test]
fn a_status_line_at_the_width_limit_is_kept_whole() {
    let text = "x".repeat(STATUSLINE_WIDTH);
    assert_eq!(one_line(&text), text);
}

#[test]
fn a_status_line_above_the_width_limit_is_cut_and_says_so() {
    let text = "x".repeat(STATUSLINE_WIDTH + 1);
    let expected = format!("{}…", "x".repeat(STATUSLINE_WIDTH - 1));
    assert_eq!(one_line(&text), expected);
}

#[test]
fn window_names_from_a_client_cannot_make_the_status_line_wider_than_the_limit() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let shares = [("a-window-name-from-a-client", 0.5); 4];
    let line = compose(Some(&work()), Some(&claude), &shares, false, &[]);
    let expected =
        "work | claude-work a-window-name-from-a-client 50% a-window-name-from-a-client …";
    assert_eq!(expected.chars().count(), STATUSLINE_WIDTH);
    assert_eq!(line, expected);
}

#[test]
fn a_window_name_from_a_client_cannot_break_the_status_line() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let shares = [("5h\n\u{1b}[2J", 0.66)];
    let line = compose(Some(&work()), Some(&claude), &shares, false, &[]);
    assert_eq!(line, "work | claude-work 5h  [2J 66% left");
}
