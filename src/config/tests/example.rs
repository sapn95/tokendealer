//! The example file and what it promises.

use super::*;

#[test]
fn the_example_parses_into_two_profiles_in_file_order() {
    let config = Config::parse(EXAMPLE).unwrap();
    let work = Profile {
        name: "work".to_string(),
        remotes: vec!["git.example.com/*".to_string()],
        paths: vec!["~/work/*".to_string()],
    };
    let private = Profile {
        name: "private".to_string(),
        remotes: vec!["code.example.com/example-user/*".to_string()],
        paths: vec!["~/src/*".to_string()],
    };
    assert_eq!(config.profiles, [work, private]);
}

/// The comment lines the example starts with, up to its first key.
fn example_header() -> String {
    let comments = EXAMPLE.lines().take_while(|line| line.starts_with('#'));
    comments.collect::<Vec<&str>>().join("\n")
}

#[test]
fn the_header_of_the_example_says_that_config_init_writes_this_file() {
    let header = example_header();
    assert!(
        header.contains("`tokendealer config init` writes"),
        "{header}"
    );
}

#[test]
fn the_header_of_the_example_says_to_edit_the_file_and_then_to_check_it() {
    let header = example_header();
    let edit = header.find("Edit it").unwrap();
    let check = header.find("`tokendealer config check`").unwrap();
    assert!(edit < check, "{header}");
}

#[test]
fn the_header_of_the_example_does_not_tell_the_reader_to_copy_the_file() {
    let header = example_header().to_lowercase();
    assert!(!header.contains("copy"), "{header}");
}

#[test]
fn the_example_spells_out_the_default_settings() {
    let config = Config::parse(EXAMPLE).unwrap();
    assert_eq!(config.version, VERSION);
    assert_eq!(config.settings, Settings::default());
}

#[test]
fn the_example_hands_over_read_only_and_to_flat_pots_only() {
    let settings = Config::parse(EXAMPLE).unwrap().settings;
    assert_eq!(settings.max_mode, RunMode::Read);
    assert!(!settings.run_metered);
    assert_eq!(settings.env_clear, DEFAULT_ENV_CLEAR);
    assert_eq!(settings.texts, Texts::default());
}

#[test]
fn the_default_text_for_write_mode_tells_a_task_not_to_delete_files() {
    // A deletion needs a command, which no client allows in write mode;
    // the text says so as well, for a client that would allow more.
    let text = Texts::default().access_write;
    assert!(text.contains("Do not delete files"), "{text}");
}

#[test]
fn the_default_text_for_write_mode_stays_one_short_line() {
    let text = Texts::default().access_write;
    assert!(text.len() <= 80 && !text.contains('\n'), "{text}");
}

/// [`EXAMPLE`] with one commented-out line switched on. Fails the test
/// when the line is not there exactly once.
fn example_with(line: &str) -> String {
    let commented = format!("# {line}");
    assert_eq!(EXAMPLE.matches(&commented).count(), 1, "{commented:?}");
    EXAMPLE.replace(&commented, line)
}

#[test]
fn the_example_writes_max_mode_and_run_metered_out() {
    let lines: Vec<&str> = EXAMPLE.lines().collect();
    assert!(lines.contains(&"max_mode = \"read\""));
    assert!(lines.contains(&"run_metered = false"));
}

#[test]
fn the_env_clear_line_the_example_comments_out_is_the_default() {
    let config = Config::parse(&example_with("env_clear = [")).unwrap();
    assert_eq!(config.settings.env_clear, DEFAULT_ENV_CLEAR);
}

/// [`EXAMPLE`] with a commented-out text of several lines switched on:
/// every line from the one that starts with `first` to the next one that
/// ends with `last`. Fails the test when there is no such stretch.
fn example_with_block(first: &str, last: &str) -> String {
    let commented = format!("# {first}");
    let mut inside = false;
    let mut switched_on = 0;
    let mut lines = Vec::new();
    for line in EXAMPLE.lines() {
        let opens = line.starts_with(&commented);
        if opens || inside {
            switched_on += 1;
            // A blank line of the text is a `#` alone.
            let bare = line.strip_prefix("# ").or(line.strip_prefix('#'));
            lines.push(bare.unwrap());
        } else {
            lines.push(line);
        }
        // The line that opens the text ends like the one that closes it.
        inside = opens || (inside && !line.ends_with(last));
    }
    assert!(switched_on > 1 && !inside, "{first:?} to {last:?}");
    lines.join("\n")
}

/// The keys of the table that `refused` has one key too many in, as the
/// refusal lists them. The list comes from the fields of the struct, so
/// a key added there is asked of the example without a change here.
fn keys_of(refused: &str) -> Vec<String> {
    let message = refusal(refused);
    let (_, listed) = message.split_once("the keys here are ").unwrap();
    let keys = listed.split(", ").map(|key| key.trim_matches('`'));
    keys.map(str::to_string).collect()
}

/// The lines of [`EXAMPLE`] that set `key`, switched on or commented out,
/// each with the number of the line it stands on, counted from zero.
fn example_lines_of(key: &str) -> Vec<(usize, &'static str)> {
    let (on, off) = (format!("{key} = "), format!("# {key} = "));
    let sets = |line: &&str| line.starts_with(&on) || line.starts_with(&off);
    let numbered = EXAMPLE.lines().enumerate();
    numbered.filter(|(_, line)| sets(line)).collect()
}

#[test]
fn the_texts_the_example_comments_out_are_the_defaults() {
    let keys = Texts::default().all().map(|(key, _, _)| key);
    let mut text = example_with("[settings.texts]");
    for key in keys {
        let commented = format!("# {key} = ");
        assert_eq!(text.matches(&commented).count(), 1, "{key}");
        text = text.replace(&commented, &format!("{key} = "));
    }
    let reworded = text.replace("ask = \"", "ask = \"Reworded. ");
    assert_eq!(
        Config::parse(&text).unwrap().settings.texts,
        Texts::default()
    );
    // The lines are read at all: a change in one of them shows.
    let expected = format!("Reworded. {TEXT_ASK}");
    assert_eq!(
        Config::parse(&reworded).unwrap().settings.texts.ask,
        expected
    );
}

#[test]
fn the_template_the_example_comments_out_is_the_default() {
    let text = example_with_block("template = \"\"\"", "\"\"\"");
    let reworded = text.replace("Keep it short.", "Keep it very short.");
    assert_eq!(
        Config::parse(&text).unwrap().settings.template,
        DEFAULT_TEMPLATE
    );
    // The lines are read at all: a change in one of them shows.
    let expected = DEFAULT_TEMPLATE.replace("Keep it short.", "Keep it very short.");
    assert_eq!(
        Config::parse(&reworded).unwrap().settings.template,
        expected
    );
}

#[test]
fn the_example_shows_every_key_there_is() {
    let unknown = "nonsense = 1";
    let tables = [
        format!("{unknown}\n{VALID}"),
        with("warn_at = [80, 95]", unknown),
        with(
            "warn_at = [80, 95]",
            &format!("[settings.texts]\n{unknown}"),
        ),
        with("name = \"private\"", unknown),
        with("limit = { amount = 1000 }", unknown),
        with(
            "limit = { amount = 1000 }",
            &format!("[pot.budget]\n{unknown}"),
        ),
    ];
    for table in tables {
        for key in keys_of(&table) {
            // `settings`, `profile`, `pot`, `budget` and `texts` are written
            // as table headers, the last one commented out with its keys.
            let headers = [
                format!("[{key}]"),
                format!("# [settings.{key}]"),
                format!("[pot.{key}]"),
            ];
            let as_header = headers.iter().any(|header| EXAMPLE.contains(header));
            assert!(as_header || !example_lines_of(&key).is_empty(), "{key}");
        }
    }
}

#[test]
fn the_example_shows_every_key_of_a_limit_and_of_a_required_file() {
    let limit = keys_of(&with("amount = 1000", "amount = 1000, nonsense = 1"));
    let require = keys_of(&with(
        "limit = { amount = 1000 }",
        "require = [{ file = \"~/.example/login.json\", nonsense = 1 }]",
    ));
    let config = Config::parse(EXAMPLE).unwrap();
    let pot = config.pot("copilot-work").unwrap();
    assert_eq!(limit, ["amount", "unit"]);
    assert_eq!(require, ["file", "contains"]);
    assert!(pot.limit.is_some_and(|limit| limit.unit != Unit::default()));
    assert!(pot.require.iter().all(|entry| entry.contains.is_some()));
}

#[test]
fn every_key_of_the_example_stands_below_a_comment_where_it_is_first_shown() {
    let lines: Vec<&str> = EXAMPLE.lines().collect();
    let keys = lines.iter().filter_map(|line| {
        let line = line.strip_prefix("# ").unwrap_or(line);
        let (key, _) = line.split_once(" = ")?;
        is_listed_name(key).then_some(key)
    });
    for key in keys.collect::<BTreeSet<&str>>() {
        let (first, _) = example_lines_of(key).remove(0);
        let above = lines.get(first - 1).copied().unwrap_or_default();
        let is_comment = above.starts_with('#') && !above.contains(" = ");
        assert!(is_comment, "{key}: {above:?}");
    }
}

#[test]
fn the_example_spells_out_the_priority_and_the_executor_switch_at_their_defaults() {
    let config = Config::parse(EXAMPLE).unwrap();
    let pot = config.pot("kiro-work").unwrap();
    assert_eq!(example_lines_of("priority").len(), 1);
    assert_eq!(example_lines_of("executor").len(), 1);
    assert_eq!((pot.priority, pot.executor), (0, true));
}

#[test]
fn the_example_shows_a_pot_that_sets_one_variable_and_keeps_another() {
    let config = Config::parse(EXAMPLE).unwrap();
    let pot = config.pot("claude-work").unwrap();
    let set = BTreeMap::from([("AWS_PROFILE".to_string(), "example-work".to_string())]);
    assert_eq!(pot.env, set);
    assert_eq!(pot.env_pass, ["AWS_REGION"]);
}

#[test]
fn the_example_says_where_a_label_appears() {
    let (label, _) = example_lines_of("label").remove(0);
    let lines: Vec<&str> = EXAMPLE.lines().collect();
    let comment = [lines.get(label - 2), lines.get(label - 1)].map(|line| *line.unwrap());
    assert_eq!(
        comment,
        [
            "# A longer name. It appears in `tokendealer status --json` and in",
            "# `tokendealer config check`.",
        ]
    );
}

#[test]
fn the_example_gives_every_profile_a_pot() {
    let config = Config::parse(EXAMPLE).unwrap();
    let ids = |profile: &str| -> Vec<String> {
        let pots = config.pots_for(profile);
        pots.iter().map(|pot| pot.id.clone()).collect()
    };
    assert_eq!(ids("work"), ["kiro-work", "claude-work", "copilot-work"]);
    assert_eq!(ids("private"), ["claude-private"]);
}

#[test]
fn the_example_shows_a_pot_with_a_limit_a_home_and_a_required_file() {
    let config = Config::parse(EXAMPLE).unwrap();
    let pot = config.pot("copilot-work").unwrap();
    let limit = Limit {
        amount: 300.0,
        unit: Unit::Requests,
    };
    let require = Require {
        file: "~/.copilot-work/config.json".to_string(),
        contains: Some("example-work-login".to_string()),
    };
    assert_eq!(pot.client, ClientKind::Copilot);
    assert_eq!(pot.limit, Some(limit));
    assert_eq!(pot.home.as_deref(), Some("~/.copilot-work"));
    assert_eq!(pot.require, [require]);
}

#[test]
fn the_example_tells_the_two_claude_pots_apart_by_a_variable() {
    let config = Config::parse(EXAMPLE).unwrap();
    let variable = |id: &str| {
        let pot = config.pot(id).unwrap();
        assert_eq!(pot.client, ClientKind::ClaudeCode);
        pot.when_env.get("CLAUDE_CODE_USE_BEDROCK").cloned()
    };
    assert_eq!(variable("claude-private").as_deref(), Some(""));
    assert_eq!(variable("claude-work").as_deref(), Some("1"));
}

#[test]
fn the_example_shows_a_label_a_reserve_a_cost_and_arguments() {
    let config = Config::parse(EXAMPLE).unwrap();
    let kiro = config.pot("kiro-work").unwrap();
    let metered = config.pot("claude-work").unwrap();
    assert_eq!(kiro.name(), "Kiro (Example team)");
    assert_eq!(kiro.limit.map(|limit| limit.unit), Some(Unit::Credits));
    assert_eq!(config.pot("claude-private").unwrap().reserve_percent, 10);
    assert_eq!(metered.cost, Cost::Metered);
    assert_eq!(metered.args, ["--settings", "~/.claude/settings.work.json"]);
}
