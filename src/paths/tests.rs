
use std::collections::BTreeMap;

use super::*;

#[test]
fn a_directory_that_is_not_there_is_not_said_to_ignore_case() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!ignores_case(&dir.path().join("example-missing")));
}

#[test]
fn a_path_without_a_letter_cannot_be_asked_whether_case_counts() {
    assert!(!ignores_case(Path::new("/")));
}

#[test]
fn a_directory_ignores_case_exactly_when_its_other_spelling_is_the_same_directory() {
    let dir = tempfile::tempdir().unwrap();
    let made = resolve_dir(&dir.path().join("example-dir"), dir.path());
    std::fs::create_dir(&made).unwrap();
    std::fs::write(made.join("marker"), "").unwrap();
    // The volume of the test says itself whether the other spelling
    // leads to the directory that was made.
    let other = made.to_string_lossy().to_ascii_uppercase();
    let same = Path::new(&other).join("marker").exists();
    assert_eq!(ignores_case(&made), same);
}

#[test]
fn the_same_directory_is_the_same_whatever_the_system() {
    assert!(same_dir("/tmp/checkout", "/tmp/checkout", false));
    assert!(same_dir("/tmp/checkout", "/tmp/checkout", true));
    assert!(!same_dir("/tmp/checkout", "/tmp/other", true));
}

#[test]
fn two_spellings_of_a_directory_are_the_same_one_on_windows_only() {
    let (written, reported) = ("c:/Users/example-user", "C:/users/Example-User");
    assert!(same_dir(written, reported, true));
    assert!(!same_dir(written, reported, false));
}

#[test]
fn a_leading_tilde_in_a_value_is_the_home_directory() {
    let home = Path::new("/home/example-user");
    assert_eq!(home_text("~", home), "/home/example-user");
    assert_eq!(
        home_text("~/.example", home),
        Path::new("/home/example-user")
            .join(".example")
            .to_string_lossy()
    );
}

#[test]
fn on_windows_a_leading_tilde_and_backslash_in_a_value_is_the_home_directory() {
    let home = Path::new(WINDOWS_HOME);
    let expanded = home_text_on("~\\.example", home, true);
    assert_eq!(expanded, format!("{WINDOWS_HOME}\\.example"));
    assert_eq!(home_text_on("~\\.example", home, false), "~\\.example");
}

#[test]
fn a_tilde_and_backslash_is_the_home_directory_on_windows_only() {
    let home = Path::new("/home/example-user");
    assert_eq!(
        expand_tilde_on("~\\work", Path::new(WINDOWS_HOME), true).as_os_str(),
        "C:\\Users\\example-user\\work"
    );
    assert_eq!(
        expand_tilde_on("~\\work", home, false),
        Path::new("~\\work")
    );
    assert_eq!(
        expand_tilde_on("~/work", home, false).as_os_str(),
        "/home/example-user/work"
    );
}

#[test]
fn a_tilde_is_expanded_with_the_separator_of_the_platform_asked_about() {
    // Compared as text: a path compares equal to another spelling of
    // itself on Windows, and the spelling is what is tested.
    let unix = Path::new("/home/example-user");
    assert_eq!(
        expand_tilde_on("~/work/*", unix, false).as_os_str(),
        "/home/example-user/work/*"
    );
    assert_eq!(
        expand_tilde_on("~/", Path::new("/home/example-user/"), false).as_os_str(),
        "/home/example-user/"
    );
    let windows = Path::new("C:\\Users\\example-user");
    assert_eq!(
        expand_tilde_on("~/work", windows, true).as_os_str(),
        "C:\\Users\\example-user\\work"
    );
    assert_eq!(
        expand_tilde_on("~/work", Path::new("C:\\"), true).as_os_str(),
        "C:\\work"
    );
}

#[test]
fn a_tilde_anywhere_else_in_a_value_stays_as_it_is() {
    let home = Path::new("/home/example-user");
    for text in ["a~/b", "~user/x", "plain", ""] {
        assert_eq!(home_text(text, home), text);
    }
}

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

/// Text that is not Unicode, as each system can hold it in a variable.
#[cfg(unix)]
fn not_unicode() -> OsString {
    use std::os::unix::ffi::OsStringExt;
    // 0x80 is a continuation byte with nothing to continue.
    OsString::from_vec(vec![b'x', 0x80])
}

/// Text that is not Unicode, as each system can hold it in a variable.
#[cfg(windows)]
fn not_unicode() -> OsString {
    use std::os::windows::ffi::OsStringExt;
    // 0xD800 is half of a surrogate pair with the other half missing.
    OsString::from_wide(&[u16::from(b'x'), 0xD800])
}

/// The machines the tests describe: one with the XDG layout and one with
/// the Windows layout, each as its own system spells its paths.
const UNIX_HOME: &str = "/home/example-user";
const WINDOWS_HOME: &str = "C:\\Users\\example-user";
const APPDATA: &str = "C:\\Users\\example-user\\AppData\\Roaming";
const LOCALAPPDATA: &str = "C:\\Users\\example-user\\AppData\\Local";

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

#[test]
fn a_lone_tilde_is_the_home_directory() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(expand_tilde("~", home), home);
}

#[test]
fn a_leading_tilde_and_slash_is_replaced_by_the_home_directory() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(expand_tilde("~/work/repo", home), home.join("work/repo"));
    assert_eq!(expand_tilde("~/", home), home);
}

#[test]
fn a_leading_tilde_and_backslash_is_replaced_by_the_home_directory() {
    let home = Path::new(WINDOWS_HOME);
    let expanded = expand_tilde_on("~\\work", home, true);
    assert_eq!(expanded.as_os_str(), "C:\\Users\\example-user\\work");
}

#[test]
fn a_tilde_with_a_user_name_is_not_expanded() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(
        expand_tilde("~example-user/work", home),
        Path::new("~example-user/work")
    );
}

#[test]
fn a_tilde_that_does_not_lead_is_not_expanded() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(expand_tilde("/srv/~/work", home), Path::new("/srv/~/work"));
    assert_eq!(expand_tilde("work/~", home), Path::new("work/~"));
}

#[test]
fn text_without_a_tilde_is_returned_unchanged() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(expand_tilde("/srv/work", home), Path::new("/srv/work"));
    assert_eq!(expand_tilde("work", home), Path::new("work"));
    assert_eq!(expand_tilde("", home), Path::new(""));
}

#[test]
fn an_expanded_tilde_never_leaves_the_home_directory() {
    let home = Path::new(UNIX_HOME);
    assert_eq!(
        expand_tilde("~//etc/example", home),
        home.join("etc/example")
    );
    let on_windows = expand_tilde_on("~/\\etc\\example", Path::new(WINDOWS_HOME), true);
    assert_eq!(
        on_windows.as_os_str(),
        "C:\\Users\\example-user\\etc\\example"
    );
    // Off Windows the backslash starts a name below the home directory.
    assert_eq!(
        expand_tilde_on("~/\\etc\\example", home, false).as_os_str(),
        "/home/example-user/\\etc\\example"
    );
}

/// A fresh directory with the directories `names` in it, next to the test
/// binary so that nothing is left outside the cargo target directory. The
/// second value is the directory as the system itself spells it, because
/// the way there may lead through a link.
fn tree(names: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let binary = std::env::current_exe().unwrap();
    let dir = tempfile::tempdir_in(binary.parent().unwrap()).unwrap();
    for name in names {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    let real = plain(std::fs::canonicalize(dir.path()).unwrap(), cfg!(windows));
    (dir, real)
}

#[test]
fn a_relative_directory_is_resolved_below_the_base() {
    let (dir, real) = tree(&["work/repo"]);
    let resolved = resolve_dir(Path::new("work/repo"), dir.path());
    assert_eq!(resolved, real.join("work").join("repo"));
}

#[test]
fn a_dot_is_the_directory_it_was_typed_in() {
    let (dir, real) = tree(&["work"]);
    let resolved = resolve_dir(Path::new("."), &dir.path().join("work"));
    assert_eq!(resolved, real.join("work"));
}

#[test]
fn an_absolute_directory_does_not_care_about_the_base() {
    let (dir, real) = tree(&["work", "src"]);
    let resolved = resolve_dir(&dir.path().join("src"), &dir.path().join("work"));
    assert_eq!(resolved, real.join("src"));
}

#[test]
fn two_dots_leave_the_directory_before_them() {
    let (dir, real) = tree(&["work", "src"]);
    let resolved = resolve_dir(Path::new("work/../src"), dir.path());
    assert_eq!(resolved, real.join("src"));
}

#[cfg(unix)]
#[test]
fn a_link_is_replaced_by_the_directory_it_points_to() {
    let (dir, real) = tree(&["work"]);
    std::os::unix::fs::symlink(dir.path().join("work"), dir.path().join("link")).unwrap();
    let resolved = resolve_dir(Path::new("link"), dir.path());
    assert_eq!(resolved, real.join("work"));
}

#[cfg(unix)]
#[test]
fn two_dots_after_a_link_leave_the_directory_the_link_points_to() {
    let (dir, real) = tree(&["work/repo"]);
    std::os::unix::fs::symlink(dir.path().join("work/repo"), dir.path().join("link")).unwrap();
    let resolved = resolve_dir(Path::new("link/.."), dir.path());
    assert_eq!(resolved, real.join("work"));
}

#[cfg(unix)]
#[test]
fn a_base_reached_through_a_link_is_resolved_too() {
    let (dir, real) = tree(&["work/repo"]);
    std::os::unix::fs::symlink(dir.path().join("work"), dir.path().join("link")).unwrap();
    let resolved = resolve_dir(Path::new("repo"), &dir.path().join("link"));
    assert_eq!(resolved, real.join("work").join("repo"));
}

#[test]
fn a_directory_that_does_not_exist_is_folded_on_its_text() {
    let (dir, _) = tree(&[]);
    let resolved = resolve_dir(Path::new("missing/./work/../src"), dir.path());
    assert_eq!(resolved, dir.path().join("missing").join("src"));
}

#[cfg(unix)]
#[test]
fn a_link_that_points_nowhere_is_folded_on_its_text() {
    let (dir, _) = tree(&[]);
    std::os::unix::fs::symlink(dir.path().join("gone"), dir.path().join("link")).unwrap();
    let resolved = resolve_dir(Path::new("./link"), dir.path());
    assert_eq!(resolved, dir.path().join("link"));
}

#[test]
fn folding_drops_single_dots() {
    assert_eq!(
        fold(Path::new("/srv/./example/.")),
        Path::new("/srv/example")
    );
}

#[test]
fn folding_lets_two_dots_take_the_name_before_them() {
    assert_eq!(
        fold(Path::new("/srv/example/../work/repo/..")),
        Path::new("/srv/work")
    );
}

#[test]
fn folding_stops_at_the_root() {
    assert_eq!(fold(Path::new("/srv/../../example")), Path::new("/example"));
}

#[test]
fn folding_keeps_the_two_dots_a_relative_path_cannot_use_up() {
    assert_eq!(fold(Path::new("work/../../src/..")), Path::new(".."));
    assert_eq!(fold(Path::new("../../src")), Path::new("../../src"));
}

#[test]
fn a_canonical_path_is_left_alone_outside_windows() {
    let path = PathBuf::from("/home/example-user/work");
    assert_eq!(plain(path.clone(), false), path);
}

#[test]
fn on_windows_a_canonical_path_loses_its_literal_prefix() {
    let path = PathBuf::from("\\\\?\\C:\\Users\\example-user");
    assert_eq!(plain(path, true), Path::new(WINDOWS_HOME));
}

#[test]
fn on_windows_a_canonical_path_on_a_server_becomes_an_ordinary_one() {
    assert_eq!(
        plain_windows("\\\\?\\UNC\\server.example.com\\share\\work"),
        "\\\\server.example.com\\share\\work"
    );
}

#[test]
fn on_windows_the_drive_letter_is_written_in_upper_case() {
    assert_eq!(
        plain_windows("\\\\?\\c:\\Users\\example-user"),
        WINDOWS_HOME
    );
    assert_eq!(plain_windows("c:\\Users\\example-user"), WINDOWS_HOME);
}

#[test]
fn on_windows_a_literal_path_without_a_drive_keeps_its_prefix() {
    let volume = "\\\\?\\Volume{00000000-0000-0000-0000-000000000000}\\work";
    assert_eq!(plain_windows(volume), volume);
}

#[test]
fn on_windows_a_path_that_names_a_server_is_left_alone() {
    let share = "\\\\server.example.com\\share\\work";
    assert_eq!(plain_windows(share), share);
}

#[test]
fn on_windows_a_normalized_path_has_forward_slashes_only() {
    assert_eq!(
        normalize_on(Path::new("C:\\Users\\example-user\\work"), true),
        "C:/Users/example-user/work"
    );
}

#[test]
fn off_windows_a_backslash_is_part_of_a_name() {
    let dir = Path::new("/home/example-user/work\\evil");
    assert_eq!(normalize_on(dir, false), "/home/example-user/work\\evil");
}

#[test]
fn normalize_applies_the_rule_of_the_system_it_runs_on() {
    let dir = Path::new("work\\example");
    assert_eq!(normalize(dir), normalize_on(dir, cfg!(windows)));
}

#[test]
fn a_normalized_path_has_no_trailing_slash() {
    assert_eq!(normalize(Path::new("/home/example-user/")), UNIX_HOME);
    assert_eq!(normalize(Path::new("work//")), "work");
    assert_eq!(normalize_on(Path::new("C:\\Users\\"), true), "C:/Users");
}

#[test]
fn the_root_stays_a_slash() {
    assert_eq!(normalize(Path::new("/")), "/");
}

#[test]
fn a_normalized_path_has_no_dot_components() {
    assert_eq!(normalize(Path::new("/home/./example-user/.")), UNIX_HOME);
    assert_eq!(normalize(Path::new("./work")), "work");
}

#[test]
fn a_name_that_starts_with_a_dot_is_kept() {
    assert_eq!(normalize(Path::new("/home/.config/..")), "/home/.config/..");
}

#[test]
fn a_normalized_path_has_no_empty_components() {
    assert_eq!(normalize(Path::new("//home///example-user")), UNIX_HOME);
}

#[test]
fn a_relative_path_stays_relative() {
    assert_eq!(normalize(Path::new("work/repo")), "work/repo");
}

#[test]
fn a_path_that_does_not_exist_normalizes_too() {
    let missing = tempfile::tempdir()
        .unwrap()
        .path()
        .join("missing")
        .join(".");
    assert!(!missing.exists());
    let text = missing.to_string_lossy();
    let expected = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    };
    assert_eq!(
        Some(normalize(&missing).as_str()),
        expected.strip_suffix("/.")
    );
}
