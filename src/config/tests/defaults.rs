//! What a file that says little gets.

use super::*;

#[test]
fn a_file_with_only_a_version_gets_the_default_settings_and_nothing_else() {
    let config = Config::parse(&format!("version = {VERSION}")).unwrap();
    let expected = Config {
        version: VERSION,
        settings: Settings::default(),
        profiles: Vec::new(),
        pots: Vec::new(),
        offload: None,
        project: None,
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
                   env_clear = [\"EXAMPLE_*\", \"EXAMPLE_TOKEN\"]\n\
                   override_words = [\"override\"]\noffload = false";
    let config = Config::parse(&with("warn_at = [80, 95]", all)).unwrap();
    let expected = Settings {
        unknown_profile: UnknownProfile::Block,
        default_profile: Some("work".to_string()),
        on_mismatch: OnMismatch::Ignore,
        brief: false,
        handover_tools: Settings::default().handover_tools,
        override_words: vec!["override".to_string()],
        override_by_asking: false,
        warn_at: vec![50],
        run_timeout_secs: 60,
        template: "Do this: {task}".to_string(),
        max_mode: RunMode::Write,
        run_metered: true,
        env_clear: vec!["EXAMPLE_*".to_string(), "EXAMPLE_TOKEN".to_string()],
        offload: false,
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
        budget: None,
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
