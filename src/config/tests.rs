
use super::*;

/// A small valid configuration. Each negative test replaces one piece of
/// it through [`with`], so that exactly one rule is broken.
const VALID: &str = r#"
version = 1

[settings]
warn_at = [80, 95]

[[profile]]
name = "work"

[[profile]]
name = "private"

[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]
limit = { amount = 1000 }

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
"#;

/// [`VALID`] with one piece exchanged. Fails the test when the piece is
/// not there exactly once, so a fixture cannot drift away from its test.
fn with(old: &str, new: &str) -> String {
    assert_eq!(VALID.matches(old).count(), 1, "{old:?} must occur once");
    VALID.replace(old, new)
}

/// The message of the configuration error that `text` is refused with.
fn refusal(text: &str) -> String {
    match Config::parse(text) {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    }
}

/// The first pot of a configuration that is expected to parse.
fn first_pot(text: &str) -> Pot {
    Config::parse(text).unwrap().pots.remove(0)
}

#[test]
fn the_valid_fixture_parses() {
    let config = Config::parse(VALID).unwrap();
    let names: Vec<&str> = config.profiles.iter().map(|p| p.name.as_str()).collect();
    let ids: Vec<&str> = config.pots.iter().map(|pot| pot.id.as_str()).collect();
    assert_eq!(names, ["work", "private"]);
    assert_eq!(ids, ["kiro-work", "claude-private"]);
}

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
    ];
    for table in tables {
        for key in keys_of(&table) {
            // `settings`, `profile`, `pot` and `texts` are written as
            // table headers, the last one commented out with its keys.
            let headers = [format!("[{key}]"), format!("# [settings.{key}]")];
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

#[test]
fn a_file_with_only_a_version_gets_the_default_settings_and_nothing_else() {
    let config = Config::parse(&format!("version = {VERSION}")).unwrap();
    let expected = Config {
        version: VERSION,
        settings: Settings::default(),
        profiles: Vec::new(),
        pots: Vec::new(),
    };
    assert_eq!(config, expected);
}

#[test]
fn the_default_settings_ask_warn_and_brief() {
    let settings = Settings::default();
    assert_eq!(settings.unknown_profile, UnknownProfile::Ask);
    assert_eq!(settings.default_profile, None);
    assert_eq!(settings.on_mismatch, OnMismatch::Warn);
    assert!(settings.brief);
    assert_eq!(settings.warn_at, [80, 95]);
    assert_eq!(settings.run_timeout_secs, 900);
    assert_eq!(settings.template, DEFAULT_TEMPLATE);
}

#[test]
fn by_default_a_task_may_only_read_and_never_goes_to_a_metered_pot() {
    let settings = Settings::default();
    assert_eq!(settings.max_mode, RunMode::Read);
    assert!(!settings.run_metered);
    assert_eq!(settings.env_clear, DEFAULT_ENV_CLEAR);
}

#[test]
fn the_default_settings_pass_their_own_checks() {
    assert!(Settings::default().check().is_ok());
}

#[test]
fn a_setting_that_is_left_out_keeps_its_default() {
    let config = Config::parse(&with("warn_at = [80, 95]", "brief = false")).unwrap();
    let expected = Settings {
        brief: false,
        ..Settings::default()
    };
    assert_eq!(config.settings, expected);
}

#[test]
fn every_setting_can_be_set() {
    let all = "unknown_profile = \"block\"\ndefault_profile = \"work\"\n\
                   on_mismatch = \"ignore\"\nbrief = false\nwarn_at = [50]\n\
                   run_timeout_secs = 60\ntemplate = \"Do this: {task}\"\n\
                   max_mode = \"write\"\nrun_metered = true\n\
                   env_clear = [\"EXAMPLE_*\", \"EXAMPLE_TOKEN\"]";
    let config = Config::parse(&with("warn_at = [80, 95]", all)).unwrap();
    let expected = Settings {
        unknown_profile: UnknownProfile::Block,
        default_profile: Some("work".to_string()),
        on_mismatch: OnMismatch::Ignore,
        brief: false,
        warn_at: vec![50],
        run_timeout_secs: 60,
        template: "Do this: {task}".to_string(),
        max_mode: RunMode::Write,
        run_metered: true,
        env_clear: vec!["EXAMPLE_*".to_string(), "EXAMPLE_TOKEN".to_string()],
        // A text is reworded in a test of its own.
        texts: Texts::default(),
    };
    assert_eq!(config.settings, expected);
}

#[test]
fn a_text_that_is_reworded_leaves_the_others_at_their_default() {
    let lines = "[settings.texts]\nhandover = \"Hand it to {next}.\"";
    let config = Config::parse(&with("warn_at = [80, 95]", lines)).unwrap();
    let expected = Texts {
        handover: "Hand it to {next}.".to_string(),
        ..Texts::default()
    };
    assert_eq!(config.settings.texts, expected);
}

#[test]
fn no_variables_at_all_may_be_cleared() {
    let config = Config::parse(&with("warn_at = [80, 95]", "env_clear = []")).unwrap();
    assert!(config.settings.env_clear.is_empty());
}

#[test]
fn a_mode_that_does_not_exist_is_refused() {
    let message = refusal(&with("warn_at = [80, 95]", "max_mode = \"all\""));
    let expected = "this is none of the choices `read`, `write`, `full`";
    assert!(message.ends_with(expected), "{message}");
}

#[test]
fn a_pot_with_only_the_required_keys_gets_the_defaults() {
    let pot = first_pot(&with("limit = { amount = 1000 }", ""));
    let expected = Pot {
        id: "kiro-work".to_string(),
        client: ClientKind::Kiro,
        profiles: vec!["work".to_string()],
        label: None,
        cost: Cost::Flat,
        priority: 0,
        reserve_percent: 0,
        limit: None,
        home: None,
        when_env: BTreeMap::new(),
        env: BTreeMap::new(),
        env_pass: Vec::new(),
        args: Vec::new(),
        read_tools: Vec::new(),
        executor: true,
        require: Vec::new(),
    };
    assert_eq!(pot, expected);
}

#[test]
fn a_limit_without_a_unit_counts_credits() {
    let pot = first_pot(VALID);
    let expected = Limit {
        amount: 1000.0,
        unit: Unit::Credits,
    };
    assert_eq!(pot.limit, Some(expected));
}

#[test]
fn a_pot_can_be_closed_to_handed_over_tasks() {
    let pot = first_pot(&with("limit = { amount = 1000 }", "executor = false"));
    assert!(!pot.executor);
}

#[test]
fn a_version_other_than_this_builds_is_refused() {
    let newer = VERSION + 1;
    let message = refusal(&with("version = 1", &format!("version = {newer}")));
    assert!(
        message.contains(&format!("version is {newer}")),
        "{message}"
    );
}

#[test]
fn a_file_without_a_version_is_refused() {
    let message = refusal(&with("version = 1", ""));
    assert!(
        message.ends_with("the key `version` is missing"),
        "{message}"
    );
}

#[test]
fn a_profile_name_used_twice_is_refused_by_name() {
    let message = refusal(&with("name = \"private\"", "name = \"work\""));
    assert_eq!(message, "profile name \"work\" is used twice");
}

#[test]
fn a_pot_id_used_twice_is_refused_by_id() {
    let message = refusal(&with("id = \"claude-private\"", "id = \"kiro-work\""));
    assert_eq!(message, "pot id \"kiro-work\" is used twice");
}

#[test]
fn a_malformed_profile_name_is_refused_by_name() {
    let message = refusal(&with("name = \"private\"", "name = \"Private\""));
    assert!(
        message.starts_with("profile name \"Private\" is not valid"),
        "{message}"
    );
}

#[test]
fn a_malformed_pot_id_is_refused_by_id() {
    let message = refusal(&with("id = \"kiro-work\"", "id = \"kiro_work\""));
    assert!(
        message.starts_with("pot id \"kiro_work\" is not valid"),
        "{message}"
    );
}

#[test]
fn a_name_is_made_of_lower_case_letters_digits_and_dashes() {
    assert!(valid_name("kiro-work-2"));
}

#[test]
fn a_name_may_start_with_a_digit() {
    assert!(valid_name("2nd-seat"));
}

#[test]
fn a_name_may_be_a_single_character() {
    assert!(valid_name("w"));
}

#[test]
fn an_empty_name_is_refused() {
    assert!(!valid_name(""));
}

#[test]
fn a_name_may_not_start_with_a_dash() {
    assert!(!valid_name("-work"));
}

#[test]
fn a_name_may_be_as_long_as_the_limit_and_no_longer() {
    assert!(valid_name(&"a".repeat(MAX_NAME_CHARS)));
    assert!(!valid_name(&"a".repeat(MAX_NAME_CHARS + 1)));
}

#[test]
fn a_name_with_any_other_character_is_refused() {
    let refused = [
        "Work",
        "wOrk",
        "my_pot",
        "a.b",
        "a b",
        "a/b",
        "caf\u{e9}",
        "a\n",
    ];
    for name in refused {
        assert!(!valid_name(name), "{name:?}");
    }
}

#[test]
fn a_pot_without_a_profile_is_refused_by_id() {
    let message = refusal(&with("profiles = [\"work\"]", "profiles = []"));
    assert_eq!(
        message,
        "pot \"kiro-work\": profiles is empty; list at least one profile"
    );
}

#[test]
fn a_pot_without_the_profiles_key_is_refused() {
    let message = refusal(&with("profiles = [\"work\"]", ""));
    assert!(
        message.ends_with("the key `profiles` is missing"),
        "{message}"
    );
}

#[test]
fn a_pot_that_lists_an_unknown_profile_is_refused_by_id_and_profile() {
    let message = refusal(&with(
        "profiles = [\"work\"]",
        "profiles = [\"work\", \"hobby\"]",
    ));
    assert_eq!(
        message,
        "pot \"kiro-work\": profiles names \"hobby\", which is not a profile"
    );
}

#[test]
fn a_default_profile_that_does_not_exist_is_refused_by_name() {
    let message = refusal(&with("warn_at = [80, 95]", "default_profile = \"hobby\""));
    assert_eq!(
        message,
        "settings.default_profile names \"hobby\", which is not a profile"
    );
}

#[test]
fn a_default_profile_that_exists_is_accepted() {
    let text = with("warn_at = [80, 95]", "default_profile = \"private\"");
    let config = Config::parse(&text).unwrap();
    assert_eq!(config.settings.default_profile.as_deref(), Some("private"));
}

#[test]
fn a_reserve_above_the_maximum_is_refused_by_pot_id() {
    let too_much = MAX_RESERVE_PERCENT + 1;
    let line = format!("reserve_percent = {too_much}");
    let message = refusal(&with("limit = { amount = 1000 }", &line));
    assert!(
        message.starts_with("pot \"kiro-work\": reserve_percent is "),
        "{message}"
    );
    assert!(message.contains(&too_much.to_string()), "{message}");
}

#[test]
fn a_reserve_at_the_maximum_is_accepted() {
    let line = format!("reserve_percent = {MAX_RESERVE_PERCENT}");
    let pot = first_pot(&with("limit = { amount = 1000 }", &line));
    assert_eq!(pot.reserve_percent, MAX_RESERVE_PERCENT);
}

#[test]
fn a_warning_at_zero_percent_is_refused() {
    let message = refusal(&with("warn_at = [80, 95]", "warn_at = [0, 80]"));
    assert_eq!(
        message,
        "settings.warn_at holds 0; each value must be 1 to 99"
    );
}

#[test]
fn a_warning_at_a_hundred_percent_is_refused() {
    let message = refusal(&with("warn_at = [80, 95]", "warn_at = [80, 100]"));
    assert_eq!(
        message,
        "settings.warn_at holds 100; each value must be 1 to 99"
    );
}

#[test]
fn warnings_at_one_and_ninety_nine_percent_are_accepted() {
    let config = Config::parse(&with("warn_at = [80, 95]", "warn_at = [1, 99]")).unwrap();
    assert_eq!(config.settings.warn_at, [1, 99]);
}

#[test]
fn warn_at_is_sorted_by_parse() {
    let config = Config::parse(&with("warn_at = [80, 95]", "warn_at = [95, 50, 80]")).unwrap();
    assert_eq!(config.settings.warn_at, [50, 80, 95]);
}

#[test]
fn warn_at_loses_its_duplicates_even_when_they_are_apart() {
    let config = Config::parse(&with("warn_at = [80, 95]", "warn_at = [80, 95, 80]")).unwrap();
    assert_eq!(config.settings.warn_at, [80, 95]);
}

#[test]
fn no_warnings_at_all_is_accepted() {
    let config = Config::parse(&with("warn_at = [80, 95]", "warn_at = []")).unwrap();
    assert!(config.settings.warn_at.is_empty());
}

#[test]
fn a_limit_of_zero_is_refused_by_pot_id() {
    let message = refusal(&with("amount = 1000", "amount = 0"));
    assert!(
        message.starts_with("pot \"kiro-work\": limit.amount is 0;"),
        "{message}"
    );
}

#[test]
fn a_negative_limit_is_refused() {
    let message = refusal(&with("amount = 1000", "amount = -5.5"));
    assert!(message.contains("limit.amount is -5.5;"), "{message}");
}

#[test]
fn a_limit_that_is_not_a_number_is_refused() {
    let message = refusal(&with("amount = 1000", "amount = nan"));
    assert!(message.contains("limit.amount is NaN;"), "{message}");
}

#[test]
fn an_infinite_limit_is_refused() {
    let message = refusal(&with("amount = 1000", "amount = inf"));
    assert!(message.contains("limit.amount is inf;"), "{message}");
}

#[test]
fn a_limit_may_be_a_fraction() {
    let pot = first_pot(&with("amount = 1000", "amount = 0.5"));
    assert_eq!(pot.limit.map(|limit| limit.amount), Some(0.5));
}

#[test]
fn a_timeout_of_zero_seconds_is_refused() {
    let message = refusal(&with("warn_at = [80, 95]", "run_timeout_secs = 0"));
    assert_eq!(
        message,
        "settings.run_timeout_secs is 0; it must be at least 1"
    );
}

#[test]
fn a_timeout_of_one_second_is_accepted() {
    let config = Config::parse(&with("warn_at = [80, 95]", "run_timeout_secs = 1")).unwrap();
    assert_eq!(config.settings.run_timeout_secs, 1);
}

#[test]
fn read_tools_take_one_named_mcp_tool_each_and_only_on_a_kiro_pot() {
    let pot = |client: &str, tools: &str| {
        format!(
            "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"/srv/work/*\"]\n\
                 [[pot]]\nid = \"p\"\nclient = \"{client}\"\nprofiles = [\"work\"]\n\
                 read_tools = [{tools}]\n"
        )
    };
    let ok = Config::parse(&pot("kiro", "\"@example-tracker/get_issue\"")).unwrap();
    assert_eq!(ok.pots[0].read_tools, ["@example-tracker/get_issue"]);
    let bad_entries = [
        "\"@example-tracker\"",
        "\"@example-tracker/*\"",
        "\"jira_get_issue\"",
        "\"@a/b,c\"",
        "\"@a/ b\"",
        "\"@a/\"",
        "\"@/b\"",
        "\"@a/b/c\"",
        "\"@a/b=c\"",
        "\"\"",
        "\"@a/é\"",
        "\"@a/b\\n\"",
    ];
    for bad in bad_entries {
        let error = Config::parse(&pot("kiro", bad)).unwrap_err().to_string();
        assert!(error.contains("read_tools has"), "{bad}: {error}");
    }
    let with_args = |args: &str| {
        pot("kiro", "\"@example-tracker/get_issue\"")
            .replace("read_tools", &format!("args = [{args}]\nread_tools"))
    };
    for flag in [
        "\"--v3\"",
        "\"--agent-engine=v3\"",
        "\"--trust-all-tools\"",
        "\"--trust-tools=fs_write\"",
    ] {
        let error = Config::parse(&with_args(flag)).unwrap_err().to_string();
        assert!(error.contains("args has"), "{flag}: {error}");
    }
    assert!(Config::parse(&with_args("\"--agent\", \"example\"")).is_ok());
    let error = Config::parse(&pot("copilot", "\"@example-tracker/get_issue\""))
        .unwrap_err()
        .to_string();
    assert!(error.contains("only a kiro pot takes it"), "{error}");
}

/// A configuration with one pot of `client` for the profile `work`, with
/// these lines of its own.
fn one_pot(client: &str, lines: &str) -> String {
    format!(
        "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"/srv/work/*\"]\n\
             [[pot]]\nid = \"p\"\nclient = \"{client}\"\nprofiles = [\"work\"]\n{lines}\n"
    )
}

/// The refusal of a pot of `client` whose `args` are these TOML strings.
fn args_refusal(client: &str, args: &str) -> String {
    let text = one_pot(client, &format!("args = [{args}]"));
    Config::parse(&text).unwrap_err().to_string()
}

/// Whether a pot of `client` with these `args` is accepted.
fn args_accepted(client: &str, args: &str) -> bool {
    Config::parse(&one_pot(client, &format!("args = [{args}]"))).is_ok()
}

#[test]
fn a_claude_code_pot_may_only_pass_a_model_a_fallback_model_and_a_settings_file() {
    for flag in [
        "--dangerously-skip-permissions",
        "--permission-mode",
        "--allowedTools",
        "--add-dir",
        "--mcp-config",
        "--plugin-dir",
        "--agents",
        "--permission-prompt-tool",
    ] {
        let error = args_refusal("claude-code", &format!("\"{flag}\", \"x\""));
        let expected = format!("args has the flag \"{flag}\"; args may only carry");
        assert!(error.contains(&expected), "{flag}: {error}");
    }
    let error = args_refusal("claude-code", "\"--permission-mode=bypassPermissions\"");
    assert!(error.contains("the flag \"--permission-mode\";"), "{error}");
    assert!(!error.contains("bypassPermissions"), "{error}");
    assert!(args_accepted(
        "claude-code",
        "\"--model\", \"example-model\", \"--fallback-model=example-small\", \
             \"--settings\", \"~/example.json\""
    ));
}

#[test]
fn claude_code_settings_from_a_relative_path_are_refused() {
    let pot = |path: &str| {
        format!(
            "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"/srv/work/*\"]\n\
                 [[pot]]\nid = \"p\"\nclient = \"claude-code\"\nprofiles = [\"work\"]\n\
                 args = [\"--settings\", \"{path}\"]\n"
        )
    };
    for relative in ["settings.json", "./settings.json", "../x/settings.json"] {
        let error = Config::parse(&pot(relative)).unwrap_err().to_string();
        assert!(error.contains("relative path"), "{relative}: {error}");
    }
    assert!(Config::parse(&pot("~/.claude/settings.work.json")).is_ok());
}

#[test]
fn claude_code_settings_given_as_inline_json_are_refused() {
    for args in [
        "\"--settings\", \"{\\\"permissions\\\": {}}\"",
        "\"--settings={}\"",
        "\"--settings\", \" {}\"",
    ] {
        let error = args_refusal("claude-code", args);
        assert!(error.contains("inline JSON"), "{args}: {error}");
    }
}

#[test]
fn a_copilot_pot_may_only_pass_a_model_and_an_agent() {
    for flag in [
        "--add-dir",
        "--additional-mcp-config",
        "--plugin-dir",
        "--allow-all-urls",
        "--allow-url=example.com",
        "--available-tools=shell",
        "--no-sandbox",
        "--trust-folder",
        "--enable-all-github-mcp-tools",
        "--mode=autopilot",
        "--config-dir",
        "--allow-all-tools",
        "--yolo",
    ] {
        let error = args_refusal("copilot", &format!("\"{flag}\""));
        assert!(error.contains("args has the flag"), "{flag}: {error}");
    }
    assert!(args_accepted(
        "copilot",
        "\"--model\", \"example-model\", \"--agent=example\""
    ));
}

#[test]
fn a_kiro_pot_may_only_pass_an_agent_and_a_model() {
    for flag in ["-a", "--trust-all-tools", "--v3", "--agent-engine=v3", "-m"] {
        let error = args_refusal("kiro", &format!("\"{flag}\""));
        assert!(error.contains("args has the flag"), "{flag}: {error}");
    }
    assert!(args_accepted(
        "kiro",
        "\"--agent\", \"~/agents/example.json\", \"--model=auto\""
    ));
}

#[test]
fn a_flag_of_args_needs_a_value_that_is_no_flag() {
    for args in [
        "\"--model\"",
        "\"--model=\"",
        "\"--model\", \"--agent\", \"x\"",
        "\"--model\", \"-a\"",
        "\"--model=-a\"",
    ] {
        let error = args_refusal("kiro", args);
        assert!(error.contains("without a value"), "{args}: {error}");
    }
}

#[test]
fn a_word_in_args_that_is_no_value_of_a_flag_is_refused() {
    for args in ["\"example\"", "\"--model\", \"auto\", \"example\""] {
        let error = args_refusal("kiro", args);
        assert!(
            error.contains("which is no value of a flag before it"),
            "{args}: {error}"
        );
    }
    assert!(args_accepted("kiro", ""));
}

#[test]
fn a_pot_may_not_set_or_pass_a_variable_that_lifts_a_mode_or_names_a_session() {
    let lines = [
        "env = { COPILOT_ALLOW_ALL = \"true\" }",
        "env = { copilot_allow_all = \"true\" }",
        "when_env = { COPILOT_ALLOW_ALL = \"true\" }",
        "env_pass = [\"COPILOT_ALLOW_ALL\"]",
        "env_pass = [\"COPILOT_*\"]",
        "env_pass = [\"COPILOT_AGENT_SESSION_ID\"]",
        "env_pass = [\"CLAUDE_CODE_SESSION_ID\"]",
        "env_pass = [\"CLAUDE_CODE_*\"]",
        "env_pass = [\"claude_pid\"]",
        "env = { KIRO_SESSION_ID = \"example\" }",
        "env_pass = [\"KIRO_*\"]",
    ];
    for line in lines {
        let error = Config::parse(&one_pot("kiro", line))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("a handed-over task always starts without it"),
            "{line}: {error}"
        );
    }
    for line in [
        "env_pass = [\"COPILOT_ALLOW\"]",
        "env_pass = [\"KIRO_SESSION_IDS\"]",
        "env = { CLAUDE_CODE_SESSION = \"x\" }",
    ] {
        assert!(Config::parse(&one_pot("kiro", line)).is_ok(), "{line}");
    }
}

#[test]
fn a_pot_home_that_is_not_absolute_is_refused() {
    for home in [
        "example-home",
        ".claude-work",
        "~example-user/.claude",
        "./x",
    ] {
        let text = one_pot("claude-code", &format!("home = \"{home}\""));
        let error = Config::parse(&text).unwrap_err().to_string();
        assert!(
            error.contains("which is not an absolute path"),
            "{home}: {error}"
        );
    }
    let absolute = if cfg!(windows) {
        "C:\\\\Users\\\\example-user\\\\.claude-work"
    } else {
        "/srv/example/.claude-work"
    };
    for home in ["~", "~/.claude-work", absolute] {
        let text = one_pot("claude-code", &format!("home = \"{home}\""));
        assert!(Config::parse(&text).is_ok(), "{home}");
    }
    // `~\` names the home directory on Windows only; elsewhere the
    // backslash is part of a name and the path would be relative.
    let text = one_pot("claude-code", "home = \"~\\\\.claude-work\"");
    assert_eq!(Config::parse(&text).is_ok(), cfg!(windows));
}

#[test]
fn a_template_without_the_task_is_refused() {
    let line = "template = \"Work in {cwd} with {access}.\"";
    let message = refusal(&with("warn_at = [80, 95]", line));
    assert_eq!(message, "settings.template does not contain {task}");
}

#[test]
fn the_default_template_has_a_place_for_task_directory_and_access() {
    for placeholder in ["{task}", "{cwd}", "{access}"] {
        assert!(DEFAULT_TEMPLATE.contains(placeholder), "{placeholder}");
    }
}

#[test]
fn a_variable_name_may_not_be_empty() {
    assert!(!valid_variable(""));
}

#[test]
fn a_variable_name_may_not_hold_an_equals_sign() {
    assert!(!valid_variable("EXAMPLE=1"));
}

#[test]
fn a_variable_name_may_not_hold_a_nul() {
    assert!(!valid_variable("EXAMPLE\0HOME"));
}

#[test]
fn an_ordinary_variable_name_is_accepted() {
    assert!(valid_variable("EXAMPLE_HOME"));
}

#[test]
fn a_bad_variable_name_in_when_env_is_refused_by_pot_and_table() {
    let line = "when_env = { \"EXAMPLE=1\" = \"\" }";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": when_env has one variable name with = in it,";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_bad_variable_name_in_env_is_refused_by_pot_and_table() {
    let line = "env = { \"\" = \"x\" }";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env has the variable name \"\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_bad_entry_in_env_pass_is_refused_by_pot_and_entry() {
    let line = "env_pass = [\"EXAMPLE_HOME\", \"EXAMPLE\\u0000HOME\"]";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env_pass has the entry \"EXAMPLE\\0HOME\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_star_in_the_middle_of_an_env_pass_entry_is_refused() {
    let line = "env_pass = [\"EXAMPLE_*_HOME\"]";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env_pass has the entry \"EXAMPLE_*_HOME\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_prefix_with_a_star_is_accepted_in_env_pass() {
    let pot = first_pot(&with(
        "limit = { amount = 1000 }",
        "env_pass = [\"EXAMPLE_*\"]",
    ));
    assert_eq!(pot.env_pass, ["EXAMPLE_*"]);
}

#[test]
fn a_bad_entry_in_env_clear_is_refused_by_setting_and_entry() {
    let line = "env_clear = [\"EXAMPLE_*\", \"*_TOKEN\"]";
    let message = refusal(&with("warn_at = [80, 95]", line));
    let expected = "settings.env_clear has the entry \"*_TOKEN\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn an_entry_may_be_a_name_or_the_start_of_one_followed_by_a_star() {
    assert!(valid_pattern("EXAMPLE_TOKEN"));
    assert!(valid_pattern("EXAMPLE_*"));
}

#[test]
fn an_entry_may_hold_a_star_at_its_end_only() {
    for entry in ["*_TOKEN", "EXAMPLE_*_TOKEN", "EXAMPLE_**"] {
        assert!(!valid_pattern(entry), "{entry:?}");
    }
}

#[test]
fn an_entry_may_not_be_empty() {
    assert!(!valid_pattern(""));
}

#[test]
fn an_entry_of_a_star_alone_is_refused() {
    assert!(!valid_pattern("*"));
}

#[test]
fn an_entry_may_not_hold_an_equals_sign_or_a_nul() {
    for entry in ["EXAMPLE=1", "EXAMPLE=*", "EXAMPLE\0", "EXAMPLE\0*"] {
        assert!(!valid_pattern(entry), "{entry:?}");
    }
}

#[test]
fn every_default_env_clear_entry_is_a_valid_entry() {
    for entry in DEFAULT_ENV_CLEAR {
        assert!(valid_pattern(entry), "{entry:?}");
    }
}

/// Whether the default `env_clear` takes `variable` away, by the rule the
/// hand-over itself applies.
fn cleared_by_default(variable: &str) -> bool {
    let mut entries = DEFAULT_ENV_CLEAR.iter();
    entries.any(|entry| crate::process::covers(entry, variable))
}

#[test]
fn the_default_clears_what_selects_an_account_on_each_backend() {
    let selectors = [
        // Amazon Bedrock.
        "AWS_PROFILE",
        "AWS_ACCESS_KEY_ID",
        "AWS_CONFIG_FILE",
        // The clients' own backend switches and keys.
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_VERTEX_PROJECT_ID",
        "CLAUDE_CODE_USE_FOUNDRY",
        // Google Vertex.
        "GOOGLE_APPLICATION_CREDENTIALS",
        "GOOGLE_CLOUD_PROJECT",
        "GCLOUD_PROJECT",
        "CLOUDSDK_CONFIG",
        // Microsoft Foundry.
        "AZURE_TENANT_ID",
        "AZURE_CLIENT_ID",
        "AZURE_CLIENT_SECRET",
        "AZURE_CONFIG_DIR",
        // The GitHub command line.
        "GH_CONFIG_DIR",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
    ];
    for variable in selectors {
        assert!(cleared_by_default(variable), "{variable}");
    }
}

#[test]
fn the_default_leaves_what_says_where_a_task_runs_and_not_as_whom() {
    let kept = [
        "PATH",
        "HOME",
        "GITHUB_ACTIONS",
        "GITHUB_WORKSPACE",
        "GITHUB_REPOSITORY",
        "GCLOUD_PROJECT_OTHER",
        "CLOUD_ML_REGION",
    ];
    for variable in kept {
        assert!(!cleared_by_default(variable), "{variable}");
    }
}

#[test]
fn a_pot_may_not_select_on_one_of_tokendealers_own_variables() {
    let line = "when_env = { TOKENDEALER_DEPTH = \"\" }";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": when_env names \"TOKENDEALER_DEPTH\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_pot_may_not_set_one_of_tokendealers_own_variables() {
    let line = "env = { TOKENDEALER_CONFIG = \"~/example.toml\" }";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env names \"TOKENDEALER_CONFIG\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_pot_may_not_pass_on_one_of_tokendealers_own_variables() {
    let line = "env_pass = [\"TOKENDEALER_*\"]";
    let message = refusal(&with("limit = { amount = 1000 }", line));
    let expected = "pot \"kiro-work\": env_pass names \"TOKENDEALER_*\";";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn tokendealers_own_variables_are_known_in_any_case() {
    assert!(is_own("TOKENDEALER_STATE"));
    assert!(is_own("tokendealer_state"));
    assert!(is_own("TokenDealer_"));
}

#[test]
fn a_variable_that_only_resembles_tokendealers_own_is_not_one() {
    for name in [
        "TOKENDEALER",
        "TOKEN",
        "EXAMPLE_TOKENDEALER_MODE",
        "TOKENDEALERS_MODE",
        "T\u{f6}KENDEALER_",
    ] {
        assert!(!is_own(name), "{name:?}");
    }
}

#[test]
fn good_variable_names_are_kept_in_all_three_tables() {
    let lines = "when_env = { EXAMPLE_MODE = \"\" }\nenv = { EXAMPLE_HOME = \"~/x\" }\n\
                     env_pass = [\"EXAMPLE_REGION\"]";
    let pot = first_pot(&with("limit = { amount = 1000 }", lines));
    assert_eq!(
        pot.when_env.get("EXAMPLE_MODE").map(String::as_str),
        Some("")
    );
    assert_eq!(pot.env.get("EXAMPLE_HOME").map(String::as_str), Some("~/x"));
    assert_eq!(pot.env_pass, ["EXAMPLE_REGION"]);
}

/// The placeholders the design gives each text, written out a second
/// time on purpose: a change to the table in [`Texts::all`] has to be
/// made here as well.
const PLACEHOLDERS: [(&str, &[&str]); 10] = [
    ("ask", &["profiles", "command"]),
    ("block", &["cwd", "profiles", "command"]),
    ("block_notice", &["cwd", "profiles", "command"]),
    ("mismatch", &["pot", "profile", "because", "allowed"]),
    ("unknown_pot", &["client", "profile", "because", "allowed"]),
    ("threshold", &["pot", "percent", "window", "reset", "next"]),
    ("handover", &["next", "program"]),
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

/// A pot of the profile `work` as it stands in a file, with `lines`
/// after the keys every pot needs.
fn pot_text(id: &str, client: &str, lines: &str) -> String {
    let needed = format!("id = \"{id}\"\nclient = \"{client}\"\nprofiles = [\"work\"]");
    format!("\n[[pot]]\n{needed}\n{lines}\n")
}

/// [`VALID`], which has the profiles `work` and `private`, with one more
/// pot; see [`pot_text`].
fn valid_and_pot(id: &str, client: &str, lines: &str) -> String {
    format!("{VALID}{}", pot_text(id, client, lines))
}

#[test]
fn a_kiro_limit_in_requests_is_refused_by_pot_id() {
    let limit = "limit = { amount = 1000, unit = \"requests\" }";
    let message = refusal(&with("limit = { amount = 1000 }", limit));
    assert_eq!(
        message,
        "pot \"kiro-work\": limit.unit must be \"credits\", because that is what Kiro counts"
    );
}

#[test]
fn a_kiro_limit_in_credits_is_accepted() {
    let limit = "limit = { amount = 1000, unit = \"credits\" }";
    let pot = first_pot(&with("limit = { amount = 1000 }", limit));
    assert_eq!(pot.limit.map(|limit| limit.unit), Some(Unit::Credits));
}

#[test]
fn a_limit_on_a_claude_code_pot_is_refused_by_pot_id() {
    let lines = "profiles = [\"private\"]\nlimit = { amount = 100 }";
    let message = refusal(&with("profiles = [\"private\"]", lines));
    assert_eq!(
        message,
        "pot \"claude-private\": limit is set, but Claude Code reports its own limits; \
             remove it"
    );
}

#[test]
fn a_copilot_limit_may_count_requests() {
    let lines = "limit = { amount = 300, unit = \"requests\" }\n\
                     require = [{ file = \"~/.copilot/config.json\" }]";
    let config = Config::parse(&valid_and_pot("copilot-work", "copilot", lines)).unwrap();
    let limit = config.pot("copilot-work").and_then(|pot| pot.limit);
    assert_eq!(limit.map(|limit| limit.unit), Some(Unit::Requests));
}

#[test]
fn two_pots_no_session_could_tell_apart_are_refused_by_both_ids() {
    let message = refusal(&valid_and_pot("claude-second", "claude-code", ""));
    let expected = "pots \"claude-private\" and \"claude-second\" are both claude-code pots \
                        with the same home and the same when_env, so no session could be told \
                        apart; give one of them a home or a when_env entry of its own";
    assert_eq!(message, expected);
}

#[test]
fn two_pots_with_the_same_home_and_the_same_variables_are_refused_too() {
    let same = "home = \"~/.claude-example\"\nwhen_env = { EXAMPLE_MODE = \"1\" }";
    let second = valid_and_pot("claude-second", "claude-code", same);
    let third = pot_text("claude-third", "claude-code", same);
    let message = refusal(&format!("{second}{third}"));
    let expected = "pots \"claude-second\" and \"claude-third\" are both claude-code pots";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_variable_tells_two_pots_of_one_client_apart() {
    let lines = "when_env = { EXAMPLE_MODE = \"1\" }";
    let config = Config::parse(&valid_and_pot("kiro-second", "kiro", lines)).unwrap();
    assert_eq!(config.pots_for("work").len(), 2);
}

#[test]
fn a_different_value_of_the_same_variable_tells_two_pots_apart() {
    let second = valid_and_pot("kiro-second", "kiro", "when_env = { EXAMPLE_MODE = \"\" }");
    let third = pot_text("kiro-third", "kiro", "when_env = { EXAMPLE_MODE = \"1\" }");
    let config = Config::parse(&format!("{second}{third}")).unwrap();
    assert_eq!(config.pots_for("work").len(), 3);
}

#[test]
fn a_home_tells_two_pots_apart_where_the_client_can_be_pointed_at_one() {
    let lines = "home = \"~/.claude-example\"";
    let config = Config::parse(&valid_and_pot("claude-second", "claude-code", lines)).unwrap();
    assert_eq!(config.pots.len(), 3);
}

#[test]
fn a_home_does_not_tell_two_kiro_pots_apart() {
    let lines = "home = \"~/.kiro-example\"";
    let message = refusal(&valid_and_pot("kiro-second", "kiro", lines));
    let expected = "pots \"kiro-work\" and \"kiro-second\" are both kiro pots with the same \
                        when_env. Kiro has one sign-in and no variable that moves it, so home \
                        cannot tell two Kiro pots apart";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn two_kiro_pots_are_told_that_one_sign_in_is_one_pot() {
    let message = refusal(&valid_and_pot("kiro-second", "kiro", ""));
    let advice = "apart. One kiro-cli sign-in is one pot, so keep one of the two. A second \
                      Kiro pot only makes sense behind a when_env variable that really selects \
                      another account for kiro-cli; a variable made up for the purpose leaves \
                      both pots on the same sign-in";
    assert!(message.ends_with(advice), "{message}");
}

#[test]
fn the_refusal_of_two_kiro_pots_does_not_advise_an_entry_of_its_own() {
    let message = refusal(&valid_and_pot("kiro-second", "kiro", ""));
    assert!(!message.contains("of its own"), "{message}");
}

#[test]
fn two_kiro_pots_with_a_home_each_are_refused_like_two_without() {
    let second = valid_and_pot("kiro-second", "kiro", "home = \"~/.kiro-second\"");
    let third = pot_text("kiro-third", "kiro", "home = \"~/.kiro-third\"");
    let message = refusal(&format!("{second}{third}"));
    let expected = "pots \"kiro-work\" and \"kiro-second\" are both kiro pots with the same \
                        when_env.";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn a_kiro_pot_may_still_name_a_home_when_a_variable_tells_it_apart() {
    let lines = "home = \"~/.kiro-example\"\nwhen_env = { EXAMPLE_MODE = \"1\" }";
    let config = Config::parse(&valid_and_pot("kiro-second", "kiro", lines)).unwrap();
    let home = config
        .pot("kiro-second")
        .and_then(|pot| pot.home.as_deref());
    assert_eq!(home, Some("~/.kiro-example"));
}

#[test]
fn only_kiro_cannot_be_pointed_at_a_directory() {
    let fixed: Vec<ClientKind> = ClientKind::ALL
        .into_iter()
        .filter(|client| !home_moves(*client))
        .collect();
    assert_eq!(fixed, [ClientKind::Kiro]);
}

#[test]
fn a_pot_whose_env_sets_what_its_when_env_wants_unset_is_refused_by_pot_and_variable() {
    let lines = "when_env = { EXAMPLE_BACKEND = \"\" }\nenv = { EXAMPLE_BACKEND = \"1\" }";
    let message = refusal(&with("limit = { amount = 1000 }", lines));
    let expected = "pot \"kiro-work\": env sets \"EXAMPLE_BACKEND\", which when_env wants \
                        unset; a handed-over task would start with the variable this pot is \
                        defined not to have";
    assert_eq!(message, expected);
}

#[test]
fn env_and_when_env_are_compared_without_regard_to_case() {
    let lines = "when_env = { Example_Backend = \"\" }\nenv = { EXAMPLE_BACKEND = \"1\" }";
    let message = refusal(&with("limit = { amount = 1000 }", lines));
    let expected = "pot \"kiro-work\": env sets \"EXAMPLE_BACKEND\", which when_env wants";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn setting_a_variable_to_nothing_is_setting_it() {
    let lines = "when_env = { EXAMPLE_BACKEND = \"\" }\nenv = { EXAMPLE_BACKEND = \"\" }";
    let message = refusal(&with("limit = { amount = 1000 }", lines));
    let expected = "pot \"kiro-work\": env sets \"EXAMPLE_BACKEND\", which when_env wants";
    assert!(message.starts_with(expected), "{message}");
}

#[test]
fn env_may_set_a_variable_that_when_env_wants_set() {
    let lines = "when_env = { EXAMPLE_BACKEND = \"1\" }\nenv = { EXAMPLE_BACKEND = \"1\" }";
    let pot = first_pot(&with("limit = { amount = 1000 }", lines));
    assert_eq!(pot.env, pot.when_env);
}

#[test]
fn env_may_set_a_variable_that_when_env_does_not_name() {
    let lines = "when_env = { EXAMPLE_BACKEND = \"\" }\nenv = { EXAMPLE_REGION = \"x\" }";
    let pot = first_pot(&with("limit = { amount = 1000 }", lines));
    assert_eq!(pot.env.keys().collect::<Vec<_>>(), ["EXAMPLE_REGION"]);
}

#[test]
fn pots_of_different_clients_are_never_taken_for_each_other() {
    // Neither pot of the fixture has a home or a variable to go by.
    let config = Config::parse(VALID).unwrap();
    let homes: Vec<&Option<String>> = config.pots.iter().map(|pot| &pot.home).collect();
    assert_eq!(homes, [&None, &None]);
    assert!(config.pots.iter().all(|pot| pot.when_env.is_empty()));
}

#[test]
fn with_two_profiles_a_copilot_pot_without_a_required_file_is_refused() {
    let message = refusal(&valid_and_pot("copilot-work", "copilot", ""));
    assert!(
        message.starts_with(
            "pot \"copilot-work\": require is empty, but there is more than one profile."
        ),
        "{message}"
    );
    assert!(
        message.contains("answers with another GitHub sign-in found on the machine"),
        "{message}"
    );
}

#[test]
fn with_two_profiles_a_copilot_pot_with_a_required_file_is_accepted() {
    let lines = "require = [{ file = \"~/.copilot/config.json\", contains = \"example-user\" }]";
    let config = Config::parse(&valid_and_pot("copilot-work", "copilot", lines)).unwrap();
    assert_eq!(
        config.pot("copilot-work").map(|pot| pot.require.len()),
        Some(1)
    );
}

#[test]
fn with_one_profile_a_copilot_pot_needs_no_required_file() {
    let pot = pot_text("copilot-work", "copilot", "");
    let text = format!("version = 1\n[[profile]]\nname = \"work\"\n{pot}");
    let config = Config::parse(&text).unwrap();
    assert_eq!(config.profiles.len(), 1);
    assert!(config.pots.iter().all(|pot| pot.require.is_empty()));
}

#[test]
fn with_two_profiles_a_pot_of_another_client_needs_no_required_file() {
    let config = Config::parse(VALID).unwrap();
    assert_eq!(config.profiles.len(), 2);
    assert!(config.pots.iter().all(|pot| pot.require.is_empty()));
}

#[test]
fn an_unknown_key_at_the_top_is_refused_by_key() {
    let message = refusal(&with("version = 1", "version = 1\ncolour = \"red\""));
    let expected = "line 3: unknown key; the keys here are `version`, `settings`, `profile`, \
                        `pot`";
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

#[test]
fn a_pot_is_found_by_its_id() {
    let config = Config::parse(VALID).unwrap();
    assert_eq!(
        config.pot("claude-private").map(|pot| pot.client),
        Some(ClientKind::ClaudeCode)
    );
    assert!(config.pot("claude").is_none());
}

#[test]
fn a_profile_is_known_by_its_exact_name() {
    let config = Config::parse(VALID).unwrap();
    assert!(config.has_profile("work"));
    assert!(!config.has_profile("Work"));
    assert!(!config.has_profile("kiro-work"));
}

#[test]
fn the_pots_of_a_profile_come_in_file_order() {
    let shared = "profiles = [\"private\", \"work\"]";
    let config = Config::parse(&with("profiles = [\"private\"]", shared)).unwrap();
    let ids = |profile: &str| -> Vec<String> {
        let pots = config.pots_for(profile);
        pots.iter().map(|pot| pot.id.clone()).collect()
    };
    assert_eq!(ids("work"), ["kiro-work", "claude-private"]);
    assert_eq!(ids("private"), ["claude-private"]);
    assert!(ids("hobby").is_empty());
}

#[test]
fn a_pot_allows_only_the_profiles_it_lists() {
    let pot = first_pot(VALID);
    assert!(pot.allows("work"));
    assert!(!pot.allows("private"));
}

#[test]
fn a_pot_without_a_label_goes_by_its_id() {
    assert_eq!(first_pot(VALID).name(), "kiro-work");
}

#[test]
fn a_pot_with_a_label_goes_by_the_label() {
    let pot = first_pot(&with(
        "limit = { amount = 1000 }",
        "label = \"Example seat\"",
    ));
    assert_eq!(pot.name(), "Example seat");
}

/// A fresh directory next to the test binary, so that a test leaves
/// nothing outside the cargo target directory. It is deleted when dropped.
fn scratch_dir() -> tempfile::TempDir {
    let binary = std::env::current_exe().unwrap();
    tempfile::tempdir_in(binary.parent().unwrap()).unwrap()
}

/// Write `bytes` as a configuration file in a fresh directory. The
/// directory is returned too, because dropping it deletes the file.
fn file_with(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = scratch_dir();
    let file = dir.path().join("config.toml");
    std::fs::write(&file, bytes).unwrap();
    (dir, file)
}

/// The message of the configuration error that loading `file` ends in.
fn load_refusal(file: &Path) -> String {
    match Config::load(file) {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    }
}

#[test]
fn a_file_loads_into_what_its_text_parses_into() {
    let (_dir, file) = file_with(EXAMPLE.as_bytes());
    assert_eq!(
        Config::load(&file).unwrap(),
        Config::parse(EXAMPLE).unwrap()
    );
}

#[test]
fn a_missing_file_points_to_the_command_that_writes_one() {
    let dir = scratch_dir();
    let file = dir.path().join("config.toml");
    let expected = format!(
        "no configuration file at {}; write one with `tokendealer config init`, or print \
             the example with `tokendealer config example`",
        file.display()
    );
    assert_eq!(load_refusal(&file), expected);
}

#[test]
fn a_file_that_is_not_text_is_refused_with_its_path() {
    let (_dir, file) = file_with(b"version = 1 # \xff\xfe");
    let expected = format!("{} is not UTF-8 text", file.display());
    assert_eq!(load_refusal(&file), expected);
}

/// The byte order mark as UTF-8 writes it.
const UTF8_MARK: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// `text` as Windows PowerShell 5.1 writes redirected output: UTF-16,
/// low byte first, behind a byte order mark.
fn utf16_le(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().flat_map(u16::to_le_bytes);
    UTF16_LE_MARK.into_iter().chain(units).collect()
}

#[test]
fn a_file_behind_a_utf8_byte_order_mark_is_read_without_the_mark() {
    let bytes = [&UTF8_MARK[..], VALID.as_bytes()].concat();
    let (_dir, file) = file_with(&bytes);
    assert_eq!(Config::load(&file).unwrap(), Config::parse(VALID).unwrap());
}

#[test]
fn the_text_of_a_file_does_not_start_with_its_byte_order_mark() {
    let bytes = [&UTF8_MARK[..], b"version = 1"].concat();
    let text = text_of(Path::new("config.toml"), bytes).unwrap();
    assert_eq!(text, "version = 1");
}

#[test]
fn a_byte_order_mark_does_not_shift_the_line_of_an_error() {
    let text = "version = 1\ncolour = \"red\"\n";
    let bytes = [&UTF8_MARK[..], text.as_bytes()].concat();
    let (_dir, file) = file_with(&bytes);
    let expected = format!("{}: line 2: unknown key;", file.display());
    let message = load_refusal(&file);
    assert!(message.starts_with(&expected), "{message}");
}

#[test]
fn a_utf16_file_is_refused_with_what_it_is_and_how_it_usually_happens() {
    let (_dir, file) = file_with(&utf16_le(EXAMPLE));
    let expected = format!(
        "{} is UTF-16 text, and a configuration has to be UTF-8. This is what Windows \
             PowerShell writes when output is redirected with `>`; write the file with \
             `| Out-File -Encoding utf8` instead",
        file.display()
    );
    assert_eq!(load_refusal(&file), expected);
}

#[test]
fn utf16_is_known_by_its_byte_order_mark_in_either_order() {
    assert!(is_utf16(&utf16_le("version = 1")));
    assert!(is_utf16(&[0xFE, 0xFF, 0x00, b'v']));
}

#[test]
fn text_without_a_utf16_byte_order_mark_is_not_taken_for_utf16() {
    let with_utf8_mark = [&UTF8_MARK[..], b"version = 1"].concat();
    assert!(!is_utf16(b"version = 1"));
    assert!(!is_utf16(&with_utf8_mark));
    assert!(!is_utf16(b""));
    assert!(!is_utf16(&[0xFF]));
}

#[test]
fn the_utf8_byte_order_mark_is_the_character_that_is_skipped() {
    assert_eq!(BYTE_ORDER_MARK.to_string().as_bytes(), UTF8_MARK);
}

#[test]
fn a_path_that_cannot_be_read_as_a_file_is_refused_with_its_path() {
    // A directory stands in for every path that opens or reads badly.
    let dir = scratch_dir();
    let message = load_refusal(dir.path());
    let expected = format!("cannot read {}: ", dir.path().display());
    assert!(message.starts_with(&expected), "{message}");
}

#[test]
fn an_invalid_file_is_refused_with_its_path_in_front() {
    let (_dir, file) = file_with(with("warn_at = [80, 95]", "warn_at = [0]").as_bytes());
    let expected = format!(
        "{}: settings.warn_at holds 0; each value must be 1 to 99",
        file.display()
    );
    assert_eq!(load_refusal(&file), expected);
}

/// [`VALID`] padded with a comment to exactly `bytes` bytes.
fn padded_to(bytes: u64) -> Vec<u8> {
    let mut text = format!("{VALID}# ").into_bytes();
    text.resize(usize::try_from(bytes).unwrap(), b'x');
    text
}

#[test]
fn a_file_of_exactly_the_size_limit_is_read() {
    let (_dir, file) = file_with(&padded_to(MAX_BYTES));
    assert_eq!(Config::load(&file).unwrap(), Config::parse(VALID).unwrap());
}

#[test]
fn a_file_one_byte_over_the_size_limit_is_refused() {
    let (_dir, file) = file_with(&padded_to(MAX_BYTES + 1));
    let message = load_refusal(&file);
    assert!(
        message.contains(&format!("larger than {MAX_BYTES} bytes")),
        "{message}"
    );
}
