
use std::fs;

use tempfile::TempDir;

use super::*;
use crate::quota::Window;

/// The instant the tests call "now"; any value far from zero will do.
const NOW: Unix = 1_800_000_000;

/// The path the program has on the invented machine.
const EXE: &str = "/opt/example/bin/tokendealer";

/// A configuration as a user would write it: two profiles, a Kiro pot
/// for work and a Claude Code pot for private.
const CONFIG: &str = r#"
version = 1

[[profile]]
name = "work"
paths = ["~/work/*"]

[[profile]]
name = "private"
paths = ["~/src/*"]

[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
"#;

/// An invented machine: a home directory, a state directory and a
/// configuration file in a tempdir, and an environment of its own.
struct Rig {
    /// Keeps the tempdir until the test is over.
    dir: TempDir,
    /// The variables a command sees.
    env: BTreeMap<String, String>,
}

impl Rig {
    /// A machine with this text as its configuration file, or without
    /// one.
    fn new(config: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("home")).unwrap();
        if let Some(text) = config {
            fs::write(dir.path().join("config.toml"), text).unwrap();
        }
        Self {
            dir,
            env: BTreeMap::new(),
        }
    }

    /// A machine with the [`CONFIG`].
    fn configured() -> Self {
        Self::new(Some(CONFIG))
    }

    /// A directory below the home directory, created if need be.
    fn dir(&self, below_home: &str) -> PathBuf {
        let dir = self.dir.path().join("home").join(below_home);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Run `act` as a command started in `cwd` would run.
    fn scene<R>(&self, cwd: &Path, act: impl FnOnce(&Scene) -> R) -> R {
        let env = |name: &str| self.env.get(name).cloned();
        let scene = Scene {
            env: &env,
            dirs: Dirs {
                home: self.dir.path().join("home"),
                config_file: self.dir.path().join("config.toml"),
                state_dir: self.dir.path().join("state"),
            },
            cwd: cwd.to_path_buf(),
            program: Program {
                path: PathBuf::from(EXE),
                word: NAME.to_string(),
            },
            clients: clients::client,
            now: NOW,
        };
        act(&scene)
    }

    /// Run `act` in the world a command of the user gets in `cwd`.
    fn world<R>(&self, cwd: &Path, act: impl FnOnce(&World) -> R) -> R {
        self.scene(cwd, |scene| {
            let config = Config::load(&scene.dirs.config_file).unwrap();
            scene
                .with_world(&config, None, Caller::Person, |world| Ok(act(world)))
                .unwrap()
        })
    }
}

/// Put a client named `name` into `dir` that the search on `PATH` finds
/// on this system.
fn installed(dir: &Path, name: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = dir.join(name);
        fs::write(&file, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    fs::write(dir.join(format!("{name}.cmd")), "@exit /b 0\r\n").unwrap();
}

/// A command line as the operating system hands it over.
fn args(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// The JSON of a Claude Code hook for `event` in `cwd`.
fn claude_payload(event: &str, cwd: &Path) -> String {
    json!({
        "session_id": "example-session-1",
        "hook_event_name": event,
        "cwd": cwd.to_string_lossy(),
    })
    .to_string()
}

/// A reading of `pot` with one window that has used `used`.
fn reading(pot: &str, used: f64) -> Reading {
    Reading {
        pot: pot.to_string(),
        observed_at: NOW,
        source: "example-logs".to_string(),
        estimate: false,
        windows: vec![Window {
            name: "month".to_string(),
            used,
            resets_at: Some(NOW + 86_400),
            length_secs: Some(30 * 86_400),
            detail: None,
        }],
        note: None,
    }
}

#[test]
fn the_first_argument_alone_decides_whether_a_command_is_guarded() {
    assert!(is_guarded(&args(&["tokendealer", "hook"])));
    assert!(is_guarded(&args(&[
        "tokendealer",
        "statusline",
        "--example"
    ])));
    assert!(!is_guarded(&args(&["tokendealer", "status", "hook"])));
    assert!(!is_guarded(&args(&["tokendealer", "--help", "hook"])));
    assert!(!is_guarded(&args(&["tokendealer"])));
}

/// Two paths are one file when they are spelled the same.
fn same_text(one: &Path, other: &Path) -> bool {
    one == other
}

/// No two paths are one file.
fn never_same(_: &Path, _: &Path) -> bool {
    false
}

#[test]
fn a_program_that_path_finds_is_named_by_its_bare_word_and_installed_by_the_path_entry() {
    let link = PathBuf::from("/home/example-user/.local/bin/tokendealer");
    let real = PathBuf::from("/opt/example/versions/2/tokendealer");
    let always = |_: &Path, _: &Path| true;
    let program = program_from(Some(real), Some(link.clone()), &always, false);
    let expected = Program {
        path: link,
        word: "tokendealer".to_string(),
    };
    assert_eq!(program, expected);
}

#[test]
fn another_file_of_our_name_on_path_is_not_this_program() {
    let other = PathBuf::from("/usr/local/bin/tokendealer");
    let program = program_from(Some(PathBuf::from(EXE)), Some(other), &never_same, false);
    let expected = Program {
        path: PathBuf::from(EXE),
        word: EXE.to_string(),
    };
    assert_eq!(program, expected);
}

#[test]
fn a_program_that_is_not_on_path_is_named_by_its_path() {
    let program = program_from(Some(PathBuf::from(EXE)), None, &same_text, false);
    assert_eq!(program.word, EXE);
}

#[test]
fn a_program_path_a_shell_would_act_on_is_named_as_the_shown_word_of_the_platform() {
    let text = "/home/Example User/it's $(example)/tokendealer";
    let exe = PathBuf::from(text);
    for windows in [false, true] {
        let program = program_from(Some(exe.clone()), None, &same_text, windows);
        assert_eq!(program.word, install::shown_word(text, windows));
        assert_eq!(program.path, exe);
    }
}

#[test]
fn a_program_path_with_a_command_substitution_is_named_in_single_quotes() {
    let exe = PathBuf::from("/srv/$(example)/tokendealer");
    let program = program_from(Some(exe), None, &same_text, false);
    assert_eq!(program.word, "'/srv/$(example)/tokendealer'");
}

#[test]
fn a_process_that_cannot_tell_where_it_was_started_from_goes_by_its_name() {
    let program = program_from(None, None, &same_text, false);
    let expected = Program {
        path: PathBuf::from("tokendealer"),
        word: "tokendealer".to_string(),
    };
    assert_eq!(program, expected);
}

#[test]
fn a_path_that_does_not_exist_is_the_same_file_as_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    assert!(!same_file(&missing, &missing));
}

#[cfg(unix)]
#[test]
fn a_link_and_the_file_it_leads_to_are_the_same_file() {
    let dir = tempfile::tempdir().unwrap();
    let (real, link) = (dir.path().join("real"), dir.path().join("link"));
    fs::write(&real, "").unwrap();
    fs::write(dir.path().join("other"), "").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(same_file(&link, &real));
    assert!(!same_file(&link, &dir.path().join("other")));
}

#[test]
fn an_error_is_printed_as_the_program_name_and_the_message_with_its_exit_code() {
    let output = Output::failure(&Error::Policy("no profile".to_string()));
    let expected = Output {
        stdout: String::new(),
        stderr: "tokendealer: refused: no profile\n".to_string(),
        code: 3,
    };
    assert_eq!(output, expected);
}

#[test]
fn a_mistake_on_the_command_line_ends_with_exit_code_2_on_standard_error() {
    let output = command(&args(&["tokendealer", "example-command"]));
    assert_eq!((output.code, output.stdout.as_str()), (2, ""));
    assert!(
        output.stderr.starts_with("tokendealer: error: "),
        "{output:?}"
    );
}

#[test]
fn help_goes_to_standard_output_and_is_a_success() {
    let output = command(&args(&["tokendealer", "--help"]));
    assert_eq!((output.code, output.stderr.as_str()), (0, ""));
    assert!(
        output.stdout.contains("Usage: tokendealer <COMMAND>"),
        "{output:?}"
    );
}

#[test]
fn the_example_configuration_is_printed_as_it_is() {
    let output = command(&args(&["tokendealer", "config", "example"]));
    assert_eq!(output, Output::text(config::EXAMPLE.to_string()));
}

#[test]
fn the_line_about_a_fault_is_one_line_whatever_the_message_holds() {
    let error = Error::Usage("first\nsecond\u{1b}[31m\ttab".to_string());
    assert_eq!(fault_line(&error), "tokendealer: first second [31m tab\n");
}

#[test]
fn a_chained_command_can_get_all_of_the_time_it_is_said_to_have() {
    assert_eq!(
        chain_limit(Duration::ZERO, HOOK_DEADLINE_MS),
        Duration::from_millis(CHAIN_TIMEOUT_MS)
    );
}

#[test]
fn a_longer_deadline_gives_a_chained_command_longer_and_keeps_the_reserve() {
    let limit = chain_limit(Duration::ZERO, 10_000);
    assert_eq!(limit, Duration::from_millis(10_000 - CHAIN_RESERVE_MS));
}

#[test]
fn without_the_test_variable_the_deadline_is_the_promised_one() {
    assert_eq!(deadline_from(None), HOOK_DEADLINE_MS);
    for no_number in ["", "soon", "-1"] {
        assert_eq!(deadline_from(Some(no_number)), HOOK_DEADLINE_MS);
    }
}

#[test]
fn the_test_variable_can_only_lengthen_the_deadline_and_only_in_a_debug_build() {
    assert_eq!(deadline_from(Some("10")), HOOK_DEADLINE_MS);
    let expected = if cfg!(debug_assertions) {
        30_000
    } else {
        HOOK_DEADLINE_MS
    };
    assert_eq!(deadline_from(Some("30000")), expected);
}

#[test]
fn at_the_deadline_the_watchdog_waits_for_an_answer_that_is_being_written() {
    let emitted = Mutex::new(false);
    let writing = Duration::from_millis(300);
    let (taken, waited) = (mpsc::channel(), Instant::now());
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut guard = emitted.lock().unwrap();
            taken.0.send(()).unwrap();
            thread::sleep(writing);
            *guard = true;
        });
        taken.1.recv().unwrap();
        let found = at_deadline(&emitted, Duration::from_secs(30));
        assert!(matches!(found, AtDeadline::Written), "{found:?}");
    });
    assert!(waited.elapsed() >= writing);
}

#[test]
fn at_the_deadline_the_watchdog_keeps_an_answer_from_being_started() {
    let emitted = Mutex::new(false);
    let found = at_deadline(&emitted, Duration::from_secs(30));
    assert!(matches!(found, AtDeadline::Unwritten(_)), "{found:?}");
    assert!(emitted.try_lock().is_err());
}

#[test]
fn at_the_deadline_the_watchdog_waits_no_longer_than_its_patience() {
    let emitted = Mutex::new(false);
    let _writing = emitted.lock().unwrap();
    let found = at_deadline(&emitted, Duration::from_millis(50));
    assert!(matches!(found, AtDeadline::Stuck), "{found:?}");
}

#[test]
fn the_time_of_a_chained_command_ends_a_reserve_before_the_deadline() {
    assert_eq!(CHAIN_TIMEOUT_MS + CHAIN_RESERVE_MS, HOOK_DEADLINE_MS);
}

#[test]
fn a_chained_command_gets_what_the_deadline_leaves_after_the_reserve() {
    let usable = HOOK_DEADLINE_MS - CHAIN_RESERVE_MS;
    for elapsed in [0, 1, 250, usable - 1] {
        let expected = usable - elapsed;
        assert_eq!(
            chain_limit(Duration::from_millis(elapsed), HOOK_DEADLINE_MS),
            Duration::from_millis(expected),
            "{elapsed}"
        );
    }
}

#[test]
fn a_chained_command_gets_no_time_once_the_reserve_is_reached() {
    let usable = HOOK_DEADLINE_MS - CHAIN_RESERVE_MS;
    for elapsed in [usable, usable + 1, HOOK_DEADLINE_MS * 10] {
        assert_eq!(
            chain_limit(Duration::from_millis(elapsed), HOOK_DEADLINE_MS),
            Duration::ZERO
        );
    }
}

#[test]
fn our_segment_is_joined_onto_the_last_line_of_the_chained_output() {
    assert_eq!(
        joined(Some("first\nsecond\n"), Some("private")),
        "first\nsecond | private\n"
    );
}

#[test]
fn a_status_line_of_one_part_is_that_part() {
    assert_eq!(joined(Some("chained\n\n"), None), "chained\n");
    assert_eq!(joined(None, Some("private")), "private\n");
    assert_eq!(joined(Some("  \n"), Some("private")), "private\n");
}

#[test]
fn a_status_line_of_no_part_is_nothing_at_all() {
    assert_eq!(joined(None, None), "");
    assert_eq!(joined(Some("\n"), None), "");
}

/// An input that must not be asked: the task is in the arguments.
fn unread() -> Result<String> {
    Err(Error::Client("standard input was read".to_string()))
}

#[test]
fn the_task_is_the_arguments_joined_with_spaces() {
    let words = ["Summarise".to_string(), "the README.".to_string()];
    assert_eq!(task_text(&words, unread).unwrap(), "Summarise the README.");
}

#[test]
fn without_arguments_the_task_is_read_from_the_input() {
    let input = || Ok("Summarise the README.\n".to_string());
    assert_eq!(task_text(&[], input).unwrap(), "Summarise the README.\n");
}

#[test]
fn a_task_on_standard_input_is_read_up_to_its_bound() {
    let task = bounded_task("Summarise the README.".as_bytes(), 21).unwrap();
    assert_eq!(task, "Summarise the README.");
    let error = bounded_task("Summarise the README.".as_bytes(), 20).unwrap_err();
    assert!(matches!(error, Error::Usage(_)), "{error:?}");
    assert!(
        error.to_string().contains("longer than 20 bytes"),
        "{error}"
    );
    let big = vec![b'a'; 1024 * 1024 + 1];
    let error = bounded_task(&big[..], 1024 * 1024).unwrap_err();
    assert!(error.to_string().contains("longer than 1 MiB"), "{error}");
    assert!(bounded_task(&big[..1024 * 1024], 1024 * 1024).is_ok());
}

#[test]
fn a_task_that_is_not_utf8_is_refused_as_unreadable() {
    let error = bounded_task(&b"\xff\xfe"[..], 20).unwrap_err();
    assert!(matches!(error, Error::Client(_)), "{error:?}");
}

#[test]
fn a_task_of_white_space_is_a_usage_error() {
    let blank = [" ".to_string(), "\t".to_string()];
    for result in [
        task_text(&blank, unread),
        task_text(&[], || Ok("\n".to_string())),
    ] {
        assert_eq!(result.unwrap_err().exit_code(), 2);
    }
}

/// A plan for the file `hooks.json` that turns `before` into `content`.
fn file_plan(before: Option<&str>, content: &str, backup: bool) -> FilePlan {
    FilePlan {
        path: PathBuf::from("/home/example-user/.example/hooks.json"),
        content: content.to_string(),
        what: "example hooks".to_string(),
        before: before.map(str::to_string),
        backup,
    }
}

#[test]
fn a_plan_changes_something_unless_the_file_is_as_planned_or_absent_as_planned() {
    assert!(changes(&file_plan(None, "new\n", false)));
    assert!(changes(&file_plan(Some("old\n"), "new\n", true)));
    assert!(changes(&file_plan(Some("old\n"), "", false)));
    assert!(!changes(&file_plan(Some("same\n"), "same\n", true)));
    assert!(!changes(&file_plan(None, "", false)));
}

/// The line `install --apply` prints for a plan that ended in `changed`
/// with this backup.
fn outcome_of(plan: &FilePlan, changed: bool, backup: Option<&str>) -> String {
    let outcome = Outcome {
        path: plan.path.clone(),
        changed,
        backup: backup.map(PathBuf::from),
    };
    outcome_line(plan, &outcome)
}

#[test]
fn the_line_about_an_applied_file_says_what_happened_and_where_the_backup_is() {
    let path = "/home/example-user/.example/hooks.json";
    let backup = "/home/example-user/.example/hooks.json.tokendealer-backup-1800000000";
    let written = file_plan(Some("old\n"), "new\n", true);
    let lines = [
        outcome_of(&written, true, Some(backup)),
        outcome_of(&file_plan(None, "new\n", false), true, None),
        outcome_of(&file_plan(Some("old\n"), "", false), true, None),
        outcome_of(&written, false, None),
    ];
    let expected = [
        format!("{path}: written, backup at {backup}\n"),
        format!("{path}: written\n"),
        format!("{path}: removed\n"),
        format!("{path}: unchanged\n"),
    ];
    assert_eq!(lines, expected);
}

#[test]
fn a_configuration_at_its_defaults_lists_no_setting() {
    let config = Config::parse(CONFIG).unwrap();
    assert_eq!(changed_settings(&config.settings), Vec::<String>::new());
}

#[test]
fn every_setting_that_differs_from_its_default_is_listed_with_its_value() {
    let text = "version = 1\n[settings]\nunknown_profile = \"block\"\n\
                    on_mismatch = \"ignore\"\nbrief = false\nwarn_at = [50]\n\
                    run_timeout_secs = 60\nmax_mode = \"full\"\nrun_metered = true\n\
                    env_clear = [\"EXAMPLE_*\"]\ndefault_profile = \"work\"\n\
                    [[profile]]\nname = \"work\"\n";
    let config = Config::parse(text).unwrap();
    let expected = [
        "unknown_profile = block",
        "default_profile = work",
        "on_mismatch = ignore",
        "brief = false",
        "warn_at = [50]",
        "run_timeout_secs = 60",
        "max_mode = full",
        "run_metered = true",
        "env_clear = EXAMPLE_*",
    ];
    assert_eq!(changed_settings(&config.settings), expected);
}

/// The home directory of the invented user, for rules read on text.
const HOME: &str = "/home/example-user";

/// The rules of `config` on a machine where `/home` is a link to
/// `/var/home`.
fn rules_behind_a_link(config: &Config) -> PathRules {
    // Worked out on the text, so that the answer is a Unix path on every
    // system the test runs on.
    let resolve = |path: &Path| {
        let text = path.to_string_lossy();
        match text.strip_prefix("/home/") {
            Some(below) => PathBuf::from(format!("/var/home/{below}")),
            None => path.to_path_buf(),
        }
    };
    PathRules::new(config, Path::new(HOME), false, &resolve, &|_| false)
}

/// What `config check` reports for `config` on a machine where every
/// rule is spelled on disk as it is written.
fn report_of(config: &Config) -> String {
    let as_written = &Path::to_path_buf;
    let rules = PathRules::new(config, Path::new(HOME), false, as_written, &|_| false);
    let file = Path::new("/home/example-user/config.toml");
    config_report(file, config, &rules)
}

#[test]
fn a_paths_rule_that_is_spelled_otherwise_on_disk_says_what_it_is_matched_as() {
    let config = Config::parse(CONFIG).unwrap();
    let rules = rules_behind_a_link(&config);
    let rerouted = rules.rerouted(&config, false);
    let line = profile_line(&config.profiles[0], &rerouted);
    let expected = "work: paths ~/work/* (matched as /var/home/example-user/work/*)";
    assert_eq!(line, expected);
}

#[test]
fn a_paths_rule_that_is_spelled_on_disk_as_written_is_shown_alone() {
    let config = Config::parse(CONFIG).unwrap();
    assert!(report_of(&config).contains("  work: paths ~/work/*\n"));
}

#[test]
fn a_pot_with_a_label_is_listed_with_it() {
    let text = CONFIG.replace(
        "id = \"kiro-work\"",
        "id = \"kiro-work\"\nlabel = \"Kiro (Example team)\"",
    );
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        pot_line(&config.pots[0]),
        "kiro-work (Kiro (Example team)): kiro, profiles work, flat"
    );
}

#[test]
fn a_pot_without_a_label_is_listed_by_its_id_alone() {
    let config = Config::parse(CONFIG).unwrap();
    assert_eq!(
        pot_line(&config.pots[0]),
        "kiro-work: kiro, profiles work, flat"
    );
}

/// Where things are on a machine whose configuration file is expected
/// below `root`, in a directory that is not there yet.
fn dirs_below(root: &Path) -> Dirs {
    Dirs {
        home: root.join("home"),
        config_file: root.join("config").join("tokendealer").join("config.toml"),
        state_dir: root.join("state"),
    }
}

#[test]
fn config_init_writes_the_example_and_creates_the_directory_for_it() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    config_init(&dirs, NAME).unwrap();
    assert_eq!(
        fs::read_to_string(&dirs.config_file).unwrap(),
        config::EXAMPLE
    );
}

#[cfg(unix)]
#[test]
fn config_init_makes_the_file_and_its_new_directories_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    config_init(&dirs, NAME).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dirs.config_file), 0o600);
    let dir = dirs.config_file.parent().unwrap();
    assert_eq!(mode(dir), 0o700);
    assert_eq!(mode(dir.parent().unwrap()), 0o700);
}

#[test]
fn config_init_says_where_the_file_is_and_what_to_run_next() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    let expected = format!(
        "{}: written; edit it, then run: tokendealer config check\n",
        dirs.config_file.display()
    );
    assert_eq!(config_init(&dirs, NAME).unwrap(), Output::text(expected));
}

#[test]
fn config_init_refuses_to_write_over_a_file_that_is_there() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    fs::create_dir_all(dirs.config_file.parent().unwrap()).unwrap();
    fs::write(&dirs.config_file, "version = 1\n").unwrap();
    let error = config_init(&dirs, NAME).unwrap_err();
    assert_eq!(error.exit_code(), 4);
    assert!(error.to_string().contains("is there already"), "{error}");
    assert_eq!(
        fs::read_to_string(&dirs.config_file).unwrap(),
        "version = 1\n"
    );
}

#[test]
fn config_init_below_a_file_says_which_file_is_in_the_way() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    // A file where the directory of the configuration should be made.
    let blocker = root.path().join("config");
    fs::write(&blocker, "").unwrap();
    let error = config_init(&dirs, NAME).unwrap_err();
    let expected = format!(
        "configuration: {} is a file, so no directory can be made there for {}; move the \
             file away, or name another place for the configuration in TOKENDEALER_CONFIG",
        blocker.display(),
        dirs.config_file.display()
    );
    assert_eq!(error.to_string(), expected);
}

#[test]
fn config_init_below_a_file_writes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    let blocker = root.path().join("config");
    fs::write(&blocker, "kept").unwrap();
    assert!(config_init(&dirs, NAME).is_err());
    assert_eq!(fs::read_to_string(&blocker).unwrap(), "kept");
}

#[test]
fn a_path_without_a_file_on_its_way_has_nothing_in_the_way() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("config").join("tokendealer");
    assert_eq!(file_in_the_way(&dir), None);
}

#[test]
fn what_config_init_writes_is_a_configuration_config_check_accepts() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    config_init(&dirs, NAME).unwrap();
    assert_eq!(config_check(&dirs).unwrap().code, 0);
}

#[test]
fn config_init_creates_no_state_directory() {
    let root = tempfile::tempdir().unwrap();
    let dirs = dirs_below(root.path());
    config_init(&dirs, NAME).unwrap();
    assert!(!dirs.state_dir.exists());
}

#[test]
fn a_timeout_of_zero_seconds_is_a_usage_error() {
    let line = args(&["tokendealer", "run", "--timeout", "0", "--", "Example"]);
    let output = command(&line);
    assert_eq!((output.code, output.stdout.as_str()), (2, ""), "{output:?}");
    assert!(
        output.stderr.contains("give it at least 1 second"),
        "{output:?}"
    );
}

#[test]
fn a_timeout_that_is_no_number_is_a_usage_error() {
    let line = args(&["tokendealer", "run", "--timeout", "soon", "--", "Example"]);
    assert_eq!(command(&line).code, 2);
}

#[test]
fn a_model_without_a_pot_is_a_usage_error() {
    let line = args(&["tokendealer", "run", "--model", "auto", "--", "Example"]);
    let refused = command(&line);
    assert_eq!(refused.code, 2);
    assert!(refused.stderr.contains("--pot"), "{}", refused.stderr);
}

#[test]
fn a_timeout_of_one_second_is_taken() {
    let line = args(&["tokendealer", "run", "--timeout", "1", "--", "Example"]);
    let parsed = Cli::try_parse_from(line).unwrap();
    let timeout = match parsed.command {
        Command::Run(run) => run.timeout,
        _ => None,
    };
    assert_eq!(timeout, Some(1));
}

#[test]
fn the_help_of_next_says_which_pot_it_prints_and_that_run_asks_more() {
    let line = args(&["tokendealer", "next", "--help"]);
    let help = command(&line).stdout;
    assert!(help.contains("first usable pot of the profile"), "{help}");
    assert!(
        help.contains("not always where `run` sends a task"),
        "{help}"
    );
}

#[test]
fn a_changed_text_is_named_and_never_repeated() {
    let text = "version = 1\n[settings]\ntemplate = \"Example wrapper: {task}\"\n\
                    [settings.texts]\nask = \"Example question: {profiles}\"\n";
    let config = Config::parse(text).unwrap();
    let report = report_of(&config);
    assert!(
        report.ends_with("  template: changed\n  texts.ask: changed\n"),
        "{report}"
    );
    assert!(!report.contains("Example wrapper") && !report.contains("Example question"));
}

#[test]
fn a_configuration_without_profiles_and_pots_says_none() {
    let config = Config::parse("version = 1\n").unwrap();
    let report = report_of(&config);
    let expected = "/home/example-user/config.toml: ok\nprofiles: none\npots: none\n\
                        settings that differ from the defaults: none\n";
    assert_eq!(report, expected);
}

#[test]
fn a_profile_without_rules_is_said_to_need_a_pin_or_the_default() {
    let config = Config::parse("version = 1\n[[profile]]\nname = \"work\"\n").unwrap();
    let line = profile_line(&config.profiles[0], &[]);
    assert_eq!(
        line,
        "work: no rules, so only a pin or the default selects it"
    );
}

#[test]
fn a_missing_configuration_file_is_told_from_one_that_does_not_parse() {
    let missing = Rig::new(None);
    let broken = Rig::new(Some("version = "));
    let kind = |rig: &Rig| match configuration(&rig.dir.path().join("config.toml")) {
        Configuration::Loaded(_) => "loaded",
        Configuration::Missing => "missing",
        Configuration::Broken => "broken",
    };
    let kinds = [kind(&missing), kind(&broken), kind(&Rig::configured())];
    assert_eq!(kinds, ["missing", "broken", "loaded"]);
}

#[test]
fn a_directory_in_place_of_the_configuration_file_counts_as_broken() {
    let rig = Rig::new(None);
    let file = rig.dir.path().join("config.toml");
    fs::create_dir(&file).unwrap();
    assert!(matches!(configuration(&file), Configuration::Broken));
}

/// What a Claude Code hook answers on `rig` for `event` in `cwd`.
fn claude_hook(rig: &Rig, event: &str, cwd: &Path) -> Output {
    let payload = claude_payload(event, cwd);
    rig.scene(cwd, |scene| {
        hook(scene, ClientKind::ClaudeCode, None, &payload)
    })
    .unwrap()
}

#[test]
fn a_hook_answers_nothing_while_there_is_no_configuration_file() {
    let rig = Rig::new(None);
    let cwd = rig.dir("elsewhere");
    assert_eq!(claude_hook(&rig, "SessionStart", &cwd), Output::default());
    // Not even the state directory is created for it.
    assert!(!rig.dir.path().join("state").exists());
}

#[test]
fn a_session_start_is_told_once_that_the_configuration_cannot_be_read() {
    let rig = Rig::new(Some("version = "));
    let cwd = rig.dir("elsewhere");
    let answer: serde_json::Value =
        serde_json::from_str(&claude_hook(&rig, "SessionStart", &cwd).stdout).unwrap();
    let expected = "[tokendealer] The configuration cannot be read, so no profile rules are \
                        applied. Run: tokendealer config check";
    assert_eq!(
        answer["hookSpecificOutput"]["additionalContext"],
        json!(expected)
    );
    assert_eq!(
        claude_hook(&rig, "UserPromptSubmit", &cwd),
        Output::default()
    );
}

#[test]
fn a_handed_over_task_hears_nothing_about_a_broken_configuration() {
    let mut rig = Rig::new(Some("version = "));
    rig.env
        .insert(dealer::DEPTH_ENV.to_string(), "1".to_string());
    let cwd = rig.dir("elsewhere");
    assert_eq!(claude_hook(&rig, "SessionStart", &cwd), Output::default());
}

#[test]
fn a_hook_passes_the_exit_code_of_the_adapter_on() {
    let config = CONFIG.replace(
        "version = 1",
        "version = 1\nsettings.unknown_profile = \"block\"",
    );
    let rig = Rig::new(Some(&config));
    let cwd = rig.dir("elsewhere");
    let payload = json!({ "hook_event_name": "PreToolUse", "cwd": cwd.to_string_lossy() });
    let answer = rig
        .scene(&cwd, |scene| {
            hook(scene, ClientKind::Kiro, None, &payload.to_string())
        })
        .unwrap();
    assert_eq!((answer.code, answer.stdout.as_str()), (2, ""));
    assert!(
        answer.stderr.starts_with("tokendealer: no profile is set"),
        "{answer:?}"
    );
}

#[test]
fn a_hook_payload_that_cannot_be_read_is_an_error_for_the_caller_to_swallow() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let answer = rig.scene(&cwd, |scene| {
        hook(scene, ClientKind::Copilot, None, "[1, 2]")
    });
    assert!(matches!(answer, Err(Error::Client(_))));
}

/// The JSON of a status line for a session in `cwd`, when it names one,
/// whose five-hour window is `used_percent` used.
fn status_payload(cwd: Option<&Path>, used_percent: u32) -> String {
    json!({
        "session_id": "example-session-1",
        "cwd": cwd.map(Path::to_string_lossy),
        "rate_limits": { "five_hour": { "used_percentage": used_percent } },
    })
    .to_string()
}

#[test]
fn the_status_line_stores_the_reading_under_the_pot_of_the_session() {
    let rig = Rig::configured();
    let cwd = rig.dir("src/example");
    let payload = status_payload(Some(&cwd), 25);
    let stored = rig.world(&cwd, |world| {
        status_segment(world, &cwd, &payload);
        world.store.reading("claude-private").unwrap().unwrap()
    });
    assert_eq!((stored.observed_at, stored.windows[0].used), (NOW, 0.25));
    assert_eq!(stored.source, claude::SOURCE);
}

#[test]
fn a_status_line_that_names_no_directory_is_judged_where_it_was_started() {
    let rig = Rig::configured();
    let cwd = rig.dir("src/example");
    let payload = status_payload(None, 25);
    let segment = rig.world(&cwd, |world| status_segment(world, &cwd, &payload));
    assert_eq!(segment, "private | claude-private 5h 75% left");
}

#[test]
fn the_status_line_ranks_on_stored_readings_and_asks_no_client() {
    let rig = Rig::configured();
    let cwd = rig.dir("work/example");
    // A log the Kiro adapter would count if it were asked.
    let log = rig
        .dir(".kiro/sessions/workspace-a/sess_1")
        .join("messages.jsonl");
    fs::write(log, "").unwrap();
    let payload = status_payload(Some(&cwd), 25);
    let segment = rig.world(&cwd, |world| {
        world.store.put_reading(&reading("kiro-work", 0.5)).unwrap();
        status_segment(world, &cwd, &payload)
    });
    let expected = "!! work on claude-private | claude-private 5h 75% left | next kiro-work 50%";
    assert_eq!(segment, expected);
    assert!(!rig.dir.path().join("state/kiro").exists());
}

/// What the status line prints for a session in `below_home` on a
/// machine whose state cannot be read: a file stands where the state
/// directory should be, so nothing below it can be read or written.
fn status_line_without_state(below_home: &str) -> Output {
    let rig = Rig::configured();
    fs::write(rig.dir.path().join("state"), "").unwrap();
    let cwd = rig.dir(below_home);
    rig.scene(&cwd, |scene| {
        statusline(scene, None, &status_payload(Some(&cwd), 25), Instant::now())
    })
}

#[test]
fn a_state_directory_that_cannot_be_used_shows_as_no_profile_where_no_rule_answers() {
    let output = status_line_without_state("elsewhere");
    assert_eq!(output, Output::text("?\n".to_string()));
}

#[test]
fn the_status_line_shows_the_profile_a_rule_gives_while_the_state_cannot_be_read() {
    let output = status_line_without_state("src/example");
    assert_eq!(output, Output::text("private\n".to_string()));
}

#[test]
fn the_status_line_warns_of_a_mismatch_by_a_rule_while_the_state_cannot_be_read() {
    let output = status_line_without_state("work/example");
    let expected = "!! work on claude-private | next kiro-work\n";
    assert_eq!(output, Output::text(expected.to_string()));
}

#[test]
fn a_command_that_no_session_started_marks_no_pot_and_no_mismatch() {
    let rig = Rig::configured();
    let cwd = rig.dir("work/example");
    let table = rig.world(&cwd, |world| status(world, &cwd, false, None, false));
    let expected = "profile: work (directory matches ~/work/*)\n\
                        #  pot        client  left  resets  note\n\
                        1  kiro-work  kiro    -     -       nothing known yet\n";
    assert_eq!(table.unwrap().stdout, expected);
}

#[test]
fn status_marks_a_calling_session_on_a_pot_outside_its_profile() {
    let mut rig = Rig::configured();
    let session = "CLAUDE_CODE_SESSION_ID".to_string();
    rig.env.insert(session, "example-session-1".to_string());
    let cwd = rig.dir("work/example");
    let answer = rig.world(&cwd, |world| status(world, &cwd, true, None, true));
    let answer: serde_json::Value = serde_json::from_str(&answer.unwrap().stdout).unwrap();
    assert_eq!(
        (&answer["own_pot"], &answer["mismatch"]),
        (&json!("claude-private"), &json!(true))
    );
}

#[test]
fn status_for_the_profile_that_applies_anyway_keeps_its_real_reason() {
    let rig = Rig::configured();
    let cwd = rig.dir("work/example");
    let table = rig.world(&cwd, |world| {
        status(world, &cwd, false, Some("work"), false)
    });
    let table = table.unwrap().stdout;
    assert!(
        table.starts_with("profile: work (directory matches ~/work/*)\n"),
        "{table}"
    );
}

#[test]
fn status_as_json_names_another_profile_with_the_reason_that_it_was_named() {
    let rig = Rig::configured();
    let cwd = rig.dir("work/example");
    let answer = rig.world(&cwd, |world| {
        status(world, &cwd, true, Some("private"), false)
    });
    let answer: serde_json::Value = serde_json::from_str(&answer.unwrap().stdout).unwrap();
    let expected = json!({ "name": "private", "because": NAMED_BECAUSE });
    assert_eq!(answer["profile"], expected);
    assert_eq!(answer["pots"][0]["id"], json!("claude-private"));
}

#[test]
fn next_for_a_profile_without_pots_says_that_it_has_none() {
    let config = format!("{CONFIG}\n[[profile]]\nname = \"example\"\n");
    let rig = Rig::new(Some(&config));
    let cwd = rig.dir("elsewhere");
    let refused = rig.world(&cwd, |world| next(world, &cwd, Some("example")));
    let expected = "refused: the profile example has no pots; give it one in the configuration";
    assert_eq!(refused.unwrap_err().to_string(), expected);
}

#[test]
fn next_without_a_profile_names_the_command_that_pins_one() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let refused = rig
        .world(&cwd, |world| next(world, &cwd, None))
        .unwrap_err();
    assert_eq!(refused.exit_code(), 3);
    assert!(
        refused
            .to_string()
            .ends_with("tokendealer profile set <name>"),
        "{refused}"
    );
}

#[test]
fn profile_show_for_a_named_directory_leaves_the_pin_of_the_session_out() {
    let mut rig = Rig::configured();
    let session = "CLAUDE_CODE_SESSION_ID".to_string();
    rig.env.insert(session, "example-session-1".to_string());
    let (cwd, other) = (rig.dir("elsewhere"), rig.dir("other"));
    let shown = rig.world(&cwd, |world| {
        pin_session(
            world,
            ClientKind::ClaudeCode,
            "example-session-1",
            "private",
        )
        .unwrap();
        let here = profile_show(world, &cwd, None).unwrap().stdout;
        let there = profile_show(world, &cwd, Some(&other)).unwrap().stdout;
        (here, there)
    });
    assert_eq!(shown.0, "private (pinned to this session)\n");
    assert!(shown.1.starts_with("none (no rule matches"), "{}", shown.1);
}

#[test]
fn refresh_says_so_when_a_client_printed_no_usage() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let line = rig.world(&cwd, |world| refreshed_line(world, "kiro-work", None));
    assert_eq!(
        line,
        "kiro-work: the client kiro (kiro-cli) printed no usage"
    );
}

/// The [`CONFIG`] with its Kiro pot turned into a Copilot pot, whose
/// client has no command that prints usage.
fn copilot_config() -> String {
    let config = CONFIG.replace("client = \"kiro\"", "client = \"copilot\"");
    config.replace(
        "profiles = [\"work\"]",
        "profiles = [\"work\"]\nrequire = [{ file = \"~/.copilot/config.json\" }]",
    )
}

#[test]
fn refresh_of_a_named_pot_whose_client_prints_no_usage_names_the_pot_and_the_client() {
    let rig = Rig::new(Some(&copilot_config()));
    let cwd = rig.dir("elsewhere");
    let named = ["kiro-work".to_string()];
    let output = rig.world(&cwd, |world| refresh(world, &named)).unwrap();
    let expected = "kiro-work: the client copilot has no command that prints its usage\n";
    assert_eq!(output, Output::text(expected.to_string()));
}

#[test]
fn refresh_shows_a_pot_on_its_new_reading() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let new = Some(reading("kiro-work", 0.25));
    let line = rig.world(&cwd, |world| refreshed_line(world, "kiro-work", new));
    assert_eq!(line, "kiro-work (75% left, resets in 1d)");
}

#[test]
fn refresh_without_a_client_that_prints_usage_says_so() {
    let rig = Rig::new(Some(&copilot_config()));
    let cwd = rig.dir("elsewhere");
    let output = rig.world(&cwd, |world| refresh(world, &[])).unwrap();
    assert_eq!(
        output,
        Output::text("no pot has a client that prints its usage\n".to_string())
    );
}

#[test]
fn a_command_a_person_started_waits_seconds_for_the_lock_and_a_hook_does_not() {
    let rig = Rig::configured();
    let cwd = rig.dir("elsewhere");
    let waits = |caller: Caller| {
        rig.scene(&cwd, |scene| {
            let config = Config::load(&scene.dirs.config_file).unwrap();
            scene
                .with_world(&config, None, caller, |world| Ok(world.store.lock_wait()))
                .unwrap()
        })
    };
    assert_eq!(waits(Caller::Person), store::PATIENT_LOCK_WAIT);
    assert_eq!(waits(Caller::Client), Duration::from_millis(250));
    let in_world = rig.scene(&cwd, |scene| {
        let wait = std::cell::Cell::new(Duration::ZERO);
        scene
            .in_world(|world| {
                wait.set(world.store.lock_wait());
                Ok(Output::default())
            })
            .unwrap();
        wait.get()
    });
    assert_eq!(in_world, store::PATIENT_LOCK_WAIT);
}

#[test]
fn a_dry_run_is_returned_as_text_and_not_printed_on_the_way() {
    let mut rig = Rig::configured();
    let bin = rig.dir("bin");
    installed(&bin, "kiro-cli");
    rig.env
        .insert("PATH".to_string(), bin.to_string_lossy().into_owned());
    let cwd = rig.dir("work/example");
    let request = RunRequest {
        profile: None,
        pot: Some("kiro-work".to_string()),
        mode: RunMode::Read,
        task: "Summarise the README.".to_string(),
        cwd: cwd.clone(),
        timeout_secs: None,
        model: None,
    };
    let output = rig
        .world(&cwd, |world| hand_over(world, &request, true))
        .unwrap();
    assert!(
        output.stdout.starts_with("pot: kiro-work (profile work)\n"),
        "{output:?}"
    );
    assert!(output.stdout.ends_with('\n') && !output.stdout.contains("README"));
}
