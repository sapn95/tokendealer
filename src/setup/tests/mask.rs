//! What a preview prints of a configuration that is already there.

use crate::setup::mask::{masked, readable};

/// An invented value that stands for a token; no line a preview prints may
/// hold a part of it.
const SECRET: &str = "s3cr3t";

/// The same number of lines, and none of the secret, in what is printed.
fn hides(text: &str) -> String {
    let shown = masked(text);
    assert_eq!(shown.lines().count(), text.lines().count(), "{shown}");
    assert_eq!(shown.ends_with('\n'), text.ends_with('\n'), "{shown}");
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(!shown.contains("s3"), "{shown}");
    assert!(!shown.contains("cr3t"), "{shown}");
    shown
}

#[test]
fn the_values_of_an_inline_env_are_hidden_and_everything_else_stays() {
    let text = "version = 1\n\n[[pot]]\nid = \"claude-work\"\nwhen_env = { EXAMPLE_MODE = \"1\" }\n\
                env = { EXAMPLE_API_TOKEN = \"s3cr3t\", EXAMPLE_OTHER = 's3cr3t' }\n";
    let expected = "version = 1\n\n[[pot]]\nid = \"claude-work\"\nwhen_env = { EXAMPLE_MODE = \"1\" }\n\
                    env = { EXAMPLE_API_TOKEN = \"…\", EXAMPLE_OTHER = \"…\" }\n";
    assert_eq!(hides(text), expected);
    assert!(readable(text));
}

#[test]
fn an_env_under_a_header_of_its_own_or_with_dotted_keys_is_hidden_too() {
    let table = "[[pot]]\nid = \"a\"\n\n[pot.env]\nEXAMPLE_API_TOKEN = \"s3cr3t\"\n";
    assert_eq!(
        hides(table),
        "[[pot]]\nid = \"a\"\n\n[pot.env]\nEXAMPLE_API_TOKEN = \"…\"\n"
    );
    let dotted = "[[pot]]\nenv.EXAMPLE_API_TOKEN = \"s3cr3t\"\nid = \"a\"";
    assert_eq!(
        hides(dotted),
        "[[pot]]\nenv.EXAMPLE_API_TOKEN = \"…\"\nid = \"a\""
    );
}

#[test]
fn every_pot_is_looked_at_and_not_only_the_first() {
    let text =
        "[[pot]]\nid = \"a\"\n\n[[pot]]\nid = \"b\"\nenv = { EXAMPLE_API_TOKEN = \"s3cr3t\" }\n";
    assert!(hides(text).contains("env = { EXAMPLE_API_TOKEN = \"…\" }\n"));
}

#[test]
fn a_value_over_several_lines_leaves_the_lines_in_their_number() {
    let text = "[[pot]]\nenv = { EXAMPLE_API_TOKEN = \"\"\"s3\ncr3t\ns3cr3t\"\"\" }\nid = \"a\"\n";
    assert_eq!(
        hides(text),
        "[[pot]]\nenv = { EXAMPLE_API_TOKEN = \"…\"\n\n }\nid = \"a\"\n"
    );
}

#[test]
fn a_line_that_is_a_comment_is_hidden_with_its_line_ending() {
    let text =
        "# env = { EXAMPLE_API_TOKEN = \"s3cr3t\" }\r\n[[pot]]\n  # s3cr3t\nid = \"a\" # kept\n";
    assert_eq!(hides(text), "# …\r\n[[pot]]\n# …\nid = \"a\" # kept\n");
}

#[test]
fn a_text_that_is_not_a_configuration_has_no_line_shown() {
    let broken = [
        // Not TOML at all.
        "env = { EXAMPLE_API_TOKEN = \"s3cr3t\"\nid = s3cr3t\n",
        // An `env` that is no table of texts.
        "[[pot]]\nenv = \"s3cr3t\"\n",
        "[[pot]]\nenv = { EXAMPLE_API_TOKEN = [\"s3cr3t\"] }\n",
        "[[pot]]\nenv = { EXAMPLE = { TOKEN = \"s3cr3t\" } }\n",
        // Pots that are no list.
        "[pot]\nenv = { EXAMPLE_API_TOKEN = \"s3cr3t\" }\r\nid = \"a\"",
    ];
    for text in broken {
        let shown = hides(text);
        assert!(!readable(text), "{text}");
        assert!(shown.lines().all(|line| line == "…"), "{shown}");
    }
    assert_eq!(masked("[pot]\r\nid = 1"), "…\r\n…");
}

#[test]
fn a_configuration_without_pots_is_shown_as_it_is() {
    let text = "version = 1\n\n[[profile]]\nname = \"work\"\n";
    assert_eq!(masked(text), text);
    assert_eq!(masked(""), "");
    assert!(readable(""));
}
