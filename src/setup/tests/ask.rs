//! The ways to answer a question, and the helpers built on them.

use std::io::Cursor;

use crate::setup::Defaults;
use crate::setup::Terminal;
use crate::setup::ask::{Ask, Choice, Scripted, choose, confirm, numbers, pick_many, text, words};

/// A terminal that reads these lines, with what it wrote kept.
fn terminal(input: &str) -> Terminal<Cursor<Vec<u8>>, Vec<u8>> {
    Terminal::new(Cursor::new(input.as_bytes().to_vec()), Vec::new())
}

/// What a terminal wrote, as text.
fn written(terminal: Terminal<Cursor<Vec<u8>>, Vec<u8>>) -> String {
    String::from_utf8(terminal.into_output()).unwrap()
}

#[test]
fn a_terminal_shows_the_default_in_brackets_and_takes_the_typed_answer() {
    let mut ask = terminal("  typed  \n");
    assert_eq!(ask.line("Name", "fallback"), "typed");
    assert_eq!(written(ask), "Name [fallback]: ");
}

#[test]
fn a_terminal_takes_the_default_on_enter_and_at_the_end_of_the_input() {
    let mut ask = terminal("\n");
    assert_eq!(ask.line("Name", "fallback"), "fallback");
    assert_eq!(ask.line("Name", "fallback"), "fallback");
}

#[test]
fn a_question_without_a_default_shows_no_brackets() {
    let mut ask = terminal("");
    assert_eq!(ask.line("More", ""), "");
    assert_eq!(written(ask), "More: ");
}

#[test]
fn a_terminal_says_a_text_on_a_line_of_its_own() {
    let mut ask = terminal("");
    ask.say("hello");
    ask.menu("  1) one");
    assert_eq!(written(ask), "hello\n  1) one\n");
}

#[test]
fn nobody_takes_every_default_and_keeps_the_explanations_to_itself() {
    let mut out = Vec::new();
    let mut ask = Defaults::new(&mut out);
    ask.say("found something");
    ask.menu("  1) a choice");
    assert_eq!(ask.line("Name", "fallback"), "fallback");
    assert_eq!(String::from_utf8(out).unwrap(), "found something\n");
}

#[test]
fn a_script_answers_in_order_and_then_with_the_defaults() {
    let mut ask = Scripted::new(&["one", ""]);
    assert_eq!(ask.line("A", "x"), "one");
    assert_eq!(ask.line("B", "y"), "y");
    assert_eq!(ask.line("C", "z"), "z");
    assert_eq!(ask.left(), 0);
    assert!(ask.said.contains("A [x]: "));
}

#[test]
fn a_text_is_asked_again_until_it_passes_and_the_reason_is_said() {
    let mut ask = Scripted::new(&["no", "yes"]);
    let check = |answer: &str| match answer {
        "yes" => Ok(()),
        _ => Err("say yes".to_string()),
    };
    assert_eq!(text(&mut ask, "Q", "d", check), "yes");
    assert!(ask.said.contains("  say yes\n"));
}

#[test]
fn yes_and_no_are_understood_in_any_case_and_a_muddle_is_asked_again() {
    let mut ask = Scripted::new(&["YES"]);
    assert!(confirm(&mut ask, "Go on", false));
    let mut ask = Scripted::new(&["maybe", "No"]);
    assert!(!confirm(&mut ask, "Go on", true));
    assert!(ask.said.contains("Answer y or n."));
    let mut ask = Scripted::new(&[]);
    assert!(confirm(&mut ask, "Go on", true));
    assert!(ask.said.contains("Go on (y/n) [y]: "));
    let mut ask = Scripted::new(&[]);
    assert!(!confirm(&mut ask, "Go on", false));
}

/// Three choices, the last one without an explanation.
fn options() -> Vec<Choice> {
    vec![
        Choice::new("ask", "asks"),
        Choice::new("block", "refuses"),
        Choice::new("ignore", ""),
    ]
}

#[test]
fn a_choice_is_picked_by_number_by_name_or_by_default() {
    for (answer, index) in [("2", 1), ("ignore", 2), ("", 0)] {
        let mut ask = Scripted::new(&[answer]);
        assert_eq!(choose(&mut ask, "Which?", &options(), 0), index, "{answer}");
    }
    let mut ask = Scripted::new(&[]);
    assert_eq!(choose(&mut ask, "Which?", &options(), 1), 1);
    assert!(ask.said.contains("  1) ask: asks\n"));
    assert!(ask.said.contains("  3) ignore\n"));
}

#[test]
fn a_choice_that_is_not_offered_is_asked_again() {
    let mut ask = Scripted::new(&["0", "9", "nope", "3"]);
    assert_eq!(choose(&mut ask, "Which?", &options(), 0), 2);
    assert!(ask.said.contains("Pick a number from 1 to 3."));
}

#[test]
fn a_default_beyond_the_choices_is_the_last_one() {
    let mut ask = Scripted::new(&[]);
    assert_eq!(choose(&mut ask, "Which?", &options(), 9), 2);
}

#[test]
fn several_items_are_picked_by_numbers_and_each_counts_once() {
    let items: Vec<String> = ["work", "private", "other"].map(String::from).to_vec();
    let mut ask = Scripted::new(&["3, 1 3"]);
    assert_eq!(pick_many(&mut ask, "Which?", &items, &[0]), [0, 2]);
    let mut ask = Scripted::new(&[]);
    assert_eq!(pick_many(&mut ask, "Which?", &items, &[1]), [1]);
    assert!(ask.said.contains("Numbers, separated by spaces [2]: "));
}

#[test]
fn a_pick_of_nothing_or_of_a_missing_item_is_asked_again() {
    let items: Vec<String> = ["work", "private"].map(String::from).to_vec();
    let mut ask = Scripted::new(&["0", "3", "x", ",", "2"]);
    assert_eq!(pick_many(&mut ask, "Which?", &items, &[0]), [1]);
    assert!(ask.said.contains("Give one or more numbers from 1 to 2."));
}

#[test]
fn numbers_are_sorted_and_a_word_that_is_none_voids_the_answer() {
    assert_eq!(numbers("2 1,1", 3), Some(vec![0, 1]));
    assert_eq!(numbers("", 3), Some(vec![]));
    assert_eq!(numbers("4", 3), None);
    assert_eq!(numbers("0", 3), None);
    assert_eq!(numbers("a", 3), None);
}

#[test]
fn words_are_split_at_spaces_and_commas() {
    assert_eq!(words(" a, b  c,,"), ["a", "b", "c"]);
    assert!(words("").is_empty());
}
