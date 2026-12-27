//! The placeholders of the texts and the template.

use super::*;

/// The placeholders the design gives each text, written out a second
/// time on purpose: a change to the table in [`Texts::all`] has to be
/// made here as well.
const PLACEHOLDERS: [(&str, &[&str]); 15] = [
    ("ask", &["profiles", "command"]),
    ("block", &["cwd", "profiles", "command"]),
    ("block_notice", &["cwd", "profiles", "command"]),
    ("mismatch", &["pot", "profile", "because", "allowed"]),
    ("unknown_pot", &["client", "profile", "because", "allowed"]),
    ("threshold", &["pot", "percent", "window", "reset", "next"]),
    ("handover", &["next", "program"]),
    (
        "handover_block",
        &["profile", "because", "allowed", "program"],
    ),
    ("override_notice", &["pot", "profile"]),
    ("override_ask", &["pot", "profile", "because"]),
    ("offload", &["pot", "percent", "program"]),
    ("offload_refused", &["reason"]),
    ("access_read", &[]),
    ("access_write", &[]),
    ("access_full", &[]),
];

/// Every placeholder any text or the template has, and one nobody has.
fn every_placeholder() -> BTreeSet<&'static str> {
    let of_texts = PLACEHOLDERS.iter().flat_map(|(_, names)| names.iter());
    let mut all: BTreeSet<&str> = of_texts.chain(&TEMPLATE_PLACEHOLDERS).copied().collect();
    all.insert("nobody_has_this");
    all
}

#[test]
fn each_text_may_use_its_own_placeholders_and_no_others() {
    for (key, own) in PLACEHOLDERS {
        for name in every_placeholder() {
            let lines = format!("[settings.texts]\n{key} = \"Say {{{name}}}.\"");
            let parsed = Config::parse(&with("warn_at = [80, 95]", &lines));
            assert_eq!(parsed.is_ok(), own.contains(&name), "{key} {name}");
        }
    }
}

#[test]
fn the_template_may_use_task_cwd_and_access_and_no_others() {
    for name in every_placeholder() {
        let line = format!("template = \"{{task}} {{{name}}}\"");
        let parsed = Config::parse(&with("warn_at = [80, 95]", &line));
        let own = ["task", "cwd", "access"].contains(&name);
        assert_eq!(parsed.is_ok(), own, "{name}");
    }
}

#[test]
fn an_unknown_placeholder_is_refused_by_text_and_placeholder() {
    let lines = "[settings.texts]\nask = \"Choose one of {profiles} for {pot}.\"";
    let message = refusal(&with("warn_at = [80, 95]", lines));
    assert_eq!(
        message,
        "settings.texts.ask uses the placeholder \"{pot}\"; \
             this text has {profiles}, {command}"
    );
}

#[test]
fn a_placeholder_in_a_text_that_has_none_is_refused() {
    let lines = "[settings.texts]\naccess_full = \"anything in {cwd}\"";
    let message = refusal(&with("warn_at = [80, 95]", lines));
    assert_eq!(
        message,
        "settings.texts.access_full uses the placeholder \"{cwd}\"; \
             this text has no placeholders"
    );
}

#[test]
fn an_unknown_placeholder_in_the_template_is_refused_by_name() {
    let line = "template = \"{task} for {profile}\"";
    let message = refusal(&with("warn_at = [80, 95]", line));
    assert_eq!(
        message,
        "settings.template uses the placeholder \"{profile}\"; \
             this text has {task}, {cwd}, {access}"
    );
}

#[test]
fn a_brace_that_is_no_placeholder_is_left_alone_by_the_check() {
    let text = "{} {Profiles} { command } {a-b} {x1} {{ }} } {";
    let lines = format!("[settings.texts]\nask = \"{text}\"");
    let config = Config::parse(&with("warn_at = [80, 95]", &lines)).unwrap();
    assert_eq!(config.settings.texts.ask, text);
}

#[test]
fn the_default_texts_pass_their_own_check() {
    assert!(Texts::default().check().is_ok());
}

#[test]
fn every_default_text_uses_each_of_its_placeholders() {
    let texts = Texts::default();
    for ((key, text, _), (expected_key, own)) in texts.all().into_iter().zip(PLACEHOLDERS) {
        let used: BTreeSet<&str> = placeholders(text).into_iter().collect();
        assert_eq!(key, expected_key);
        assert_eq!(used, own.iter().copied().collect(), "{key}");
    }
}

#[test]
fn a_placeholder_is_lower_case_letters_and_underscores_in_braces() {
    let text = "{task} then {unknown_pot}, not {Task}, {task1}, { task }, {} or {task";
    assert_eq!(placeholders(text), ["task", "unknown_pot"]);
}

#[test]
fn a_placeholder_inside_other_braces_is_still_one() {
    assert_eq!(placeholders("{{task}} {x{cwd}"), ["task", "cwd"]);
}

#[test]
fn filling_replaces_each_named_placeholder_wherever_it_stands() {
    let values = [("next", "kiro-work"), ("program", "tokendealer")];
    assert_eq!(
        fill("{next}: `{program} run`, again {next}", &values),
        "kiro-work: `tokendealer run`, again kiro-work"
    );
}

#[test]
fn filling_leaves_a_placeholder_without_a_value_as_it_is() {
    let filled = fill("{task} in {cwd}", &[("task", "Example task")]);
    assert_eq!(filled, "Example task in {cwd}");
}

#[test]
fn filling_never_expands_a_value_again() {
    let values = [
        ("task", "explain {cwd} and {task}"),
        ("cwd", "/srv/example"),
    ];
    assert_eq!(
        fill("{task} | {cwd}", &values),
        "explain {cwd} and {task} | /srv/example"
    );
}

#[test]
fn filling_leaves_braces_that_are_no_placeholder_alone() {
    let text = "{} {Task} { task } {task1} {{task}} } { caf\u{e9}";
    let expected = "{} {Task} { task } {task1} {x} } { caf\u{e9}";
    assert_eq!(fill(text, &[("task", "x")]), expected);
}

#[test]
fn filling_a_text_without_placeholders_returns_it_unchanged() {
    assert_eq!(fill(TEXT_ACCESS_FULL, &[("task", "x")]), TEXT_ACCESS_FULL);
    assert_eq!(fill("", &[]), "");
}

#[test]
fn filling_the_default_template_puts_task_directory_and_access_in_place() {
    let access = Texts::default().access(RunMode::Read).to_string();
    let values = [
        ("task", "Example task"),
        ("cwd", "/srv/example"),
        ("access", &access),
    ];
    let expected = DEFAULT_TEMPLATE
        .replace("{task}", "Example task")
        .replace("{cwd}", "/srv/example")
        .replace("{access}", &access);
    assert_eq!(fill(DEFAULT_TEMPLATE, &values), expected);
}
