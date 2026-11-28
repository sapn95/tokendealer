//! Settings files that cannot be written again without loss.

use super::*;

// install_plan: files that cannot be planned for

#[test]
fn a_settings_file_that_is_not_a_json_object_is_a_configuration_error() {
    for text in ["[]", "\"example\"", "", "{\"model\": ", "{} {}"] {
        for remove in [false, true] {
            let home = home_with(Some(text));
            config_error(plans(home.path(), remove));
        }
    }
}

#[test]
fn the_error_for_a_settings_file_names_the_file_and_does_not_quote_it() {
    for text in ["[\"Example content\"]", "{\"model\": Example content}"] {
        let home = home_with(Some(text));
        let message = config_error(plans(home.path(), false));
        let path = settings_path(home.path());
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(!message.contains("Example content"), "{message}");
    }
}

#[test]
fn a_settings_file_with_comments_is_refused_with_a_message_that_says_so() {
    let files = [
        "{\n  // Example content\n  \"model\": \"example-model\"\n}\n",
        "{\n  \"model\": /* Example content */ \"example-model\"\n}\n",
    ];
    for text in files {
        for remove in [false, true] {
            let home = home_with(Some(text));
            let message = config_error(plans(home.path(), remove));
            assert!(message.contains("JSON with comments"), "{message}");
            assert!(!message.contains("Example content"), "{message}");
        }
    }
}

#[test]
fn a_settings_file_with_a_trailing_comma_is_refused_with_a_message_that_says_so() {
    let files = [
        "{\n  \"model\": \"example-model\",\n}\n",
        "{\"permissions\": {\"allow\": [\"Bash(ls:*)\", ]}}",
    ];
    for text in files {
        let home = home_with(Some(text));
        let message = config_error(plans(home.path(), false));
        assert!(message.contains("a trailing comma"), "{message}");
    }
}

#[test]
fn slashes_and_commas_inside_a_text_are_neither_comment_nor_trailing_comma() {
    // Taken for a comment or a trailing comma, the texts would be cut,
    // and the file would be no object even without its one comment.
    let text = r#"{
  // Example content
  "EXAMPLE_URL": "https://example.com/a,]",
  "EXAMPLE_NOTE": "/* kept \" // kept, }"
}
"#;
    let home = home_with(Some(text));
    let message = config_error(plans(home.path(), false));
    assert!(message.contains("JSON with comments"), "{message}");
}

#[test]
fn a_line_comment_is_taken_out_up_to_its_line_break() {
    let text = "{ // Example content\n\"model\": 1 }";
    assert_eq!(without_comments(text), "{ \n\"model\": 1 }");
}

#[test]
fn a_block_comment_is_taken_out_with_its_two_ends() {
    let text = "{ /* Example\ncontent */\"model\": /**/ 1 }";
    assert_eq!(without_comments(text), "{ \"model\":  1 }");
}

#[test]
fn a_comma_in_front_of_a_closing_bracket_is_taken_out_and_no_other() {
    let text = "{\"allow\": [1, 2, ],\n\"model\": 1,\n}";
    let plain = "{\"allow\": [1, 2 ],\n\"model\": 1\n}";
    assert_eq!(without_trailing_commas(text), plain);
}

#[test]
fn a_file_that_is_no_json_without_its_comments_either_is_not_called_json_with_comments() {
    let home = home_with(Some("{\n  // Example content\n  \"model\": \n}\n"));
    let message = config_error(plans(home.path(), false));
    assert!(message.contains("does not hold a JSON object"), "{message}");
}

#[test]
fn a_comment_that_never_ends_is_not_a_file_that_can_be_called_json_with_comments() {
    let home = home_with(Some("{\"model\": \"example-model\"} /* Example content"));
    let message = config_error(plans(home.path(), false));
    assert!(message.contains("does not hold a JSON object"), "{message}");
}

#[test]
fn a_status_line_of_another_type_is_refused_and_not_overwritten() {
    let text = "{\"statusLine\": {\"type\": \"static\", \"text\": \"Example content\"}}";
    let home = home_with(Some(text));
    let message = config_error(plans(home.path(), false));
    assert!(message.contains("`statusLine`"), "{message}");
    assert!(!message.contains("Example content"), "{message}");
}

#[test]
fn removing_leaves_a_status_line_of_another_type_alone() {
    let before = "{\"statusLine\": {\"type\": \"static\", \"text\": \"Example content\"}}";
    let home = home_with(Some(before));
    assert_eq!(plan(home.path(), true).content, before);
}

#[test]
fn a_member_that_cannot_take_our_entries_is_a_configuration_error() {
    let files = [
        ("{\"hooks\": []}", "`hooks`"),
        (
            "{\"hooks\": {\"SessionStart\": {}}}",
            "`hooks.SessionStart`",
        ),
        (
            "{\"hooks\": {\"UserPromptSubmit\": \"example\"}}",
            "`hooks.UserPromptSubmit`",
        ),
        ("{\"statusLine\": \"example-status\"}", "`statusLine`"),
    ];
    for (text, member) in files {
        let home = home_with(Some(text));
        let message = config_error(plans(home.path(), false));
        assert!(message.contains(member), "{message}");
    }
}

#[test]
fn removing_leaves_a_member_of_another_type_alone() {
    let before = "{\"hooks\": [], \"statusLine\": \"example-status\"}";
    let home = home_with(Some(before));
    assert_eq!(plan(home.path(), true).content, before);
}
