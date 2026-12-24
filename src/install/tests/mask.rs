//! Hiding the values that may be secrets.

use super::*;

#[test]
fn a_text_value_inside_an_env_object_is_hidden() {
    let shown = masked("{\"env\": {\"EXAMPLE_TOKEN\": \"Zebrafinch\"}}");
    assert_eq!(shown, "{\"env\": {\"EXAMPLE_TOKEN\": \"…\"}}");
}

#[test]
fn an_empty_text_inside_an_env_object_is_hidden_like_any_other() {
    assert_eq!(
        masked("{\"env\": {\"A\": \"\"}}"),
        "{\"env\": {\"A\": \"…\"}}"
    );
}

#[test]
fn a_value_inside_an_env_object_that_is_no_text_is_kept() {
    let text = "{\"env\": {\"A\": 1, \"B\": true, \"C\": null}}";
    assert_eq!(masked(text), text);
}

#[test]
fn a_text_deeper_inside_an_env_object_is_hidden() {
    let shown = masked("{\"env\": {\"A\": [\"Zebrafinch\", {\"B\": \"Zebrafinch\"}]}}");
    assert_eq!(shown, "{\"env\": {\"A\": [\"…\", {\"B\": \"…\"}]}}");
}

#[test]
fn a_text_behind_a_list_inside_an_env_object_is_still_hidden() {
    // The bracket that closes the list must not close the `env` object.
    let shown = masked("{\"env\": {\"A\": [\"Zebrafinch\"], \"B\": \"Zebrafinch\"}, \"c\": \"d\"}");
    assert_eq!(
        shown,
        "{\"env\": {\"A\": [\"…\"], \"B\": \"…\"}, \"c\": \"d\"}"
    );
}

#[test]
fn an_env_object_inside_another_member_is_hidden_as_well() {
    let shown = masked("{\"outer\": {\"env\": {\"A\": \"Zebrafinch\"}}}");
    assert_eq!(shown, "{\"outer\": {\"env\": {\"A\": \"…\"}}}");
}

#[test]
fn a_text_behind_an_env_object_is_kept() {
    let shown = masked("{\"env\": {\"A\": \"Zebrafinch\"}, \"model\": \"example-model\"}");
    assert_eq!(
        shown,
        "{\"env\": {\"A\": \"…\"}, \"model\": \"example-model\"}"
    );
}

#[test]
fn a_value_that_is_the_word_env_hides_nothing() {
    let text = "{\"kind\": \"env\", \"model\": {\"name\": \"example-model\"}}";
    assert_eq!(masked(text), text);
}

#[test]
fn a_list_named_env_is_no_env_object_and_is_kept() {
    let text = "{\"env\": [\"EXAMPLE=1\"]}";
    assert_eq!(masked(text), text);
}

#[test]
fn a_key_spelled_with_an_escape_is_still_env() {
    let shown = masked("{\"\\u0065nv\": {\"A\": \"Zebrafinch\"}}");
    assert_eq!(shown, "{\"\\u0065nv\": {\"A\": \"…\"}}");
}

#[test]
fn the_text_value_of_api_key_helper_is_hidden() {
    let shown = masked("{\"apiKeyHelper\": \"echo Zebrafinch\", \"model\": \"example\"}");
    assert_eq!(shown, "{\"apiKeyHelper\": \"…\", \"model\": \"example\"}");
}

#[test]
fn the_command_of_a_status_line_is_hidden_and_nothing_else_of_it() {
    let text = "{\"statusLine\": {\"type\": \"command\", \"command\": \"example --token Zebrafinch\", \
                    \"padding\": 0}, \"command\": \"example\", \"hooks\": {\"command\": \"x\"}}";
    let shown = masked(text);
    assert_eq!(
        shown,
        "{\"statusLine\": {\"type\": \"command\", \"command\": \"…\", \"padding\": 0}, \
             \"command\": \"example\", \"hooks\": {\"command\": \"x\"}}"
    );
}

#[test]
fn an_escaped_quote_does_not_end_a_hidden_value() {
    let shown = masked("{\"apiKeyHelper\": \"echo \\\"Zebrafinch\\\" x\"}");
    assert_eq!(shown, "{\"apiKeyHelper\": \"…\"}");
}

#[test]
fn a_hidden_value_that_never_ends_is_hidden_to_the_end() {
    let shown = masked("{\"apiKeyHelper\": \"Zebrafinch");
    assert_eq!(shown, "{\"apiKeyHelper\": \"…\"");
}

#[test]
fn hiding_keeps_every_line_of_a_text() {
    let text = settings_ending_in_env("example-statusline");
    assert_eq!(masked(&text).lines().count(), text.lines().count());
}

#[test]
fn a_line_break_inside_a_hidden_value_is_kept() {
    let shown = masked("{\"apiKeyHelper\": \"Zebra\nfinch\"}\n");
    assert_eq!(shown, "{\"apiKeyHelper\": \"…\"\n}\n");
}

#[test]
fn a_text_without_an_env_object_and_an_api_key_helper_is_kept_as_it_is() {
    let text = settings_with_values(2, "example-statusline").replace("\"env\"", "\"other\"");
    assert_eq!(masked(&text), text);
}

#[test]
fn a_text_that_is_not_json_is_kept_as_it_is() {
    let text = "#!/bin/sh\nprintf '%s\\n' \"example\" }]\n";
    assert_eq!(masked(text), text);
}

// shown_edits

#[test]
fn a_kept_line_that_the_old_text_hides_is_shown_hidden() {
    let edits = [(Mark::Keep, "same\n")];
    let shown = shown_edits(&edits, &["masked\n"], &["same\n"]);
    assert_eq!(shown, [(Mark::Keep, "masked\n")]);
}

#[test]
fn a_kept_line_that_the_new_text_hides_is_shown_hidden() {
    let edits = [(Mark::Keep, "same\n")];
    let shown = shown_edits(&edits, &["same\n"], &["masked\n"]);
    assert_eq!(shown, [(Mark::Keep, "masked\n")]);
}

#[test]
fn a_kept_line_that_both_texts_hide_differently_is_not_shown() {
    let edits = [(Mark::Keep, "a=1 b=2\n")];
    let shown = shown_edits(&edits, &["a=* b=2\n"], &["a=1 b=*\n"]);
    assert_eq!(shown, [(Mark::Keep, HIDDEN_LINE)]);
}

#[test]
fn a_kept_line_that_both_texts_hide_alike_is_shown_hidden() {
    let edits = [(Mark::Keep, "a=1\n")];
    let shown = shown_edits(&edits, &["a=*\n"], &["a=*\n"]);
    assert_eq!(shown, [(Mark::Keep, "a=*\n")]);
}

#[test]
fn a_line_without_a_masked_form_is_never_shown_as_the_file_has_it() {
    let edits = [(Mark::Remove, "Zebrafinch\n"), (Mark::Add, "Zebrafinch\n")];
    let shown = shown_edits(&edits, &[], &[]);
    let hidden = [(Mark::Remove, HIDDEN_LINE), (Mark::Add, HIDDEN_LINE)];
    assert_eq!(shown, hidden);
}

// apply
