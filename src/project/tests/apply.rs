//! What a project file makes of the configuration.

use std::borrow::Cow;

use super::*;
use crate::clients::RunMode;
use crate::config::{OnMismatch, UnknownProfile};
use crate::project::Effective;

/// The configuration for a session in `dir` of a tree with this project
/// file.
fn applied(config: &Config, text: &str) -> (Tree, PathBuf, Found, Config) {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = tree.project(&dir, text);
    let Effective { config, found } = effective(config, &dir, &tree.home());
    (tree, file, found, config.into_owned())
}

/// The error a project file with this text is refused with.
fn refusal(text: &str) -> String {
    refusal_in(&config(), text)
}

/// [`refusal`] for a given configuration.
fn refusal_in(config: &Config, text: &str) -> String {
    let (_, file, found, adjusted) = applied(config, text);
    let Found::Broken {
        file: broken,
        message,
    } = found
    else {
        panic!("expected a refusal, got {found:?}");
    };
    assert_eq!(broken, file);
    assert_eq!(&adjusted, config, "a file that is refused changes nothing");
    message
}

#[test]
fn without_a_file_the_configuration_is_used_as_it_is() {
    let tree = Tree::new();
    let config = config();
    let effective = effective(&config, &tree.dir("home/repo"), &tree.home());
    assert_eq!(effective.found, Found::Nothing);
    assert!(matches!(effective.config, Cow::Borrowed(_)));
}

#[test]
fn an_empty_file_applies_and_sets_nothing() {
    let (_, file, found, adjusted) = applied(&config(), "");
    assert_eq!(
        found,
        Found::Applied {
            file,
            changes: Vec::new()
        }
    );
    assert_eq!(adjusted.settings, config().settings);
}

#[test]
fn every_setting_the_file_writes_is_taken_and_every_other_stays() {
    let text = "[settings]\non_mismatch = \"handover\"\nunknown_profile = \"block\"\n\
                brief = false\nwarn_at = [90, 50, 90]\nhandover_tools = [\"TodoWrite\"]\n\
                max_mode = \"read\"\n";
    let global = config_with("max_mode = \"write\"\nrun_metered = true");
    let (_, file, found, adjusted) = applied(&global, text);
    let changes = [
        "on_mismatch = handover",
        "unknown_profile = block",
        "brief = false",
        "warn_at = [50, 90]",
        "handover_tools = TodoWrite",
        "max_mode = read",
    ]
    .map(str::to_string)
    .to_vec();
    assert_eq!(found, Found::Applied { file, changes });
    let settings = &adjusted.settings;
    assert_eq!(settings.on_mismatch, OnMismatch::Handover);
    assert_eq!(settings.unknown_profile, UnknownProfile::Block);
    assert!(!settings.brief);
    assert_eq!(settings.warn_at, [50, 90]);
    assert_eq!(settings.handover_tools, ["TodoWrite"]);
    assert_eq!(settings.max_mode, RunMode::Read);
    // What the file does not write is the configuration's own.
    assert!(settings.run_metered);
}

#[test]
fn pots_profiles_and_texts_are_the_configurations_own() {
    let global = config();
    let (_, _, _, adjusted) = applied(
        &global,
        "profile = \"private\"\n[settings]\nbrief = false\n",
    );
    assert_eq!(adjusted.pots, global.pots);
    assert_eq!(adjusted.profiles, global.profiles);
    assert_eq!(adjusted.settings.texts, global.settings.texts);
    assert_eq!(adjusted.settings.template, global.settings.template);
    assert_eq!(adjusted.settings.env_clear, global.settings.env_clear);
}

#[test]
fn the_profile_is_noted_with_the_file_and_its_directory() {
    let (tree, file, found, adjusted) = applied(&config(), "profile = \"private\"\n");
    assert_eq!(
        found,
        Found::Applied {
            file: file.clone(),
            changes: vec!["profile = private".to_string()]
        }
    );
    let scope = adjusted.project.unwrap();
    assert_eq!(scope.file, file.display().to_string());
    assert_eq!(scope.dir, paths::normalize(&tree.root.join("home/repo")));
    assert_eq!(scope.profile.as_deref(), Some("private"));
}

#[test]
fn a_file_without_a_profile_notes_none() {
    let (_, _, _, adjusted) = applied(&config(), "[settings]\nbrief = false\n");
    assert_eq!(adjusted.project.unwrap().profile, None);
}

#[test]
fn the_nearest_file_is_the_only_one_that_applies() {
    let tree = Tree::new();
    tree.project(
        &tree.dir("home/repo"),
        "[settings]\nbrief = false\nwarn_at = [10]\n",
    );
    let near = tree.project(&tree.dir("home/repo/sub"), "[settings]\nwarn_at = [20]\n");
    let global = config();
    let effective = effective(&global, &tree.dir("home/repo/sub/deep"), &tree.home());
    let changes = vec!["warn_at = [20]".to_string()];
    assert_eq!(
        effective.found,
        Found::Applied {
            file: near,
            changes
        }
    );
    assert!(effective.config.settings.brief);
    assert_eq!(effective.config.settings.warn_at, [20]);
}

#[test]
fn the_max_mode_may_stay_or_go_down() {
    for (global, project) in [
        ("read", "read"),
        ("write", "write"),
        ("write", "read"),
        ("full", "write"),
    ] {
        let config = config_with(&format!("max_mode = \"{global}\""));
        let text = format!("[settings]\nmax_mode = \"{project}\"\n");
        let (_, _, found, adjusted) = applied(&config, &text);
        assert!(matches!(found, Found::Applied { .. }), "{global} {project}");
        assert_eq!(adjusted.settings.max_mode.as_str(), project);
    }
}

#[test]
fn the_max_mode_may_never_go_up() {
    for (global, project) in [("read", "write"), ("read", "full"), ("write", "full")] {
        let config = config_with(&format!("max_mode = \"{global}\""));
        let text = format!("[settings]\nmax_mode = \"{project}\"\n");
        let message = refusal_in(&config, &text);
        assert!(
            message.contains(&format!("max_mode is {project}")),
            "{message}"
        );
        assert!(
            message.contains(&format!("above the {global} of the configuration")),
            "{message}"
        );
        assert!(message.contains("only lower it"), "{message}");
    }
}

#[test]
fn a_profile_the_configuration_does_not_have_is_refused() {
    let message = refusal("profile = \"nonexistent\"\n");
    assert!(
        message.contains("not a profile of the configuration"),
        "{message}"
    );
}

#[test]
fn a_refusal_for_a_name_the_configuration_lacks_never_repeats_the_name() {
    // The file may come from anybody, so what it says is not echoed into a
    // message that a hook or `doctor` prints.
    let marker = "Zebrafinch";
    let profile = refusal(&format!("profile = \"{marker}\"\n"));
    let tool = refusal(&format!("[settings]\nhandover_tools = [\"{marker}\"]\n"));
    for message in [profile, tool] {
        assert!(!message.contains(marker), "{message}");
        assert!(message.contains(FILE_NAME), "{message}");
    }
}

#[test]
fn a_refusal_names_the_file_and_never_repeats_a_value() {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = tree.project(&dir, "[settings]\non_mismatch = \"Zebrafinch\"\n");
    let Found::Broken { message, .. } = tree.found(&config(), &dir) else {
        panic!("expected a refusal");
    };
    assert!(
        message.starts_with(&file.display().to_string()),
        "{message}"
    );
    assert!(message.contains("line 2"), "{message}");
    assert!(!message.contains("Zebrafinch"), "{message}");
}

#[test]
fn values_that_the_settings_check_refuses_are_refused_in_a_project_file_too() {
    for (line, expected) in [
        ("warn_at = [0]", "settings.warn_at holds 0"),
        ("warn_at = [100]", "settings.warn_at holds 100"),
        // Refused either as a malformed name or as a tool the configuration
        // does not allow; both name the key.
        (
            "handover_tools = [\"two words\"]",
            "settings.handover_tools",
        ),
        ("handover_tools = [\"\"]", "settings.handover_tools"),
    ] {
        let message = refusal(&format!("[settings]\n{line}\n"));
        assert!(message.contains(expected), "{line}: {message}");
        assert!(message.contains(FILE_NAME), "{line}: {message}");
    }
}

#[test]
fn a_file_in_utf_16_is_refused_with_what_it_is() {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = dir.join(FILE_NAME);
    fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
    mode(&file, 0o600);
    let Found::Broken { message, .. } = tree.found(&config(), &dir) else {
        panic!("expected a refusal");
    };
    assert!(message.contains("UTF-16"), "{message}");
}

#[test]
fn a_file_above_a_megabyte_is_refused() {
    let big = format!("# {}\n", "x".repeat(1024 * 1024));
    let message = refusal(&big);
    assert!(message.contains("is larger than"), "{message}");
}

#[test]
fn a_file_of_text_that_is_not_utf8_is_refused() {
    let tree = Tree::new();
    let dir = tree.dir("home/repo");
    let file = dir.join(FILE_NAME);
    fs::write(&file, [0x66, 0x6f, 0x80]).unwrap();
    mode(&file, 0o600);
    let Found::Broken { message, .. } = tree.found(&config(), &dir) else {
        panic!("expected a refusal");
    };
    assert!(message.contains("is not UTF-8 text"), "{message}");
}

#[test]
fn what_the_example_says_in_comments_is_valid_once_switched_on() {
    let on = keys::switched_on(EXAMPLE);
    let (_, _, found, adjusted) = applied(&config_with("max_mode = \"write\""), &on);
    assert!(matches!(found, Found::Applied { .. }), "{found:?}");
    assert_eq!(
        adjusted.settings.handover_tools,
        ["AskUserQuestion", "TodoWrite"]
    );
    assert_eq!(adjusted.project.unwrap().profile.as_deref(), Some("work"));
}

#[test]
fn the_example_as_it_is_written_sets_nothing() {
    let (_, _, found, adjusted) = applied(&config(), EXAMPLE);
    assert_eq!(
        found,
        Found::Applied {
            file: found_file(&found),
            changes: Vec::new()
        }
    );
    assert_eq!(adjusted.settings, config().settings);
}

/// The file of an applied project file.
fn found_file(found: &Found) -> PathBuf {
    match found {
        Found::Applied { file, .. } => file.clone(),
        other => panic!("expected an applied file, got {other:?}"),
    }
}

#[test]
fn a_project_file_may_not_loosen_a_guard() {
    for (global, line, expected) in [
        (
            "on_mismatch = \"warn\"",
            "on_mismatch = \"ignore\"",
            "settings.on_mismatch is ignore, which is weaker than the warn",
        ),
        (
            "on_mismatch = \"block\"",
            "on_mismatch = \"handover\"",
            "settings.on_mismatch is handover, which is weaker than the block",
        ),
        (
            "unknown_profile = \"ask\"",
            "unknown_profile = \"ignore\"",
            "settings.unknown_profile is ignore, which is weaker than the ask",
        ),
        (
            "unknown_profile = \"block\"",
            "unknown_profile = \"ask\"",
            "settings.unknown_profile is ask, which is weaker than the block",
        ),
        (
            "",
            "handover_tools = [\"Bash\"]",
            "settings.handover_tools names a tool the configuration does not allow",
        ),
        (
            "offload = false",
            "offload = true",
            "settings.offload is true, which is weaker than the false",
        ),
    ] {
        let tree = Tree::new();
        let dir = tree.dir("home/repo");
        tree.project(&dir, &format!("[settings]\n{line}\n"));
        let Found::Broken { message, .. } = tree.found(&config_with(global), &dir) else {
            panic!("{line}: expected a refusal");
        };
        assert!(message.contains(expected), "{line}: {message}");
    }
}

#[test]
fn a_project_file_may_tighten_a_guard() {
    for (global, line) in [
        ("on_mismatch = \"ignore\"", "on_mismatch = \"warn\""),
        ("on_mismatch = \"warn\"", "on_mismatch = \"handover\""),
        ("on_mismatch = \"handover\"", "on_mismatch = \"block\""),
        ("unknown_profile = \"ignore\"", "unknown_profile = \"ask\""),
        ("unknown_profile = \"ask\"", "unknown_profile = \"block\""),
        ("", "handover_tools = []"),
        ("", "offload = false"),
        ("offload = false", "offload = false"),
        ("", "offload = true"),
    ] {
        let (_, _, found, _) = applied(&config_with(global), &format!("[settings]\n{line}\n"));
        assert!(matches!(found, Found::Applied { .. }), "{line}: {found:?}");
    }
}

#[test]
fn a_project_file_turns_the_offload_off_for_its_tree() {
    let (_, _, _, adjusted) = applied(&config(), "[settings]\noffload = false\n");
    assert!(!adjusted.settings.offload);
    let (_, _, _, kept) = applied(&config(), "[settings]\noffload = true\n");
    assert!(kept.settings.offload);
}
