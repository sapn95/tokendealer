//! Planning the hook file that install writes and removes.

use super::*;

/// Where the program is installed in the fixtures.
fn exe() -> &'static Path {
    Path::new("/usr/local/bin/tokendealer")
}

/// The hook file, whatever the settings are.
const HOOK_FILE_TEXT: &str = r#"{
  "version": 1,
  "hooks": {
    "userPromptSubmitted": [
      {
        "type": "command",
        "bash": "/usr/local/bin/tokendealer hook copilot userPromptSubmitted",
        "powershell": "/usr/local/bin/tokendealer hook copilot userPromptSubmitted",
        "timeoutSec": 5
      }
    ],
    "preToolUse": [
      {
        "type": "command",
        "bash": "/usr/local/bin/tokendealer hook copilot preToolUse || true",
        "powershell": "/usr/local/bin/tokendealer hook copilot preToolUse; exit 0",
        "timeoutSec": 5
      }
    ]
  }
}
"#;

/// The plans for installing into `home`.
fn install(config: &Config, home: &Path) -> Vec<FilePlan> {
    Copilot.install_plan(config, exe(), home, false).unwrap()
}

/// The names of the events a planned hook file asks for, in file order.
fn hooked(plan: &FilePlan) -> Vec<String> {
    let file: Value = serde_json::from_str(&plan.content).unwrap();
    file["hooks"].as_object().unwrap().keys().cloned().collect()
}

#[test]
fn without_a_copilot_pot_the_hook_file_goes_into_the_default_directory() {
    let plans = install(&config(""), home());
    let expected = home().join(DEFAULT_HOME).join("hooks").join(HOOK_FILE);
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].path, expected);
}

#[test]
fn each_distinct_directory_of_the_copilot_pots_gets_one_hook_file() {
    let pots = [
        pot_table("copilot-work", "home = \"~/.copilot-work\""),
        pot_table("copilot-other", "home = \"~/.copilot-other\""),
        // The same directory as the first, written another way.
        pot_table("copilot-again", "home = \"~/.copilot-work/\""),
    ];
    let plans = install(&config(&pots.concat()), home());
    let paths: Vec<PathBuf> = plans.into_iter().map(|plan| plan.path).collect();
    let hook_file = |dir: &str| home().join(dir).join("hooks").join(HOOK_FILE);
    assert_eq!(
        paths,
        [hook_file(".copilot-work"), hook_file(".copilot-other")]
    );
}

#[test]
fn the_pots_of_other_clients_get_no_copilot_hook_file() {
    let kiro = "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\nhome = \"~/.kiro-work\"\n";
    let plans = install(&config(kiro), home());
    let expected = home().join(DEFAULT_HOME).join("hooks").join(HOOK_FILE);
    assert_eq!(
        plans.into_iter().map(|plan| plan.path).collect::<Vec<_>>(),
        [expected]
    );
}

#[test]
fn the_hook_file_is_pretty_json_with_both_shells_and_a_final_newline() {
    let plans = install(&config(""), home());
    assert_eq!(plans[0].content, HOOK_FILE_TEXT);
}

#[test]
fn each_command_is_quoted_for_the_shell_that_will_read_it() {
    let exe = Path::new("/home/example user/bin/tokendealer");
    let plans = Copilot
        .install_plan(&config(""), exe, home(), false)
        .unwrap();
    let file: Value = serde_json::from_str(&plans[0].content).unwrap();
    let entry = &file["hooks"]["userPromptSubmitted"][0];
    let command = |shell| {
        let event = Some("userPromptSubmitted");
        install::hook_command(exe, shell, ClientKind::Copilot, event).unwrap()
    };
    assert_eq!(entry["bash"], command(Shell::Posix));
    assert_eq!(entry["powershell"], command(Shell::PowerShell));
    assert_ne!(entry["bash"], entry["powershell"]);
}

#[test]
fn every_configuration_gets_the_tool_hook() {
    // A project file can tighten any of these to a refusal, and the hook
    // decides from the settings of the directory it runs in.
    for settings in [
        "",
        "[settings]\nunknown_profile = \"ignore\"\non_mismatch = \"ignore\"\n",
        "[settings]\nunknown_profile = \"block\"\n",
        "[settings]\non_mismatch = \"block\"\n",
        "[settings]\non_mismatch = \"handover\"\n",
    ] {
        let plans = install(&config(settings), home());
        assert_eq!(
            hooked(&plans[0]),
            ["userPromptSubmitted", "preToolUse"],
            "{settings}"
        );
    }
}

#[test]
fn every_hook_that_is_installed_can_say_something_or_refuse_something() {
    // A session-start hook can do neither: what it answers reaches nobody.
    let settings = "[settings]\non_mismatch = \"block\"\n";
    for config in [config(""), config(settings)] {
        for name in hooked(&install(&config, home())[0]) {
            let kind = Copilot.parse_event(Some(&name), "{}").unwrap().kind;
            assert!(
                Copilot.takes_context(kind) || Copilot.can_block(kind),
                "{name}"
            );
        }
    }
}

#[test]
fn every_event_the_hook_file_names_is_read_back_as_that_event() {
    let settings = "[settings]\non_mismatch = \"block\"\n";
    let plans = install(&config(settings), home());
    let file: Value = serde_json::from_str(&plans[0].content).unwrap();
    let kinds = [EventKind::PromptSubmit, EventKind::PreToolUse];
    for ((name, entries), kind) in file["hooks"].as_object().unwrap().iter().zip(kinds) {
        // The tool hook ends in `|| true`, which the shell reads, not us.
        let command = entries[0]["bash"].as_str().unwrap();
        let command = command.strip_suffix(" || true").unwrap_or(command);
        let event_arg = command.split(' ').next_back();
        assert_eq!(event_arg, Some(name.as_str()));
        let event = Copilot.parse_event(event_arg, "{}").unwrap();
        assert_eq!(event.kind, kind);
    }
}

#[test]
fn a_plan_for_a_missing_file_was_computed_from_nothing() {
    let machine = Machine::new();
    let plans = install(&config(""), &machine.home());
    assert_eq!(plans[0].before, None);
}

#[test]
fn a_plan_carries_the_content_the_file_has() {
    let machine = Machine::new();
    let file = machine
        .home()
        .join(DEFAULT_HOME)
        .join("hooks")
        .join(HOOK_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{\"version\":1,\"hooks\":{}}\n").unwrap();
    let plans = install(&config(""), &machine.home());
    assert_eq!(
        plans[0].before.as_deref(),
        Some("{\"version\":1,\"hooks\":{}}\n")
    );
}

#[test]
fn the_hook_file_is_ours_alone_and_gets_no_backup() {
    let plans = install(&config(""), home());
    assert!(!plans[0].backup);
}

#[test]
fn a_plan_says_in_one_line_what_the_file_is_for() {
    let plans = install(&config(""), home());
    assert!(!plans[0].what.is_empty());
    assert_eq!(plans[0].what.lines().count(), 1);
}

#[test]
fn installing_twice_changes_nothing_the_second_time() {
    let machine = Machine::new();
    for plan in install(&config(""), &machine.home()) {
        assert!(install::apply(&plan, now()).unwrap().changed);
    }
    let again = install(&config(""), &machine.home());
    assert_eq!(again[0].before.as_deref(), Some(HOOK_FILE_TEXT));
    assert!(!install::apply(&again[0], now()).unwrap().changed);
}

#[test]
fn removing_deletes_the_hook_file() {
    let machine = Machine::new();
    let installed = install(&config(""), &machine.home());
    install::apply(&installed[0], now()).unwrap();
    let removal = Copilot
        .install_plan(&config(""), exe(), &machine.home(), true)
        .unwrap();
    assert_eq!(removal.len(), 1);
    assert_eq!(
        (removal[0].content.as_str(), removal[0].backup),
        ("", false)
    );
    assert_eq!(removal[0].before.as_deref(), Some(HOOK_FILE_TEXT));
    assert!(install::apply(&removal[0], now()).unwrap().changed);
    assert!(!installed[0].path.exists());
}

#[test]
fn removing_a_hook_file_that_is_not_there_is_no_plan_at_all() {
    let machine = Machine::new();
    let removal = Copilot
        .install_plan(&config(""), exe(), &machine.home(), true)
        .unwrap();
    assert_eq!(removal, []);
}

#[test]
fn a_program_path_no_hook_file_can_hold_is_a_usage_error() {
    let error = Copilot
        .install_plan(&config(""), Path::new(""), home(), false)
        .unwrap_err();
    assert!(matches!(error, Error::Usage(_)));
}

#[test]
fn the_tool_hook_ends_with_exit_code_0_in_both_shells() {
    // The client denies a tool call whose hook fails, so a missing or broken
    // program must not stop every tool: the hook fails open.
    let plans = install(&config(""), home());
    let file: Value = serde_json::from_str(&plans[0].content).unwrap();
    let entry = &file["hooks"]["preToolUse"][0];
    assert!(entry["bash"].as_str().unwrap().ends_with(" || true"));
    assert!(entry["powershell"].as_str().unwrap().ends_with("; exit 0"));
    let prompt = &file["hooks"]["userPromptSubmitted"][0];
    assert!(!prompt["bash"].as_str().unwrap().contains("||"));
}

#[cfg(unix)]
#[test]
fn a_tool_hook_whose_program_is_gone_still_ends_with_exit_code_0() {
    let exe = Path::new("/nonexistent/example/tokendealer");
    let plans = Copilot
        .install_plan(&config(""), exe, home(), false)
        .unwrap();
    let file: Value = serde_json::from_str(&plans[0].content).unwrap();
    let bash = file["hooks"]["preToolUse"][0]["bash"]
        .as_str()
        .unwrap()
        .to_string();
    let status = std::process::Command::new("/bin/sh")
        .args(["-c", &bash])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}
