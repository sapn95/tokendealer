//! The status line segment.

use super::*;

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
