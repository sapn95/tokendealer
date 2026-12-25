//! What a preview prints of a configuration that is already there.

use crate::setup::mask::{masked, readable};

/// An invented value that stands for a token; no line a preview prints may
/// hold a part of it.
const SECRET: &str = "s3cr3t";

/// What every configuration of these tests starts with.
const HEAD: &str = "version = 1\n\n[[profile]]\nname = \"work\"\n\n";

/// A configuration with one pot of `client`, whose block ends with `lines`.
fn with_pot(client: &str, lines: &str) -> String {
    format!(
        "{HEAD}[[pot]]\nid = \"{client}\"\nclient = \"{client}\"\nprofiles = [\"work\"]\n{lines}"
    )
}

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

/// What is printed of a configuration the loader takes.
fn shown(text: &str) -> String {
    assert!(readable(text), "{text}");
    hides(text)
}

#[test]
fn the_values_of_env_and_when_env_are_hidden_and_everything_else_stays() {
    let text = with_pot(
        "claude-code",
        "when_env = { EXAMPLE_API_KEY = \"s3cr3t\" }\n\
         env = { EXAMPLE_API_TOKEN = \"s3cr3t\", EXAMPLE_OTHER = 's3cr3t' }\n\
         env_pass = [\"EXAMPLE_REGION\"]\n",
    );
    let expected = with_pot(
        "claude-code",
        "when_env = { EXAMPLE_API_KEY = \"…\" }\n\
         env = { EXAMPLE_API_TOKEN = \"…\", EXAMPLE_OTHER = \"…\" }\n\
         env_pass = [\"EXAMPLE_REGION\"]\n",
    );
    assert_eq!(shown(&text), expected);
}

#[test]
fn a_table_under_a_header_of_its_own_or_with_dotted_keys_is_hidden_too() {
    let headers = "\n[pot.env]\nEXAMPLE_API_TOKEN = \"s3cr3t\"\n\n[pot.when_env]\nEXAMPLE_API_KEY = \"s3cr3t\"\n";
    let hidden =
        "\n[pot.env]\nEXAMPLE_API_TOKEN = \"…\"\n\n[pot.when_env]\nEXAMPLE_API_KEY = \"…\"\n";
    assert_eq!(shown(&with_pot("kiro", headers)), with_pot("kiro", hidden));
    let dotted = "env.EXAMPLE_API_TOKEN = \"s3cr3t\"\nwhen_env.EXAMPLE_API_KEY = \"s3cr3t\"";
    let hidden = "env.EXAMPLE_API_TOKEN = \"…\"\nwhen_env.EXAMPLE_API_KEY = \"…\"";
    assert_eq!(shown(&with_pot("kiro", dotted)), with_pot("kiro", hidden));
}

#[test]
fn every_pot_is_looked_at_and_not_only_the_first() {
    let second = "\n[[pot]]\nid = \"kiro\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n\
                  env = { EXAMPLE_API_TOKEN = \"s3cr3t\" }\n";
    let text = with_pot("claude-code", second);
    assert!(shown(&text).ends_with("env = { EXAMPLE_API_TOKEN = \"…\" }\n"));
}

#[test]
fn a_value_over_several_lines_leaves_the_lines_in_their_number() {
    let text = with_pot(
        "kiro",
        "env = { EXAMPLE_API_TOKEN = \"\"\"s3\ncr3t\ns3cr3t\"\"\" }\ncost = \"flat\"\n",
    );
    let expected = with_pot(
        "kiro",
        "env = { EXAMPLE_API_TOKEN = \"…\"\n\n }\ncost = \"flat\"\n",
    );
    assert_eq!(shown(&text), expected);
}

#[test]
fn every_comment_is_hidden_wherever_it_stands() {
    // A pot that was commented out, a value that was replaced and kept behind
    // the new one, and every other place a line can end in a comment.
    let text = with_pot(
        "kiro",
        "# env = { EXAMPLE_API_TOKEN = \"s3cr3t\" }\r\n  # s3cr3t\ncost = \"flat\" # s3cr3t\r\n\
         env = { # s3cr3t\n  EXAMPLE_API_TOKEN = \"s3cr3t\", # was \"s3cr3t\"\n} # s3cr3t\n\n\
         [pot.when_env] # s3cr3t\nEXAMPLE_API_KEY = \"\"\"s3\ncr3t\"\"\" # s3cr3t",
    );
    let expected = with_pot(
        "kiro",
        "# …\r\n  # …\ncost = \"flat\" # …\r\n\
         env = { # …\n  EXAMPLE_API_TOKEN = \"…\", # …\n} # …\n\n\
         [pot.when_env] # …\nEXAMPLE_API_KEY = \"…\"\n # …",
    );
    assert_eq!(shown(&text), expected);
}

#[test]
fn a_number_sign_in_a_text_hides_the_rest_of_its_line() {
    let text = with_pot("kiro", "label = \"Kiro #1\"\ncost = \"flat\"\n");
    let expected = with_pot("kiro", "label = \"Kiro # …\ncost = \"flat\"\n");
    assert_eq!(shown(&text), expected);
}

#[test]
fn a_text_the_loader_refuses_has_no_line_shown() {
    let refused = [
        // Not TOML at all.
        "env = { EXAMPLE_API_TOKEN = \"s3cr3t\"\nid = s3cr3t\n".to_string(),
        // No configuration: the version is missing.
        "[[pot]]\nenv = { EXAMPLE_API_TOKEN = \"s3cr3t\" }\n".to_string(),
        // A table of variables under a header the loader does not know.
        with_pot("kiro", "\n[env]\nEXAMPLE_API_TOKEN = \"s3cr3t\"\n"),
        with_pot("kiro", "Env = { EXAMPLE_API_TOKEN = \"s3cr3t\" }\n"),
        with_pot(
            "kiro",
            "\n[settings]\nenv = { EXAMPLE_API_TOKEN = \"s3cr3t\" }\n",
        ),
        format!("{HEAD}[[pots]]\nid = \"kiro\"\nenv = {{ EXAMPLE_API_TOKEN = \"s3cr3t\" }}\n"),
        // A token under a key of its own.
        with_pot("kiro", "EXAMPLE_API_TOKEN = \"s3cr3t\"\r\n"),
        // Variables that are no texts, and pots that are no list.
        with_pot("kiro", "env = { EXAMPLE_API_TOKEN = [\"s3cr3t\"] }\n"),
        format!("{HEAD}[pot]\nenv = {{ EXAMPLE_API_TOKEN = \"s3cr3t\" }}\r\nid = \"a\""),
        // Every key in its place, and a rule of the loader broken: the pot
        // names a profile that is not there.
        with_pot("kiro", "env = { EXAMPLE_API_TOKEN = \"s3cr3t\" }\n")
            .replace("[\"work\"]", "[\"s3cr3t\"]"),
    ];
    for text in &refused {
        let shown = hides(text);
        assert!(!readable(text), "{text}");
        assert!(shown.lines().all(|line| line == "…"), "{shown}");
    }
    assert_eq!(masked("[pot]\r\nid = 1"), "…\r\n…");
    assert_eq!(masked(""), "");
    assert!(!readable(""));
}

#[test]
fn a_configuration_without_pots_is_shown_as_it_is() {
    assert_eq!(masked(HEAD), HEAD);
    assert!(readable(HEAD));
}
