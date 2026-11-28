//! Discovery against fake homes and fake programs on a fake `PATH`.

use std::path::{Path, PathBuf};

use super::support::Fake;
use crate::clients::ClientKind;
use crate::setup::{ClientFinding, Discovery, HomeFinding, discover, report, tilde};

/// What was found of `kind`.
fn finding(found: &Discovery, kind: ClientKind) -> &ClientFinding {
    found.clients.iter().find(|c| c.kind == kind).unwrap()
}

#[test]
fn every_client_the_program_knows_is_looked_for() {
    let fake = Fake::new();
    let found = fake.machine(discover);
    let kinds: Vec<ClientKind> = found.clients.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, ClientKind::ALL);
}

#[test]
fn a_machine_with_nothing_on_it_finds_nothing() {
    let fake = Fake::new();
    let found = fake.machine(discover);
    for client in &found.clients {
        assert_eq!(client.program, None, "{}", client.kind);
        assert!(client.homes.is_empty(), "{}", client.kind);
    }
}

#[cfg(unix)]
#[test]
fn a_program_on_path_is_found_with_the_first_line_of_its_version() {
    let fake = Fake::new();
    fake.program("claude", "2.1.332 (Claude Code)\nsecond line", 0);
    let found = fake.machine(discover);
    let program = finding(&found, ClientKind::ClaudeCode)
        .program
        .clone()
        .unwrap();
    assert_eq!(program.name, "claude");
    assert_eq!(program.path, fake.dir.path().join("bin").join("claude"));
    assert_eq!(program.version.as_deref(), Some("2.1.332 (Claude Code)"));
}

#[cfg(unix)]
#[test]
fn a_program_that_fails_on_its_version_is_still_found() {
    let fake = Fake::new();
    fake.program("kiro-cli", "no such flag", 2);
    let found = fake.machine(discover);
    let program = finding(&found, ClientKind::Kiro).program.clone().unwrap();
    assert_eq!(program.version, None);
}

#[cfg(unix)]
#[test]
fn a_version_line_is_made_printable_and_cut_short() {
    let fake = Fake::new();
    fake.program("copilot", &format!("v{}", "9".repeat(200)), 0);
    let found = fake.machine(discover);
    let version = finding(&found, ClientKind::Copilot)
        .program
        .clone()
        .unwrap()
        .version;
    assert_eq!(version.unwrap().chars().count(), 60);
}

#[test]
fn a_program_that_prints_nothing_has_no_version() {
    let fake = Fake::new();
    fake.installed("claude");
    let found = fake.machine(discover);
    let program = finding(&found, ClientKind::ClaudeCode)
        .program
        .clone()
        .unwrap();
    assert_eq!(program.version, None);
}

#[test]
fn the_default_directory_is_listed_when_it_exists() {
    let fake = Fake::new();
    let dir = fake.make(".claude");
    let found = fake.machine(discover);
    let homes = &finding(&found, ClientKind::ClaudeCode).homes;
    assert_eq!(
        homes,
        &[HomeFinding {
            dir,
            is_default: true,
            exists: true,
            hooks: false,
            accounts: Vec::new(),
        }]
    );
}

#[test]
fn the_default_directory_of_an_installed_client_is_listed_before_it_exists() {
    let fake = Fake::new();
    fake.installed("kiro-cli");
    let found = fake.machine(discover);
    let homes = &finding(&found, ClientKind::Kiro).homes;
    assert_eq!(homes.len(), 1);
    assert_eq!(homes[0].dir, fake.home().join(".kiro"));
    assert!(homes[0].is_default);
    assert!(!homes[0].exists);
}

#[test]
fn a_second_copilot_home_is_found_where_the_adapter_can_read_it() {
    let fake = Fake::new();
    fake.make(".copilot");
    fake.file(".copilot-work/config.json", "{}");
    fake.make(".copilot-sessions-only/session-state");
    fake.make(".copilot-empty");
    fake.file(".copilot-", "not a directory");
    fake.make("copilot-elsewhere");
    let found = fake.machine(discover);
    let dirs: Vec<PathBuf> = finding(&found, ClientKind::Copilot)
        .homes
        .iter()
        .map(|home| home.dir.clone())
        .collect();
    assert_eq!(
        dirs,
        [
            fake.home().join(".copilot"),
            fake.home().join(".copilot-sessions-only"),
            fake.home().join(".copilot-work"),
        ]
    );
}

#[test]
fn a_second_claude_home_needs_a_settings_file() {
    let fake = Fake::new();
    fake.file(".claude-work/settings.json", "{}");
    fake.make(".claude-notes");
    let found = fake.machine(discover);
    let homes = &finding(&found, ClientKind::ClaudeCode).homes;
    assert_eq!(homes.len(), 1);
    assert_eq!(homes[0].dir, fake.home().join(".claude-work"));
    assert!(!homes[0].is_default);
}

#[test]
fn a_directory_named_by_the_clients_variable_is_a_home() {
    let mut fake = Fake::new();
    let elsewhere = fake.dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    fake.env.insert(
        "COPILOT_HOME".into(),
        elsewhere.to_string_lossy().into_owned(),
    );
    fake.env
        .insert("CLAUDE_CONFIG_DIR".into(), "relative".into());
    let found = fake.machine(discover);
    let homes = &finding(&found, ClientKind::Copilot).homes;
    assert_eq!(homes.len(), 1);
    assert_eq!(homes[0].dir, elsewhere);
    assert!(!homes[0].is_default);
    assert!(finding(&found, ClientKind::ClaudeCode).homes.is_empty());
}

#[test]
fn a_directory_that_is_listed_twice_is_listed_once() {
    let mut fake = Fake::new();
    let default = fake.make(".copilot");
    fake.env.insert(
        "COPILOT_HOME".into(),
        default.to_string_lossy().into_owned(),
    );
    let found = fake.machine(discover);
    assert_eq!(finding(&found, ClientKind::Copilot).homes.len(), 1);
}

#[test]
fn installed_hooks_are_recognised_in_the_file_each_client_uses() {
    let fake = Fake::new();
    let command = "/opt/example/bin/tokendealer hook claude-code";
    fake.file(
        ".claude/settings.json",
        &format!(r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]}}}}"#),
    );
    fake.file(
        ".copilot/hooks/tokendealer.json",
        r#"{"version":1,"hooks":{"userPromptSubmitted":[{"bash":"tokendealer hook copilot userPromptSubmitted"}]}}"#,
    );
    fake.file(
        ".kiro/hooks/tokendealer.json",
        r#"{"hooks":{"x":[{"command":"other-tool hook"}]}}"#,
    );
    let found = fake.machine(discover);
    assert!(finding(&found, ClientKind::ClaudeCode).homes[0].hooks);
    assert!(finding(&found, ClientKind::Copilot).homes[0].hooks);
    assert!(!finding(&found, ClientKind::Kiro).homes[0].hooks);
}

#[test]
fn a_hook_file_that_is_not_json_holds_no_hooks() {
    let fake = Fake::new();
    fake.file(".claude/settings.json", "{ // a comment\n}");
    let found = fake.machine(discover);
    assert!(!finding(&found, ClientKind::ClaudeCode).homes[0].hooks);
}

#[test]
fn the_accounts_a_copilot_directory_names_are_listed_without_secrets() {
    let fake = Fake::new();
    fake.file(
        ".copilot/config.json",
        r#"{"loggedInUsers":[
            {"host":"https://github.com","login":"example-user","kind":"githubDotCom"},
            {"login":"example-user"},
            {"login":"bad login\u001b[31m"},
            {"login":""},
            {"host":"no login"},
            {"login":"second.user_1"}
        ],"token":"never-shown"}"#,
    );
    let found = fake.machine(discover);
    let accounts = &finding(&found, ClientKind::Copilot).homes[0].accounts;
    assert_eq!(accounts, &["example-user", "second.user_1"]);
}

#[test]
fn a_missing_or_foreign_account_file_names_no_account() {
    let fake = Fake::new();
    fake.file(".copilot-a/config.json", "not json");
    fake.file(".copilot-b/config.json", r#"{"loggedInUsers":"nobody"}"#);
    fake.make(".copilot-c/session-state");
    let found = fake.machine(discover);
    for home in &finding(&found, ClientKind::Copilot).homes {
        assert!(home.accounts.is_empty(), "{}", home.dir.display());
    }
}

#[test]
fn the_report_says_what_was_found_in_lines() {
    let fake = Fake::new();
    fake.installed("copilot");
    fake.file(
        ".copilot-work/config.json",
        r#"{"loggedInUsers":[{"login":"example-work-login"}]}"#,
    );
    let found = fake.machine(discover);
    let text = report(&found, &fake.home());
    assert!(text.starts_with("Found on this machine:\n"));
    assert!(text.contains("  claude-code: its program is not on PATH\n"));
    assert!(text.contains("  copilot: copilot at "));
    assert!(text.contains("(version unknown)"));
    assert!(text.contains("    ~/.copilot: not created yet; default; no hooks yet\n"));
    assert!(text.contains("    ~/.copilot-work: no hooks yet; signed in as example-work-login\n"));
}

#[test]
fn the_report_says_that_a_default_directory_is_not_created_yet() {
    let fake = Fake::new();
    fake.installed("kiro-cli");
    let found = fake.machine(discover);
    let text = report(&found, &fake.home());
    assert!(
        text.contains("    ~/.kiro: not created yet; default; no hooks yet\n"),
        "{text}"
    );
}

#[test]
fn the_report_marks_a_directory_whose_hooks_are_in_place() {
    let found = Discovery {
        clients: vec![ClientFinding {
            kind: ClientKind::Kiro,
            program: None,
            homes: vec![HomeFinding {
                dir: PathBuf::from("/home/example-user/.kiro"),
                is_default: false,
                exists: true,
                hooks: true,
                accounts: Vec::new(),
            }],
        }],
    };
    let text = report(&found, Path::new("/home/example-user"));
    assert!(text.contains("    ~/.kiro: hooks installed\n"), "{text}");
}

#[test]
fn a_directory_is_written_with_a_tilde_below_the_home_directory() {
    let home = Path::new("/home/example-user");
    assert_eq!(tilde(&home.join(".a").join("b"), home), "~/.a/b");
    assert_eq!(tilde(home, home), "~");
    assert_eq!(tilde(Path::new("/opt/x"), home), "/opt/x");
}

#[cfg(unix)]
mod stub {
    use std::path::{Path, PathBuf};

    use super::{Fake, finding};
    use crate::clients::{
        Client, ClientKind, Decision, Event, EventKind, ExecPlan, FilePlan, HookOutput, RunMode,
        Siblings, SourceCtx, client,
    };
    use crate::config::{Config, Pot};
    use crate::error::Result;
    use crate::paths::Env;
    use crate::quota::Reading;
    use crate::setup::{Machine, discover};

    /// A client that is not one of the three: it implements the trait and
    /// nothing else, and names its program and its directories its own way.
    struct Stub;

    impl Client for Stub {
        fn kind(&self) -> ClientKind {
            ClientKind::Kiro
        }
        fn program(&self) -> &'static str {
            "stub-cli"
        }
        fn shell_tools(&self) -> &'static [&'static str] {
            &[]
        }
        fn program_names(&self) -> Vec<&'static str> {
            vec!["stub-cli-old", "stub-cli"]
        }
        fn version_args(&self) -> &'static [&'static str] {
            &["version"]
        }
        fn home_siblings(&self) -> Option<Siblings> {
            Some(Siblings {
                prefix: ".stub-",
                markers: &["state"],
            })
        }
        fn hook_files(&self, dir: &Path) -> Vec<PathBuf> {
            vec![dir.join("own-hooks.json")]
        }
        fn accounts(&self, _dir: &Path) -> Vec<String> {
            vec!["stub-user".to_string()]
        }
        fn account_env(&self) -> &'static [&'static str] {
            &[]
        }
        fn session_env(&self) -> Option<&'static str> {
            None
        }
        fn owns_session(&self, _pot: &Pot, _env: Env, _home: &Path) -> bool {
            true
        }
        fn parse_event(&self, _event_arg: Option<&str>, _payload: &str) -> Result<Event> {
            unreachable!("setup never parses a hook payload")
        }
        fn can_block(&self, _kind: EventKind) -> bool {
            false
        }
        fn render(&self, _event: &Event, _decision: &Decision) -> HookOutput {
            HookOutput::default()
        }
        fn read_usage(&self, _pot: &Pot, _ctx: &SourceCtx) -> Result<Option<Reading>> {
            Ok(None)
        }
        fn exec_plan(&self, _pot: &Pot, _mode: RunMode, _prompt: &str, _home: &Path) -> ExecPlan {
            ExecPlan::default()
        }
        fn client_dirs(&self, _config: &Config, home: &Path) -> Vec<PathBuf> {
            vec![home.join(".stub")]
        }
        fn install_plan(
            &self,
            _config: &Config,
            _exe: &Path,
            _home: &Path,
            _remove: bool,
        ) -> Result<Vec<FilePlan>> {
            Ok(Vec::new())
        }
    }

    /// The lookup of a program that has the [`Stub`] where Kiro is.
    fn with_stub(kind: ClientKind) -> &'static dyn Client {
        match kind {
            ClientKind::Kiro => &Stub,
            other => client(other),
        }
    }

    #[test]
    fn an_adapter_that_only_implements_the_trait_is_found_by_discovery() {
        let fake = Fake::new();
        fake.script("stub-cli", "echo \"stub $1\"");
        fake.make(".stub");
        fake.file(".stub-second/state", "");
        fake.file(
            ".stub-second/own-hooks.json",
            r#"{"c":"tokendealer hook kiro"}"#,
        );
        let env = |name: &str| fake.env.get(name).cloned();
        let home = fake.home();
        let machine = Machine {
            env: &env,
            home: &home,
            clients: with_stub,
        };
        let found = discover(&machine);
        let stub = finding(&found, ClientKind::Kiro);
        let program = stub.program.clone().unwrap();
        assert_eq!(program.name, "stub-cli");
        // It was started with the arguments its adapter names, not --version.
        assert_eq!(program.version.as_deref(), Some("stub version"));
        let dirs: Vec<PathBuf> = stub.homes.iter().map(|h| h.dir.clone()).collect();
        assert_eq!(dirs, [home.join(".stub"), home.join(".stub-second")]);
        assert!(!stub.homes[0].hooks);
        assert!(stub.homes[1].hooks);
        assert_eq!(stub.homes[1].accounts, ["stub-user"]);
    }
}

#[test]
fn the_default_directory_of_an_installed_client_is_listed_beside_a_sibling() {
    let fake = Fake::new();
    fake.installed("claude");
    fake.file(".claude-work/settings.json", "{}");
    let found = fake.machine(discover);
    let homes = &finding(&found, ClientKind::ClaudeCode).homes;
    let dirs: Vec<&Path> = homes.iter().map(|home| home.dir.as_path()).collect();
    assert_eq!(
        dirs,
        [
            fake.home().join(".claude").as_path(),
            fake.home().join(".claude-work").as_path()
        ]
    );
    assert!(homes[0].is_default && !homes[0].exists);
    assert!(!homes[1].is_default && homes[1].exists);
}

#[test]
fn a_status_line_of_ours_is_no_installed_hook() {
    let fake = Fake::new();
    fake.file(
        ".claude/settings.json",
        r#"{"statusLine":{"type":"command","command":"tokendealer statusline"}}"#,
    );
    let found = fake.machine(discover);
    let homes = &finding(&found, ClientKind::ClaudeCode).homes;
    assert!(!homes[0].hooks);
    fake.file(
        ".claude/settings.json",
        r#"{"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"tokendealer hook claude-code prompt"}]}]}}"#,
    );
    let found = fake.machine(discover);
    assert!(finding(&found, ClientKind::ClaudeCode).homes[0].hooks);
}

#[cfg(unix)]
#[test]
fn a_hook_file_that_is_a_pipe_is_skipped_without_waiting_for_a_writer() {
    use std::sync::mpsc;
    use std::time::Duration;
    let fake = Fake::new();
    let dir = fake.make(".claude");
    let pipe = dir.join("settings.json");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let adapter = crate::clients::client(ClientKind::ClaudeCode);
        let _ = sender.send(adapter.hooks_installed(&dir));
    });
    // A hang is a failure that names itself, not a test run that never ends.
    let answer = receiver.recv_timeout(Duration::from_secs(10));
    assert_eq!(answer, Ok(false));
}
