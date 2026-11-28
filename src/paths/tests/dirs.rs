//! Where the files lie: the environment, the platform and the absolute-path rule.

use std::collections::BTreeMap;

use super::*;

/// A machine described by its environment variables, for [`dirs_for`]. The
/// lookup owns a copy of them, hence `use<>`: it borrows nothing.
fn env_of(variables: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let variables: BTreeMap<String, String> = variables
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    move |name| variables.get(name).cloned()
}

/// The message of the configuration error that `result` must be.
fn config_error(result: Result<Dirs>) -> String {
    match result {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    }
}

#[test]
fn a_variable_that_is_set_is_read_from_the_process() {
    // Whatever this process was started with is the fixture: every
    // variable in it must come back by the rule, none is assumed to exist.
    let mut variables: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    variables.sort();
    for (name, value) in variables {
        let Some(name) = name.to_str() else { continue };
        assert_eq!(process_env(name), usable(Some(value)), "{name}");
    }
}

#[test]
fn a_variable_that_is_not_set_is_none() {
    assert_eq!(process_env("TOKENDEALER_TEST_NEVER_SET_ANYWHERE"), None);
    assert_eq!(usable(None), None);
}

#[test]
fn a_variable_with_text_is_that_text() {
    let value = OsString::from("/home/example-user");
    assert_eq!(usable(Some(value)), Some("/home/example-user".to_string()));
}

#[test]
fn an_empty_variable_is_none() {
    assert_eq!(usable(Some(OsString::new())), None);
}

#[cfg(any(unix, windows))]
#[test]
fn a_variable_that_is_not_unicode_is_none() {
    assert_eq!(usable(Some(not_unicode())), None);
}

#[test]
fn the_xdg_defaults_lie_below_the_home_directory() {
    let dirs = dirs_for(&env_of(&[("HOME", UNIX_HOME)]), false).unwrap();
    let home = Path::new(UNIX_HOME);
    assert_eq!(dirs.home, home);
    assert_eq!(
        dirs.config_file,
        home.join(".config").join(APP).join("config.toml")
    );
    assert_eq!(dirs.state_dir, home.join(".local").join("state").join(APP));
}

#[test]
fn xdg_config_home_holds_the_configuration_file() {
    let env = env_of(&[("HOME", UNIX_HOME), ("XDG_CONFIG_HOME", "/etc/xdg-example")]);
    let dirs = dirs_for(&env, false).unwrap();
    assert_eq!(
        dirs.config_file,
        Path::new("/etc/xdg-example").join(APP).join("config.toml")
    );
    assert_eq!(
        dirs.state_dir,
        dirs_for(&env_of(&[("HOME", UNIX_HOME)]), false)
            .unwrap()
            .state_dir
    );
}

#[test]
fn xdg_state_home_holds_the_state_directory() {
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("XDG_STATE_HOME", "/var/state-example"),
    ]);
    let dirs = dirs_for(&env, false).unwrap();
    assert_eq!(dirs.state_dir, Path::new("/var/state-example").join(APP));
    assert_eq!(
        dirs.config_file,
        dirs_for(&env_of(&[("HOME", UNIX_HOME)]), false)
            .unwrap()
            .config_file
    );
}

#[test]
fn a_relative_xdg_config_home_is_ignored() {
    let env = env_of(&[("HOME", UNIX_HOME), ("XDG_CONFIG_HOME", "relative/config")]);
    assert_eq!(
        dirs_for(&env, false).unwrap(),
        dirs_for(&env_of(&[("HOME", UNIX_HOME)]), false).unwrap()
    );
}

#[test]
fn a_relative_xdg_state_home_is_ignored() {
    let env = env_of(&[("HOME", UNIX_HOME), ("XDG_STATE_HOME", "relative/state")]);
    assert_eq!(
        dirs_for(&env, false).unwrap(),
        dirs_for(&env_of(&[("HOME", UNIX_HOME)]), false).unwrap()
    );
}

#[test]
fn a_relative_tokendealer_config_is_ignored() {
    let plain = env_of(&[("HOME", UNIX_HOME), ("XDG_CONFIG_HOME", "/etc/xdg-example")]);
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("XDG_CONFIG_HOME", "/etc/xdg-example"),
        ("TOKENDEALER_CONFIG", "example/dealer.toml"),
    ]);
    assert_eq!(
        dirs_for(&env, false).unwrap(),
        dirs_for(&plain, false).unwrap()
    );
}

#[test]
fn a_relative_tokendealer_state_is_ignored() {
    let plain = env_of(&[
        ("HOME", UNIX_HOME),
        ("XDG_STATE_HOME", "/var/state-example"),
    ]);
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("XDG_STATE_HOME", "/var/state-example"),
        ("TOKENDEALER_STATE", "./state"),
    ]);
    assert_eq!(
        dirs_for(&env, false).unwrap(),
        dirs_for(&plain, false).unwrap()
    );
}

#[test]
fn a_path_with_a_drive_is_not_absolute_outside_windows() {
    let plain = env_of(&[("HOME", UNIX_HOME)]);
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("TOKENDEALER_CONFIG", "D:\\example\\dealer.toml"),
        ("TOKENDEALER_STATE", "D:\\example\\state"),
    ]);
    assert_eq!(
        dirs_for(&env, false).unwrap(),
        dirs_for(&plain, false).unwrap()
    );
}

#[test]
fn outside_windows_a_path_is_absolute_when_it_starts_with_a_slash() {
    assert!(is_absolute("/srv/example", false));
    assert!(is_absolute("/", false));
    for relative in ["srv/example", "./srv", "../srv", "~/srv", "C:/srv", ""] {
        assert!(!is_absolute(relative, false), "{relative:?}");
    }
}

#[test]
fn on_windows_a_path_with_a_drive_and_a_root_is_absolute() {
    assert!(is_absolute("C:\\Users\\example-user", true));
    assert!(is_absolute("d:/example", true));
    assert!(is_absolute("C:\\", true));
}

#[test]
fn on_windows_a_path_that_names_a_server_is_absolute() {
    assert!(is_absolute("\\\\server.example.com\\share\\state", true));
    assert!(is_absolute("\\\\?\\C:\\Users\\example-user", true));
}

#[test]
fn on_windows_a_path_without_a_drive_or_without_a_root_is_relative() {
    let relative = [
        "example\\state",
        ".\\state",
        "C:state",
        "C:",
        "\\state",
        "/srv/example",
        "1:\\state",
        "",
    ];
    for text in relative {
        assert!(!is_absolute(text, true), "{text:?}");
    }
}

#[test]
fn an_empty_xdg_variable_counts_as_unset() {
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("XDG_CONFIG_HOME", ""),
        ("XDG_STATE_HOME", ""),
    ]);
    assert_eq!(
        dirs_for(&env, false).unwrap(),
        dirs_for(&env_of(&[("HOME", UNIX_HOME)]), false).unwrap()
    );
}

#[test]
fn tokendealer_config_wins_over_xdg_config_home() {
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("XDG_CONFIG_HOME", "/etc/xdg-example"),
        ("TOKENDEALER_CONFIG", "/srv/example/dealer.toml"),
    ]);
    let dirs = dirs_for(&env, false).unwrap();
    assert_eq!(dirs.config_file, Path::new("/srv/example/dealer.toml"));
}

#[test]
fn tokendealer_state_wins_over_xdg_state_home() {
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("XDG_STATE_HOME", "/var/state-example"),
        ("TOKENDEALER_STATE", "/srv/example/state"),
    ]);
    let dirs = dirs_for(&env, false).unwrap();
    assert_eq!(dirs.state_dir, Path::new("/srv/example/state"));
}

#[test]
fn tokendealer_config_does_not_move_the_state_directory() {
    let plain = env_of(&[("HOME", UNIX_HOME)]);
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("TOKENDEALER_CONFIG", "/srv/example/dealer.toml"),
    ]);
    assert_eq!(
        dirs_for(&env, false).unwrap().state_dir,
        dirs_for(&plain, false).unwrap().state_dir
    );
}

#[test]
fn tokendealer_state_does_not_move_the_configuration_file() {
    let plain = env_of(&[("HOME", UNIX_HOME)]);
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("TOKENDEALER_STATE", "/srv/example/state"),
    ]);
    assert_eq!(
        dirs_for(&env, false).unwrap().config_file,
        dirs_for(&plain, false).unwrap().config_file
    );
}

#[test]
fn without_home_there_is_a_configuration_error() {
    let message = config_error(dirs_for(&env_of(&[]), false));
    assert!(message.contains("HOME"), "{message}");
}

#[test]
fn an_empty_home_counts_as_missing() {
    config_error(dirs_for(&env_of(&[("HOME", "")]), false));
}

#[test]
fn the_overrides_do_not_replace_a_missing_home() {
    let env = env_of(&[
        ("TOKENDEALER_CONFIG", "/srv/example/dealer.toml"),
        ("TOKENDEALER_STATE", "/srv/example/state"),
        ("XDG_CONFIG_HOME", "/etc/xdg-example"),
        ("XDG_STATE_HOME", "/var/state-example"),
    ]);
    config_error(dirs_for(&env, false));
}

#[test]
fn userprofile_is_not_a_home_directory_outside_windows() {
    config_error(dirs_for(&env_of(&[("USERPROFILE", WINDOWS_HOME)]), false));
}

#[test]
fn the_windows_variables_are_ignored_outside_windows() {
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("APPDATA", APPDATA),
        ("LOCALAPPDATA", LOCALAPPDATA),
    ]);
    assert_eq!(
        dirs_for(&env, false).unwrap(),
        dirs_for(&env_of(&[("HOME", UNIX_HOME)]), false).unwrap()
    );
}

#[test]
fn on_windows_the_configuration_file_lies_below_appdata() {
    let env = env_of(&[
        ("USERPROFILE", WINDOWS_HOME),
        ("APPDATA", APPDATA),
        ("LOCALAPPDATA", LOCALAPPDATA),
    ]);
    let dirs = dirs_for(&env, true).unwrap();
    assert_eq!(
        dirs.config_file,
        Path::new(APPDATA).join(APP).join("config.toml")
    );
}

#[test]
fn on_windows_the_state_directory_lies_below_localappdata() {
    let env = env_of(&[
        ("USERPROFILE", WINDOWS_HOME),
        ("APPDATA", APPDATA),
        ("LOCALAPPDATA", LOCALAPPDATA),
    ]);
    let dirs = dirs_for(&env, true).unwrap();
    assert_eq!(dirs.state_dir, Path::new(LOCALAPPDATA).join(APP));
}

#[test]
fn on_windows_the_home_directory_is_userprofile() {
    let env = env_of(&[("USERPROFILE", WINDOWS_HOME), ("HOME", "/c/Users/other")]);
    assert_eq!(dirs_for(&env, true).unwrap().home, Path::new(WINDOWS_HOME));
}

#[test]
fn on_windows_home_does_not_stand_in_for_a_missing_userprofile() {
    let env = env_of(&[
        ("HOME", WINDOWS_HOME),
        ("APPDATA", APPDATA),
        ("LOCALAPPDATA", LOCALAPPDATA),
    ]);
    let message = config_error(dirs_for(&env, true));
    assert_eq!(message, "no home directory: USERPROFILE is not set");
}

#[test]
fn on_windows_a_relative_tokendealer_config_is_ignored() {
    let plain = env_of(&[("USERPROFILE", WINDOWS_HOME), ("APPDATA", APPDATA)]);
    for relative in [
        "example\\dealer.toml",
        "D:dealer.toml",
        "/srv/example/dealer.toml",
    ] {
        let env = env_of(&[
            ("USERPROFILE", WINDOWS_HOME),
            ("APPDATA", APPDATA),
            ("TOKENDEALER_CONFIG", relative),
        ]);
        assert_eq!(
            dirs_for(&env, true).unwrap(),
            dirs_for(&plain, true).unwrap(),
            "{relative:?}"
        );
    }
}

#[test]
fn on_windows_a_relative_tokendealer_state_is_ignored() {
    let plain = env_of(&[
        ("USERPROFILE", WINDOWS_HOME),
        ("LOCALAPPDATA", LOCALAPPDATA),
    ]);
    for relative in ["example\\state", "D:state", "/srv/example/state"] {
        let env = env_of(&[
            ("USERPROFILE", WINDOWS_HOME),
            ("LOCALAPPDATA", LOCALAPPDATA),
            ("TOKENDEALER_STATE", relative),
        ]);
        assert_eq!(
            dirs_for(&env, true).unwrap(),
            dirs_for(&plain, true).unwrap(),
            "{relative:?}"
        );
    }
}

#[test]
fn on_windows_missing_appdata_variables_fall_back_to_their_usual_place() {
    let dirs = dirs_for(&env_of(&[("USERPROFILE", WINDOWS_HOME)]), true).unwrap();
    let app_data = Path::new(WINDOWS_HOME).join("AppData");
    assert_eq!(
        dirs.config_file,
        app_data.join("Roaming").join(APP).join("config.toml")
    );
    assert_eq!(dirs.state_dir, app_data.join("Local").join(APP));
}

#[test]
fn on_windows_the_xdg_variables_are_ignored() {
    let plain = env_of(&[("USERPROFILE", WINDOWS_HOME), ("APPDATA", APPDATA)]);
    let env = env_of(&[
        ("USERPROFILE", WINDOWS_HOME),
        ("APPDATA", APPDATA),
        ("XDG_CONFIG_HOME", "/etc/xdg-example"),
        ("XDG_STATE_HOME", "/var/state-example"),
    ]);
    assert_eq!(
        dirs_for(&env, true).unwrap(),
        dirs_for(&plain, true).unwrap()
    );
}

#[test]
fn on_windows_tokendealer_config_wins_over_appdata() {
    let env = env_of(&[
        ("USERPROFILE", WINDOWS_HOME),
        ("APPDATA", APPDATA),
        ("TOKENDEALER_CONFIG", "D:\\example\\dealer.toml"),
    ]);
    let dirs = dirs_for(&env, true).unwrap();
    assert_eq!(dirs.config_file, Path::new("D:\\example\\dealer.toml"));
}

#[test]
fn on_windows_tokendealer_state_wins_over_localappdata() {
    let env = env_of(&[
        ("USERPROFILE", WINDOWS_HOME),
        ("LOCALAPPDATA", LOCALAPPDATA),
        ("TOKENDEALER_STATE", "D:\\example\\state"),
    ]);
    let dirs = dirs_for(&env, true).unwrap();
    assert_eq!(dirs.state_dir, Path::new("D:\\example\\state"));
}

#[test]
fn dirs_applies_the_rules_of_the_system_it_runs_on() {
    let env = env_of(&[
        ("HOME", UNIX_HOME),
        ("USERPROFILE", WINDOWS_HOME),
        ("APPDATA", APPDATA),
        ("LOCALAPPDATA", LOCALAPPDATA),
        ("XDG_CONFIG_HOME", "/etc/xdg-example"),
        ("XDG_STATE_HOME", "/var/state-example"),
    ]);
    assert_ne!(
        dirs_for(&env, true).unwrap(),
        dirs_for(&env, false).unwrap()
    );
    assert_eq!(dirs(&env).unwrap(), dirs_for(&env, cfg!(windows)).unwrap());
}
