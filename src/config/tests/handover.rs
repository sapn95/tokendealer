//! `on_mismatch = "handover"`, `handover_tools` and the text of a refusal.

use super::*;

use super::check::valid_tool;

/// [`VALID`] with this line under `[settings]`.
fn with_setting(line: &str) -> String {
    with("warn_at = [80, 95]", &format!("warn_at = [80, 95]\n{line}"))
}

#[test]
fn handover_is_a_value_of_on_mismatch() {
    let config = Config::parse(&with_setting("on_mismatch = \"handover\"")).unwrap();
    assert_eq!(config.settings.on_mismatch, OnMismatch::Handover);
}

#[test]
fn the_other_values_of_on_mismatch_stay() {
    for (text, expected) in [
        ("warn", OnMismatch::Warn),
        ("block", OnMismatch::Block),
        ("ignore", OnMismatch::Ignore),
    ] {
        let config = Config::parse(&with_setting(&format!("on_mismatch = \"{text}\""))).unwrap();
        assert_eq!(config.settings.on_mismatch, expected);
        assert_eq!(expected.as_str(), text);
    }
    assert_eq!(OnMismatch::Handover.as_str(), "handover");
}

#[test]
fn the_values_of_unknown_profile_are_named_as_the_file_spells_them() {
    assert_eq!(UnknownProfile::Ask.as_str(), "ask");
    assert_eq!(UnknownProfile::Block.as_str(), "block");
    assert_eq!(UnknownProfile::Ignore.as_str(), "ignore");
}

#[test]
fn an_on_mismatch_that_is_none_of_the_choices_names_them_with_handover() {
    let message = refusal(&with_setting("on_mismatch = \"example\""));
    assert!(message.contains("`handover`"), "{message}");
}

#[test]
fn the_tools_a_session_outside_its_profile_may_use_default_to_two_harmless_ones() {
    let settings = Settings::default();
    assert_eq!(settings.handover_tools, ["AskUserQuestion", "TodoWrite"]);
    assert_eq!(settings.handover_tools, DEFAULT_HANDOVER_TOOLS);
}

#[test]
fn handover_tools_are_read_as_written() {
    let config = Config::parse(&with_setting("handover_tools = [\"Read\", \"@srv/get\"]")).unwrap();
    assert_eq!(config.settings.handover_tools, ["Read", "@srv/get"]);
}

#[test]
fn handover_tools_may_be_empty() {
    let config = Config::parse(&with_setting("handover_tools = []")).unwrap();
    assert!(config.settings.handover_tools.is_empty());
}

#[test]
fn an_entry_of_handover_tools_is_one_word_of_reasonable_length() {
    let long = "a".repeat(129);
    for bad in [
        "",
        "two words",
        "tab\there",
        "line\nbreak",
        "bell\u{7}",
        long.as_str(),
    ] {
        assert!(!valid_tool(bad), "{bad:?}");
        let quoted = serde_json::to_string(bad).unwrap();
        let line = format!("handover_tools = [{quoted}]");
        let message = refusal(&with_setting(&line));
        assert!(
            message.starts_with("settings.handover_tools has "),
            "{message}"
        );
    }
    for good in [
        "Read",
        "mcp__srv__tool",
        "@srv/get_issue",
        "a",
        &"a".repeat(128),
    ] {
        assert!(valid_tool(good), "{good:?}");
    }
}

#[test]
fn handover_tools_that_is_not_a_list_is_refused() {
    let message = refusal(&with_setting("handover_tools = \"Read\""));
    assert!(message.contains("expected an array"), "{message}");
}

#[test]
fn the_handover_block_text_has_its_default_and_can_be_reworded() {
    let default = Texts::default();
    assert_eq!(default.handover_block, TEXT_HANDOVER_BLOCK);
    let lines = "[settings.texts]\nhandover_block = \"No. Use {allowed} for {profile}.\"";
    let config = Config::parse(&with("warn_at = [80, 95]", lines)).unwrap();
    assert_eq!(
        config.settings.texts.handover_block,
        "No. Use {allowed} for {profile}."
    );
}

#[test]
fn the_default_handover_block_tells_the_assistant_to_use_run() {
    assert!(TEXT_HANDOVER_BLOCK.contains("`{program} run -- 'the task'`"));
}

/// The commands between backticks in `text`, with `{program}` filled in.
fn examples_in(text: &str) -> Vec<String> {
    text.replace("{program}", "tokendealer")
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

#[test]
fn the_example_commands_of_the_default_texts_pass_the_command_grammar() {
    for text in [TEXT_HANDOVER_BLOCK, TEXT_HANDOVER] {
        let examples = examples_in(text);
        assert!(!examples.is_empty(), "{text}");
        for command in examples.iter().filter(|c| c.starts_with("tokendealer run")) {
            let words = crate::commandline::plain_words(command);
            assert!(words.is_ok(), "{command:?}: {words:?}");
        }
    }
}

#[test]
fn no_word_overrides_the_guard_unless_the_file_names_one() {
    assert_eq!(Settings::default().override_words, [] as [String; 0]);
    let config = Config::parse(&with_setting(
        "override_words = [\"überstüre\", \"Override\"]",
    ))
    .unwrap();
    assert_eq!(config.settings.override_words, ["überstüre", "Override"]);
}

#[test]
fn an_override_word_is_one_word_of_letters_long_enough_not_to_be_typed_by_chance() {
    for word in ["ok", "two words", "über-stüre", "x1y", "", &"a".repeat(33)] {
        let message = refusal(&with_setting(&format!("override_words = [{word:?}]")));
        assert!(
            message.contains("settings.override_words"),
            "{word}: {message}"
        );
    }
    for word in ["yes", "überschtüre", "OVERRIDE", &"a".repeat(32)] {
        assert!(
            Config::parse(&with_setting(&format!("override_words = [{word:?}]"))).is_ok(),
            "{word}"
        );
    }
}

#[test]
fn the_override_notice_may_name_the_pot_and_the_profile_only() {
    let ok = "[settings.texts]\noverride_notice = \"{pot} for {profile}\"";
    assert!(Config::parse(&with("warn_at = [80, 95]", ok)).is_ok());
    let bad = "[settings.texts]\noverride_notice = \"{allowed}\"";
    let message = refusal(&with("warn_at = [80, 95]", bad));
    assert!(message.contains("override_notice"), "{message}");
}
