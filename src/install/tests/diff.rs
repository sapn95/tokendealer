//! The line diff.

use super::*;

#[test]
fn texts_that_do_not_differ_show_none_of_their_lines() {
    assert_eq!(diff("a\nb\n", "a\nb\n"), "  ...\n");
}

#[test]
fn two_empty_texts_have_an_empty_diff() {
    assert_eq!(diff("", ""), "");
}

#[test]
fn added_lines_start_with_a_plus() {
    assert_eq!(diff("a\n", "a\nb\nc\n"), "  a\n+ b\n+ c\n");
}

#[test]
fn a_text_that_was_empty_is_all_additions() {
    assert_eq!(diff("", "a\nb\n"), "+ a\n+ b\n");
}

#[test]
fn removed_lines_start_with_a_minus() {
    assert_eq!(diff("a\nb\nc\n", "c\n"), "- a\n- b\n  c\n");
}

#[test]
fn a_changed_line_is_removed_and_then_added() {
    assert_eq!(diff("a\nb\nc\n", "a\nx\nc\n"), "  a\n- b\n+ x\n  c\n");
}

#[test]
fn lines_that_only_moved_position_are_kept() {
    let shown = diff("x\na\nb\nc\n", "a\nb\nc\ny\n");
    assert_eq!(shown, "- x\n  a\n  b\n  c\n+ y\n");
}

#[test]
fn the_longest_common_part_is_kept_not_the_first_match() {
    // Keeping the first `a` would leave one common line; the longest
    // common part is the two lines `b` and `a`.
    let shown = diff("a\nb\na\n", "b\na\nc\n");
    assert_eq!(shown, "- a\n  b\n  a\n+ c\n");
}

#[test]
fn the_three_lines_before_a_change_are_shown_whole() {
    let lines = numbered(3);
    let old = lines.concat();
    let new = format!("{old}added\n");
    let expected = format!("{}+ added\n", marked("  ", &lines));
    assert_eq!(diff(&old, &new), expected);
}

#[test]
fn of_the_lines_before_a_change_only_the_last_three_are_shown() {
    let old = numbered(4).concat();
    let new = format!("{old}added\n");
    let expected = ["  ...\n", "  line 2\n  line 3\n  line 4\n", "+ added\n"];
    assert_eq!(diff(&old, &new), expected.concat());
}

#[test]
fn of_the_lines_after_a_change_only_the_first_three_are_shown() {
    let old = numbered(4).concat();
    let new = format!("added\n{old}");
    let expected = ["+ added\n", "  line 1\n  line 2\n  line 3\n", "  ...\n"];
    assert_eq!(diff(&old, &new), expected.concat());
}

/// Two texts that differ in one line, with `between` unchanged lines
/// after it and one more change behind those.
fn two_changes(between: usize) -> (String, String) {
    let lines = numbered(between).concat();
    (format!("old\n{lines}"), format!("new\n{lines}added\n"))
}

#[test]
fn six_unchanged_lines_between_two_changes_are_shown_whole() {
    let (old, new) = two_changes(6);
    let lines = marked("  ", &numbered(6));
    let expected = format!("- old\n+ new\n{lines}+ added\n");
    assert_eq!(diff(&old, &new), expected);
}

#[test]
fn seven_unchanged_lines_between_two_changes_are_shortened_to_three_and_three() {
    let (old, new) = two_changes(7);
    let expected = [
        "- old\n+ new\n",
        "  line 1\n  line 2\n  line 3\n",
        "  ...\n",
        "  line 5\n  line 6\n  line 7\n",
        "+ added\n",
    ];
    assert_eq!(diff(&old, &new), expected.concat());
}

#[test]
fn the_head_and_the_tail_of_a_text_are_context_of_nothing() {
    let lines = numbered(20);
    let (first, second) = lines.split_at(10);
    let old = format!("{}old\n{}", first.concat(), second.concat());
    let new = format!("{}new\n{}", first.concat(), second.concat());
    let expected = [
        "  ...\n  line 8\n  line 9\n  line 10\n",
        "- old\n+ new\n",
        "  line 11\n  line 12\n  line 13\n  ...\n",
    ];
    assert_eq!(diff(&old, &new), expected.concat());
}

#[test]
fn long_runs_of_changed_lines_are_never_shortened() {
    let lines = numbered(10);
    assert_eq!(diff(&lines.concat(), ""), marked("- ", &lines));
    assert_eq!(diff("", &lines.concat()), marked("+ ", &lines));
}

#[test]
fn a_final_newline_that_goes_missing_is_a_change() {
    let shown = diff("a\nb\n", "a\nb");
    assert_eq!(shown, "  a\n- b\n+ b\n\\ No newline at end of file\n");
}

#[test]
fn a_final_newline_that_is_added_is_a_change() {
    let shown = diff("a\nb", "a\nb\nc\n");
    assert_eq!(shown, "  a\n- b\n\\ No newline at end of file\n+ b\n+ c\n");
}

#[test]
fn a_last_line_without_a_newline_in_both_texts_is_unchanged() {
    let shown = diff("a\nb", "x\nb");
    assert_eq!(shown, "- a\n+ x\n  b\n\\ No newline at end of file\n");
}

#[test]
fn a_line_ending_that_changes_is_spelled_out() {
    assert_eq!(diff("a\r\nb\n", "a\nb\n"), "- a\\r\n+ a\n  b\n");
}

#[test]
fn an_escape_sequence_in_a_file_is_shown_not_sent_to_the_terminal() {
    assert_eq!(diff("", "\u{1b}[2Jx\ty\n"), "+ \\u{1b}[2Jx\ty\n");
}

#[test]
fn texts_at_the_size_limit_are_still_compared_line_by_line() {
    let lines = numbered(2000);
    assert_eq!(lines.len() * lines.len(), MAX_DIFF_CELLS);
    let text = lines.concat();
    // Compared line by line the texts are equal; above the limit every
    // line would show as removed and added.
    assert_eq!(diff(&text, &text), "  ...\n");
}

#[test]
fn texts_above_the_size_limit_are_shown_as_removed_and_added_in_whole() {
    let old = numbered(2001);
    let new = numbered(2000);
    assert!(old.len() * new.len() > MAX_DIFF_CELLS);
    let expected = format!("{}{}", marked("- ", &old), marked("+ ", &new));
    assert_eq!(diff(&old.concat(), &new.concat()), expected);
}

// preview
