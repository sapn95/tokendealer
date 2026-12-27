//! What is said about text that does not have the shape of a file.

use super::*;

#[test]
fn an_unknown_key_at_the_top_is_refused_by_key() {
    let message = refusal(&with("version = 1", "version = 1\ncolour = \"red\""));
    let expected = "line 3: unknown key; the keys here are `version`, `settings`, `profile`, \
                        `pot`, `offload`";
    assert_eq!(message, expected);
}

#[test]
fn an_unknown_key_in_settings_is_refused_by_key() {
    let message = refusal(&with("warn_at = [80, 95]", "warn_att = [80, 95]"));
    assert!(
        message.contains(": unknown key; the keys here are `unknown_profile`, "),
        "{message}"
    );
    assert!(message.contains("`warn_at`"), "{message}");
}

#[test]
fn an_unknown_key_in_a_profile_is_refused_by_key() {
    let message = refusal(&with(
        "name = \"private\"",
        "name = \"private\"\nremote = []",
    ));
    assert!(
        message.ends_with(": unknown key; the keys here are `name`, `remotes`, `paths`"),
        "{message}"
    );
}

#[test]
fn an_unknown_key_in_a_pot_is_refused_by_key() {
    let message = refusal(&with("limit = { amount = 1000 }", "reserve = 10"));
    assert!(
        message.contains(": unknown key; the keys here are `id`, `client`, "),
        "{message}"
    );
    assert!(message.contains("`reserve_percent`"), "{message}");
}

#[test]
fn an_unknown_key_in_a_limit_is_refused_by_key() {
    let message = refusal(&with("amount = 1000", "amount = 1000, per = \"month\""));
    assert!(
        message.ends_with(": unknown key; the keys here are `amount`, `unit`"),
        "{message}"
    );
}

#[test]
fn an_unknown_key_in_a_required_file_is_refused_by_key() {
    let line = "require = [{ file = \"~/.example/login.json\", holds = \"example-user\" }]";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    assert!(
        message.ends_with(": unknown key; the keys here are `file`, `contains`"),
        "{message}"
    );
}

#[test]
fn an_unknown_client_is_refused() {
    let message = refusal(&with("client = \"kiro\"", "client = \"example-client\""));
    let expected = "this is none of the choices `claude-code`, `kiro`, `copilot`";
    assert!(message.ends_with(expected), "{message}");
    assert!(!message.contains("example-client"), "{message}");
}

#[test]
fn an_unknown_choice_for_a_switch_is_refused() {
    let message = refusal(&with("warn_at = [80, 95]", "unknown_profile = \"guess\""));
    let expected = "this is none of the choices `ask`, `block`, `ignore`";
    assert!(message.ends_with(expected), "{message}");
}

/// A value no service ever issued, in the shape of a token. The tests
/// below put it where a configuration does not parse and look for it in
/// the refusal.
const SECRET: &str = "sk-example-0123456789abcdef";

/// The same for a place where a number is written: a token or a PIN that
/// was not put in quotes.
const SECRET_NUMBER: &str = "4815162342108";

/// A configuration that sets every key there is, each on a line of its
/// own, so that a test can exchange exactly one of them; see [`swapped`].
const EVERY_KEY: &str = r#"version = 1

[settings]
unknown_profile = "ask"
default_profile = "work"
on_mismatch = "warn"
brief = true
warn_at = [80, 95]
run_timeout_secs = 900
template = "Do this: {task}"
max_mode = "read"
run_metered = false
env_clear = ["EXAMPLE_*"]
texts = { ask = "Ask.", block = "Refused.", block_notice = "Noticed.", mismatch = "Mismatch.", unknown_pot = "Unknown.", threshold = "Threshold.", handover = "Hand over.", access_read = "Read.", access_write = "Write.", access_full = "Full." }

[[profile]]
name = "work"
remotes = ["git.example.com/*"]
paths = ["~/work/*"]

[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]
label = "Example seat"
cost = "flat"
priority = 1
reserve_percent = 10
limit = { amount = 1000, unit = "credits" }
home = "~/.kiro-example"
when_env = { EXAMPLE_MODE = "1" }
env = { EXAMPLE_HOME = "~/example" }
env_pass = ["EXAMPLE_REGION"]
args = ["--agent", "example"]
executor = true
require = [{ file = "~/.kiro-example/login.json", contains = "example-user" }]
"#;

/// [`EVERY_KEY`] with the line of one key exchanged for `line`, which
/// sets the same key. Fails the test when the key is not there exactly
/// once, so a case cannot miss its place.
fn swapped(line: &str) -> String {
    let (key, _) = line.split_once(" = ").unwrap();
    let start = format!("{key} = ");
    let is_key = |old: &&str| old.starts_with(&start);
    assert_eq!(EVERY_KEY.lines().filter(is_key).count(), 1, "{key}");
    let lines = EVERY_KEY
        .lines()
        .map(|old| if is_key(&old) { line } else { old });
    lines.collect::<Vec<&str>>().join("\n")
}

/// The one-based number of the line in [`EVERY_KEY`] that sets `key`.
fn line_number(key: &str) -> usize {
    let start = format!("{key} = ");
    let position = EVERY_KEY.lines().position(|line| line.starts_with(&start));
    position.unwrap() + 1
}

/// One line per place a value can stand in, each with a value of a kind
/// the key does not take: a string where there is none, a number where a
/// string belongs. `{s}` is [`SECRET`] and `{n}` is [`SECRET_NUMBER`].
const WRONG_KIND: [&str; 49] = [
    "version = \"{s}\"",
    "unknown_profile = {n}",
    "default_profile = {n}",
    "on_mismatch = {n}",
    "brief = \"{s}\"",
    "warn_at = \"{s}\"",
    "warn_at = [\"{s}\"]",
    "run_timeout_secs = \"{s}\"",
    "template = {n}",
    "max_mode = {n}",
    "run_metered = \"{s}\"",
    "env_clear = \"{s}\"",
    "env_clear = [{n}]",
    "texts = \"{s}\"",
    "texts = { ask = {n} }",
    "name = {n}",
    "remotes = \"{s}\"",
    "remotes = [{n}]",
    "paths = \"{s}\"",
    "paths = [{n}]",
    "id = {n}",
    "client = {n}",
    "profiles = \"{s}\"",
    "profiles = [{n}]",
    "label = {n}",
    "cost = {n}",
    "priority = \"{s}\"",
    "reserve_percent = \"{s}\"",
    "limit = \"{s}\"",
    "limit = { amount = \"{s}\" }",
    "limit = { amount = 1000, unit = {n} }",
    "home = {n}",
    "when_env = \"EXAMPLE_API_KEY={s}\"",
    "when_env = { EXAMPLE_API_KEY = {n} }",
    "env = \"EXAMPLE_API_KEY={s}\"",
    "env = { EXAMPLE_API_KEY = {n} }",
    "env = { EXAMPLE_API_KEY = {n}.5 }",
    "env = { EXAMPLE_API_KEY = [\"{s}\"] }",
    "env = { EXAMPLE_API_KEY = { value = \"{s}\" } }",
    "env_pass = \"{s}\"",
    "env_pass = [{n}]",
    "args = \"{s}\"",
    "args = [{n}]",
    "executor = \"{s}\"",
    "require = \"{s}\"",
    "require = [\"{s}\"]",
    "require = [{ file = {n} }]",
    "require = [{ file = \"~/.kiro-example/login.json\", contains = {n} }]",
    "env = { EXAMPLE_API_KEY = true, OTHER = \"{s}\" }",
];

/// One line per choice, each with a string that is none of the choices.
const NO_CHOICE: [&str; 6] = [
    "unknown_profile = \"{s}\"",
    "on_mismatch = \"{s}\"",
    "max_mode = \"{s}\"",
    "client = \"{s}\"",
    "cost = \"{s}\"",
    "limit = { amount = 1000, unit = \"{s}\" }",
];

/// One line per whole number, each with one the key has no room for.
const OUT_OF_RANGE: [&str; 5] = [
    "version = {n}",
    "warn_at = [{n}]",
    "run_timeout_secs = -{n}",
    "priority = {n}",
    "reserve_percent = {n}",
];

/// Lines that set a key twice, in a table and in a table on one line.
const TWICE: [&str; 3] = [
    "id = \"{s}\"\nid = \"{s}\"",
    "env = { EXAMPLE_API_KEY = \"{s}\", EXAMPLE_API_KEY = \"{s}\" }",
    "label = {n}\nlabel = {n}",
];

/// One of the case lines above with [`SECRET`] and [`SECRET_NUMBER`] in
/// their places.
fn with_secrets(line: &str) -> String {
    line.replace("{s}", SECRET).replace("{n}", SECRET_NUMBER)
}

/// Fails the test when `message` holds either secret or a part of one
/// that is long enough to be worth something.
fn assert_keeps_the_secrets(message: &str, case: &str) {
    for part in [SECRET, SECRET_NUMBER, "0123456789", "4815162342"] {
        assert!(!message.contains(part), "{case}: {message}");
    }
}

#[test]
fn the_fixture_with_every_key_parses() {
    let config = Config::parse(EVERY_KEY).unwrap();
    assert_ne!(config.settings, Settings::default());
    assert_eq!(config.pots.len(), 1);
}

#[test]
fn a_value_of_the_wrong_kind_is_refused_by_line_and_never_repeated() {
    for case in WRONG_KIND {
        let line = with_secrets(case);
        let (key, _) = line.split_once(" = ").unwrap();
        let message = refusal(&swapped(&line));
        let start = format!("line {}: wrong kind of value: ", line_number(key));
        assert!(message.starts_with(&start), "{case}: {message}");
        assert_keeps_the_secrets(&message, case);
    }
}

#[test]
fn a_value_that_is_none_of_the_choices_is_refused_by_line_and_never_repeated() {
    for case in NO_CHOICE {
        let line = with_secrets(case);
        let (key, _) = line.split_once(" = ").unwrap();
        let message = refusal(&swapped(&line));
        let start = format!("line {}: this is none of the choices `", line_number(key));
        assert!(message.starts_with(&start), "{case}: {message}");
        assert_keeps_the_secrets(&message, case);
    }
}

#[test]
fn a_number_out_of_range_is_refused_by_line_and_never_repeated() {
    for case in OUT_OF_RANGE {
        let line = with_secrets(case);
        let (key, _) = line.split_once(" = ").unwrap();
        let expected = format!(
            "line {}: a number that is out of range for this key",
            line_number(key)
        );
        assert_eq!(refusal(&swapped(&line)), expected, "{case}");
    }
}

#[test]
fn a_key_set_twice_is_refused_without_either_value() {
    for case in TWICE {
        let message = refusal(&swapped(&with_secrets(case)));
        assert!(message.ends_with(": this key is set twice"), "{message}");
        assert_keeps_the_secrets(&message, case);
    }
}

#[test]
fn text_that_is_not_toml_is_refused_without_repeating_it() {
    let cases = [
        "label = {s}",
        "label = \"{s}",
        "label = \"{s}\" \"{s}\"",
        "env = { EXAMPLE_API_KEY = \"{s}\"",
        "label = {n}x",
    ];
    for case in cases {
        let line = with_secrets(case);
        let message = refusal(&swapped(&line));
        assert!(message.ends_with(UNREADABLE), "{case}: {message}");
        assert_keeps_the_secrets(&message, case);
    }
}

#[test]
fn a_value_that_imitates_the_parsers_wording_is_not_repeated_either() {
    // Each value closes the parser's quotation and adds an expectation
    // of its own, in the hope that it is taken for the parser's.
    let cases = [
        "client = \"x`, expected one of `{s}\"",
        "client = \"x`, expected `{s}`\"",
        "cost = \"x`, expected `{s}` or `{s}\"",
        "env = \"x\\\", expected `{s}`\"",
        "brief = \", expected {s}\"",
    ];
    for case in cases {
        let message = refusal(&swapped(&with_secrets(case)));
        assert_keeps_the_secrets(&message, case);
    }
}

#[test]
fn a_string_where_a_table_belongs_is_named_by_kind() {
    let line = with_secrets("env = \"EXAMPLE_API_KEY={s}\"");
    let expected = format!(
        "line {}: wrong kind of value: found a string, expected a table",
        line_number("env")
    );
    assert_eq!(refusal(&swapped(&line)), expected);
}

#[test]
fn each_kind_of_value_is_named_where_a_string_belongs() {
    let kinds = [
        ("{n}", "an integer"),
        ("{n}.5", "a float"),
        ("true", "a boolean"),
        ("[\"{s}\"]", "an array"),
        ("{ value = \"{s}\" }", "a table"),
    ];
    for (value, kind) in kinds {
        let line = with_secrets(&format!("env = {{ EXAMPLE_API_KEY = {value} }}"));
        let expected = format!(
            "line {}: wrong kind of value: found {kind}, expected a string",
            line_number("env")
        );
        assert_eq!(refusal(&swapped(&line)), expected);
    }
}

#[test]
fn each_kind_a_key_takes_is_named_when_a_string_stands_there() {
    let kinds = [
        ("version", "an integer"),
        ("priority", "an integer"),
        ("brief", "a boolean"),
        ("args", "an array"),
        ("when_env", "a table"),
        ("limit", "a table"),
    ];
    for (key, kind) in kinds {
        let line = format!("{key} = \"{SECRET}\"");
        let expected = format!(
            "line {}: wrong kind of value: found a string, expected {kind}",
            line_number(key)
        );
        assert_eq!(refusal(&swapped(&line)), expected);
    }
    let amount = format!("limit = {{ amount = \"{SECRET}\" }}");
    assert!(refusal(&swapped(&amount)).ends_with("found a string, expected a number"));
}

#[test]
fn a_choice_of_the_wrong_kind_is_told_to_be_a_string() {
    let line = with_secrets("max_mode = {n}");
    let expected = format!(
        "line {}: wrong kind of value: expected a string",
        line_number("max_mode")
    );
    assert_eq!(refusal(&swapped(&line)), expected);
}

#[test]
fn a_parser_message_of_no_known_kind_is_not_passed_on() {
    let made_up = format!("made up for this test: {SECRET}");
    assert_eq!(shape_problem(&made_up), UNREADABLE);
}

#[test]
fn a_list_of_names_is_taken_from_the_parser_only_in_the_form_serde_writes() {
    assert_eq!(names_in("`read`").as_deref(), Some("`read`"));
    assert_eq!(
        names_in("`read` or `write`").as_deref(),
        Some("`read`, `write`")
    );
    assert_eq!(
        names_in("one of `claude-code`, `kiro`, `run_metered`").as_deref(),
        Some("`claude-code`, `kiro`, `run_metered`")
    );
}

#[test]
fn a_list_with_anything_else_in_it_is_not_taken_from_the_parser() {
    let refused = [
        "",
        "nothing",
        "`Read`",
        "`a b`",
        "``",
        "`read`, there are no variants",
        "x`, expected `read`",
        "`read",
        "`read` and `write`",
    ];
    for list in refused {
        assert_eq!(names_in(list), None, "{list:?}");
    }
}

#[test]
fn a_variable_name_with_an_equals_sign_is_refused_without_being_shown() {
    let tables = ["when_env", "env"];
    for table in tables {
        let line = format!("{table} = {{ \"EXAMPLE_API_KEY={SECRET}\" = \"x\" }}");
        let expected = format!(
            "pot \"kiro-work\": {table} has one variable name with = in it, which is not shown \
                 here because a value may follow the =; a name is not empty and holds neither = \
                 nor NUL"
        );
        assert_eq!(refusal(&swapped(&line)), expected);
    }
}

#[test]
fn an_env_pass_entry_with_an_equals_sign_is_refused_without_being_shown() {
    let line = format!("env_pass = [\"EXAMPLE_API_KEY={SECRET}\"]");
    let message = refusal(&swapped(&line));
    let expected = "pot \"kiro-work\": env_pass has one entry with = in it, which is not \
                        shown here because a value may follow the =;";
    assert!(message.starts_with(expected), "{message}");
    assert_keeps_the_secrets(&message, &line);
}

#[test]
fn an_env_clear_entry_with_an_equals_sign_is_refused_without_being_shown() {
    let line = format!("env_clear = [\"EXAMPLE_API_KEY={SECRET}\"]");
    let message = refusal(&swapped(&line));
    let expected = "settings.env_clear has one entry with = in it, which is not shown here \
                        because a value may follow the =;";
    assert!(message.starts_with(expected), "{message}");
    assert_keeps_the_secrets(&message, &line);
}

#[test]
fn a_shape_error_says_which_line_it_is_on() {
    let text = with("warn_at = [80, 95]", "warn_att = [80, 95]");
    let line = text.lines().position(|line| line.starts_with("warn_att"));
    let message = refusal(&text);
    assert!(
        message.starts_with(&format!("line {}: ", line.unwrap() + 1)),
        "{message}"
    );
}

#[test]
fn a_shape_error_does_not_repeat_the_text_of_the_file() {
    let message = refusal(&with(
        "limit = { amount = 1000 }",
        "env = { EXAMPLE_HOME = 5 }",
    ));
    assert!(!message.contains("EXAMPLE_HOME"), "{message}");
}

#[test]
fn text_that_is_not_toml_is_refused_by_line() {
    let expected = format!("line 1: {UNREADABLE}");
    assert_eq!(refusal("version = "), expected);
}

#[test]
fn a_quoted_piece_is_escaped() {
    assert_eq!(quote("a\u{1b}[2Jb"), "\"a\\u{1b}[2Jb\"");
}

#[test]
fn a_quoted_piece_is_cut_at_the_limit() {
    let long = "x".repeat(MAX_QUOTED_CHARS + 1);
    let expected = format!("\"{}\"...", "x".repeat(MAX_QUOTED_CHARS));
    assert_eq!(quote(&long), expected);
}

#[test]
fn a_quoted_piece_of_exactly_the_limit_is_shown_whole() {
    let full = "x".repeat(MAX_QUOTED_CHARS);
    assert_eq!(quote(&full), format!("\"{full}\""));
}

#[test]
fn lines_are_counted_from_one() {
    let text = "first\nsecond\nthird";
    let offset = text.find("second").unwrap();
    assert_eq!(line_of(text, 0), 1);
    assert_eq!(line_of(text, offset), 2);
}
