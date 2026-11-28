use super::*;

#[test]
fn coloured_output_becomes_plain_text() {
    let coloured = "\u{1b}[38;5;141mCredits\u{1b}[0m (199.37 of 10000 covered in plan), 2.0%\r\n";
    assert_eq!(
        strip_ansi(coloured),
        "Credits (199.37 of 10000 covered in plan), 2.0%\n"
    );
}

#[test]
fn cursor_movement_and_erasing_are_removed() {
    let spinner = "\u{1b}[?25l\u{1b}[2K\u{1b}[1GLoading usage\u{1b}[1A\u{1b}[?25h";
    assert_eq!(strip_ansi(spinner), "Loading usage");
}

#[test]
fn a_title_sequence_ended_by_bel_is_removed() {
    let titled = "\u{1b}]0;Example title\u{7}5 hours left";
    assert_eq!(strip_ansi(titled), "5 hours left");
}

#[test]
fn a_link_sequence_ended_by_escape_backslash_is_removed() {
    let linked = "see \u{1b}]8;;https://example.com/usage\u{1b}\\Usage\u{1b}]8;;\u{1b}\\ for more";
    assert_eq!(strip_ansi(linked), "see Usage for more");
}

#[test]
fn two_character_escapes_are_removed() {
    assert_eq!(strip_ansi("\u{1b}7saved\u{1b}8\u{1b}c"), "saved");
}

#[test]
fn an_escape_with_an_intermediate_character_is_removed_whole() {
    // What `tput sgr0` prints: back to the ASCII set, then colours off.
    assert_eq!(strip_ansi("Plan\u{1b}(B\u{1b}[m: Example"), "Plan: Example");
}

#[test]
fn carriage_returns_are_removed_and_other_controls_stay() {
    assert_eq!(strip_ansi("a\r\nb\rc\td\u{7}\n"), "a\nbc\td\u{7}\n");
}

#[test]
fn text_that_is_not_ascii_stays() {
    let text = "\u{1b}[1mBüro\u{1b}[0m – 20 % übrig ✓ 残り";
    assert_eq!(strip_ansi(text), "Büro – 20 % übrig ✓ 残り");
}

#[test]
fn text_without_escapes_is_left_alone() {
    let text = "[plan] 12 of 50 requests; resets ~14:00 (UTC)\n";
    assert_eq!(strip_ansi(text), text);
}

#[test]
fn a_colour_code_that_breaks_off_does_not_take_the_next_line_with_it() {
    assert_eq!(strip_ansi("\u{1b}[31\nnext line"), "\nnext line");
    assert_eq!(strip_ansi("\u{1b}[31\u{1b}[0mtext"), "text");
    assert_eq!(strip_ansi("text\u{1b}"), "text");
}

#[test]
fn a_device_control_string_is_removed_up_to_its_end() {
    // `ESC P` opens a string whose text is for the terminal. It is not a
    // two-character escape that lets the rest through.
    assert_eq!(strip_ansi("\u{1b}P1$r0m\u{1b}\\OK"), "OK");
}

#[test]
fn the_other_control_strings_are_removed_up_to_their_end() {
    for opener in ['X', '^', '_'] {
        let text = format!("a\u{1b}{opener}hidden\u{1b}\\b");
        assert_eq!(strip_ansi(&text), "ab", "{opener}");
    }
}

#[test]
fn a_bel_does_not_end_a_control_string() {
    assert_eq!(strip_ansi("a\u{1b}Phid\u{7}den\u{1b}\\b"), "ab");
}

#[test]
fn a_control_string_without_an_end_takes_the_rest_of_the_text() {
    assert_eq!(strip_ansi("a\u{1b}_hidden for good"), "a");
}

#[test]
fn a_letter_after_an_intermediate_character_is_a_final_character() {
    // `ESC ( X` selects a character set; the `X` is not a string opener.
    assert_eq!(strip_ansi("a\u{1b}(Xb\u{1b}(Pc"), "abc");
}
