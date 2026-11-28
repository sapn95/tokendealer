//! End to end: `install`, `doctor` and `config`.
//!
//! Hook files are written into the home directory of the test and nowhere
//! else. No test here starts a client, and one of them proves that `doctor`
//! does not either.

// Test code may fail loudly; that is what it is for.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
use tokendealer::clients::ClientKind;
use tokendealer::install::{Shell, hook_command};

use common::{Bench, Client, MARKER, Ran, files_below, program};

/// The hook or settings file `install` writes for a client, in the client's
/// default directory. The path is put together component by component, as
/// the binary does it: it is printed raw, with the separators of the
/// platform.
fn hook_file(bench: &Bench, client: Client) -> PathBuf {
    let components: &[&str] = match client {
        Client::Claude => &[".claude", "settings.json"],
        Client::Kiro => &[".kiro", "hooks", "tokendealer.json"],
        Client::Copilot => &[".copilot", "hooks", "tokendealer.json"],
    };
    let home = bench.home();
    components.iter().fold(home, |path, part| path.join(part))
}

/// The command line a hook file of `client` must hold on this platform so
/// that the client calls the built binary: the one the library writes for
/// the shell that client runs its hooks in. Copilot's file names the event
/// on the command line and carries one line per shell; the prompt event and
/// the POSIX line stand for it here.
fn expected_hook_command(client: Client) -> String {
    let native = if cfg!(windows) {
        Shell::Cmd
    } else {
        Shell::Posix
    };
    let (kind, shell, event) = match client {
        Client::Claude => (ClientKind::ClaudeCode, native, None),
        Client::Kiro => (ClientKind::Kiro, native, None),
        Client::Copilot => (
            ClientKind::Copilot,
            Shell::Posix,
            Some("userPromptSubmitted"),
        ),
    };
    hook_command(&common::binary(), shell, kind, event).unwrap()
}

/// Every text a JSON document holds anywhere, as the client reads it: a
/// hook file is JSON, so a path in it is escaped on the way in.
fn texts_of(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items.iter().flat_map(texts_of).collect(),
        Value::Object(members) => members.values().flat_map(texts_of).collect(),
        _ => Vec::new(),
    }
}

/// Run `install` for a client with these flags.
fn install(bench: &Bench, client: Client, flags: &[&str]) -> Ran {
    let mut args = vec!["install", client.name()];
    args.extend(flags);
    let ran = bench.call(&args).run();
    assert_eq!(ran.code, 0, "{ran:?}");
    ran
}

/// The line `doctor` prints for a client whose hooks are in place in `file`.
fn in_place_line(client: Client, file: &std::path::Path) -> String {
    format!(
        "ok {}: hooks are in place in {}",
        client.name(),
        file.display()
    )
}

#[test]
fn the_preview_of_an_install_shows_the_file_and_writes_nothing() {
    for client in Client::ALL {
        let bench = Bench::standard();
        let before = files_below(&bench.home());
        let preview = install(&bench, client, &[]);
        let file = hook_file(&bench, client);
        assert!(
            preview.out.starts_with(&file.display().to_string()),
            "{preview:?}"
        );
        assert!(
            preview.out.ends_with("run again with --apply to write\n"),
            "{preview:?}"
        );
        assert_eq!(files_below(&bench.home()), before, "{client:?}");
    }
}

#[test]
fn an_install_with_apply_writes_a_hook_file_that_calls_this_program() {
    for client in Client::ALL {
        let bench = Bench::standard();
        let applied = install(&bench, client, &["--apply"]);
        let file = hook_file(&bench, client);
        let written: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        let command = expected_hook_command(client);
        assert!(texts_of(&written).contains(&command), "{written}");
        let line = format!("{}: written", file.display());
        assert!(
            common::lines(&applied.out).contains(&line.as_str()),
            "{applied:?}"
        );
    }
}

#[test]
fn a_second_apply_changes_nothing() {
    for client in Client::ALL {
        let bench = Bench::standard();
        install(&bench, client, &["--apply"]);
        let file = hook_file(&bench, client);
        let (first, files) = (fs::read(&file).unwrap(), files_below(&bench.home()));
        let again = install(&bench, client, &["--apply"]);
        assert_eq!(fs::read(&file).unwrap(), first);
        assert_eq!(files_below(&bench.home()), files);
        let line = format!("{}: unchanged", file.display());
        assert!(
            common::lines(&again.out).contains(&line.as_str()),
            "{again:?}"
        );
    }
}

#[test]
fn doctor_misses_the_hooks_before_an_install() {
    for client in Client::ALL {
        let bench = Bench::standard();
        let doctor = bench.call(&["doctor"]).run();
        let missing = format!(
            "!! {name}: {} is missing; run: {} install {name} --apply\n",
            hook_file(&bench, client).display(),
            program(),
            name = client.name()
        );
        assert!(doctor.out.contains(&missing), "{doctor:?}");
    }
}

#[test]
fn doctor_reports_the_hooks_in_place_after_an_install() {
    for client in Client::ALL {
        let bench = Bench::standard();
        install(&bench, client, &["--apply"]);
        let doctor = bench.call(&["doctor"]).run();
        let line = in_place_line(client, &hook_file(&bench, client));
        assert!(
            common::lines(&doctor.out).contains(&line.as_str()),
            "{doctor:?}"
        );
    }
}

#[test]
fn doctor_counts_a_hook_file_that_lacks_the_tool_hook_as_not_in_place() {
    let bench = Bench::standard();
    install(&bench, Client::Kiro, &["--apply"]);
    // A file written before the tool hook was always installed has none.
    let file = hook_file(&bench, Client::Kiro);
    let mut hooks: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    hooks["hooks"].as_array_mut().unwrap().pop();
    fs::write(&file, format!("{hooks:#}\n")).unwrap();
    let doctor = bench.call(&["doctor"]).run();
    let outdated = format!(
        "!! kiro: {} is not what install would write",
        file.display()
    );
    assert!(doctor.out.contains(&outdated), "{doctor:?}");
}

#[test]
fn remove_with_apply_takes_the_hooks_out_again() {
    for client in [Client::Kiro, Client::Copilot] {
        let bench = Bench::standard();
        install(&bench, client, &["--apply"]);
        let removed = install(&bench, client, &["--remove", "--apply"]);
        let file = hook_file(&bench, client);
        assert!(!file.exists(), "{client:?}");
        let line = format!("{}: removed", file.display());
        assert!(
            common::lines(&removed.out).contains(&line.as_str()),
            "{removed:?}"
        );
    }
}

#[test]
fn remove_with_apply_takes_our_entries_out_of_a_settings_file_of_claude_code() {
    let bench = Bench::standard();
    install(&bench, Client::Claude, &["--apply"]);
    install(&bench, Client::Claude, &["--remove", "--apply"]);
    let left = fs::read_to_string(hook_file(&bench, Client::Claude)).unwrap();
    // The file is the client's own and stays; nothing of ours is in it.
    assert_eq!(serde_json::from_str::<Value>(&left).unwrap(), json!({}));
}

#[test]
fn the_preview_of_a_removal_removes_nothing() {
    for client in Client::ALL {
        let bench = Bench::standard();
        install(&bench, client, &["--apply"]);
        let written = fs::read(hook_file(&bench, client)).unwrap();
        install(&bench, client, &["--remove"]);
        assert_eq!(fs::read(hook_file(&bench, client)).unwrap(), written);
    }
}

#[test]
fn a_removal_with_nothing_to_remove_says_so() {
    let bench = Bench::standard();
    let removed = install(&bench, Client::Kiro, &["--remove", "--apply"]);
    assert_eq!(
        removed.out,
        "nothing to do: no hook file of kiro holds an entry of ours\n"
    );
}

/// A settings file of Claude Code that holds another tool's hook, another
/// status line and a setting of the user, in the layout `install` writes.
fn other_settings() -> String {
    let settings = json!({
        "model": "example-model",
        "hooks": {
            "PreToolUse": [{
                "matcher": "Bash",
                "hooks": [{ "type": "command", "command": "example-guard --check" }],
            }],
        },
        "statusLine": {
            "type": "command",
            "command": "example-statusline --short",
            "padding": 1,
        },
    });
    format!("{settings:#}\n")
}

/// A machine on which Claude Code already has the [`other_settings`].
fn bench_with_settings() -> Bench {
    let bench = Bench::standard();
    bench.dir(".claude");
    fs::write(hook_file(&bench, Client::Claude), other_settings()).unwrap();
    bench
}

#[test]
fn an_install_into_a_settings_file_keeps_what_others_put_there() {
    let bench = bench_with_settings();
    install(&bench, Client::Claude, &["--apply"]);
    let written = fs::read_to_string(hook_file(&bench, Client::Claude)).unwrap();
    let settings: Value = serde_json::from_str(&written).unwrap();
    let before: Value = serde_json::from_str(&other_settings()).unwrap();
    assert_eq!(settings["model"], before["model"]);
    // The guard of another tool stays first, and ours follows it.
    assert_eq!(
        settings["hooks"]["PreToolUse"][0],
        before["hooks"]["PreToolUse"][0]
    );
    assert_eq!(settings["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
    assert_eq!(settings["statusLine"]["padding"], json!(1));
}

#[test]
fn an_install_into_a_settings_file_says_where_the_backup_is() {
    let bench = bench_with_settings();
    let applied = install(&bench, Client::Claude, &["--apply"]);
    let file = hook_file(&bench, Client::Claude);
    let line = common::lines(&applied.out)
        .into_iter()
        .find_map(|line| line.strip_prefix(&format!("{}: written, backup at ", file.display())))
        .unwrap();
    let backup = line;
    assert!(backup.starts_with(&file.display().to_string()), "{line}");
    assert_eq!(fs::read_to_string(backup).unwrap(), other_settings());
}

#[test]
fn removing_the_hooks_leaves_a_settings_file_with_other_content_as_it_was_before() {
    let bench = bench_with_settings();
    install(&bench, Client::Claude, &["--apply"]);
    install(&bench, Client::Claude, &["--remove", "--apply"]);
    let after = fs::read_to_string(hook_file(&bench, Client::Claude)).unwrap();
    assert_eq!(after, other_settings());
}

/// A settings file of Claude Code that holds nothing but what may be a
/// secret: a command that prints an API key, and an `env` object of two
/// variables. Each value carries the [`MARKER`]. Whatever `install` adds
/// lands behind the last line, so every value stands next to the change.
fn secret_settings() -> String {
    let settings = json!({
        "apiKeyHelper": format!("example-helper --token {MARKER}-helper"),
        "env": {
            "EXAMPLE_TOKEN_A": format!("{MARKER}-aaa"),
            "EXAMPLE_TOKEN_B": format!("{MARKER}-bbb"),
        },
    });
    format!("{settings:#}\n")
}

/// A machine on which Claude Code already has the [`secret_settings`].
fn bench_with_secrets() -> Bench {
    let bench = Bench::standard();
    bench.dir(".claude");
    fs::write(hook_file(&bench, Client::Claude), secret_settings()).unwrap();
    bench
}

#[test]
fn the_preview_of_an_install_shows_no_value_of_env_and_no_api_key_helper() {
    let bench = bench_with_secrets();
    let preview = install(&bench, Client::Claude, &[]);
    assert!(
        preview.out.contains("\"EXAMPLE_TOKEN_B\": \"…\""),
        "{preview:?}"
    );
    assert!(
        !preview.out.contains(MARKER) && !preview.err.contains(MARKER),
        "{preview:?}"
    );
}

#[test]
fn an_install_with_apply_prints_no_value_of_env_and_no_api_key_helper() {
    let bench = bench_with_secrets();
    let applied = install(&bench, Client::Claude, &["--apply"]);
    assert!(
        !applied.out.contains(MARKER) && !applied.err.contains(MARKER),
        "{applied:?}"
    );
}

#[test]
fn the_preview_of_a_removal_shows_no_value_of_env_and_no_api_key_helper() {
    let bench = bench_with_secrets();
    install(&bench, Client::Claude, &["--apply"]);
    let preview = install(&bench, Client::Claude, &["--remove"]);
    assert!(
        !preview.out.contains(MARKER) && !preview.err.contains(MARKER),
        "{preview:?}"
    );
}

#[test]
fn an_install_writes_the_values_its_preview_hides_as_they_were() {
    let bench = bench_with_secrets();
    install(&bench, Client::Claude, &["--apply"]);
    let written = fs::read_to_string(hook_file(&bench, Client::Claude)).unwrap();
    let settings: Value = serde_json::from_str(&written).unwrap();
    let before: Value = serde_json::from_str(&secret_settings()).unwrap();
    assert_eq!(settings["env"], before["env"]);
    assert_eq!(settings["apiKeyHelper"], before["apiKeyHelper"]);
}

#[cfg(unix)]
#[test]
fn the_installed_status_line_runs_the_one_it_replaced_first() {
    let bench = bench_with_settings();
    bench.stand_in("example-statusline", "printf 'Example Model'");
    install(&bench, Client::Claude, &["--apply"]);
    let written = fs::read_to_string(hook_file(&bench, Client::Claude)).unwrap();
    let settings: Value = serde_json::from_str(&written).unwrap();
    let command = settings["statusLine"]["command"].as_str().unwrap();
    // The settings file holds a command line for a shell; its words here
    // hold nothing a shell would change.
    let words: Vec<&str> = command.split(' ').collect();
    assert_eq!(words[0], program());
    let ran = bench.call(&words[1..]).input("{}").run();
    assert_eq!(ran.out, "Example Model | ?\n");
}

#[test]
fn config_example_piped_into_a_file_gives_a_configuration_that_config_check_accepts() {
    let bench = Bench::bare();
    let example = bench.call(&["config", "example"]).run();
    bench.write_config(&example.out);
    let check = bench.call(&["config", "check"]).run();
    assert_eq!(check.code, 0, "{check:?}");
    let first = format!("{}: ok", bench.config_file().display());
    assert_eq!(common::lines(&check.out)[0], first);
}

#[test]
fn config_init_writes_a_configuration_that_config_check_accepts() {
    let bench = Bench::bare();
    let init = bench.call(&["config", "init"]).run();
    let written = format!(
        "{}: written; edit it, then run: {} config check\n",
        bench.config_file().display(),
        program()
    );
    assert_eq!((init.out.as_str(), init.code), (written.as_str(), 0));
    let check = bench.call(&["config", "check"]).run();
    assert_eq!(check.code, 0, "{check:?}");
}

#[test]
fn config_init_writes_what_config_example_prints() {
    let bench = Bench::bare();
    bench.call(&["config", "init"]).run();
    let example = bench.call(&["config", "example"]).run();
    assert_eq!(
        fs::read_to_string(bench.config_file()).unwrap(),
        example.out
    );
}

#[test]
fn config_init_does_not_write_over_a_configuration_that_is_there() {
    let bench = Bench::standard();
    let before = fs::read_to_string(bench.config_file()).unwrap();
    let init = bench.call(&["config", "init"]).run();
    assert_eq!((init.out.as_str(), init.code), ("", 4), "{init:?}");
    assert_eq!(fs::read_to_string(bench.config_file()).unwrap(), before);
}

#[test]
fn config_init_below_a_file_answers_with_the_file_that_is_in_the_way() {
    let bench = Bench::bare();
    let blocker = bench.home().join("example-file");
    fs::write(&blocker, "").unwrap();
    let config = blocker.join("config.toml");
    let init = bench
        .call(&["config", "init"])
        .env("TOKENDEALER_CONFIG", &config.to_string_lossy())
        .run();
    let expected = format!(
        "tokendealer: configuration: {} is a file, so no directory can be made there for {}; \
         move the file away, or name another place for the configuration in \
         TOKENDEALER_CONFIG\n",
        blocker.display(),
        config.display()
    );
    assert_eq!((init.err.as_str(), init.code), (expected.as_str(), 4));
}

#[test]
fn config_check_lists_a_pot_with_its_label() {
    let pot = "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n\
               label = \"Kiro (Example team)\"\n";
    let bench = Bench::new("", pot);
    let check = bench.call(&["config", "check"]).run();
    let line = "  kiro-work (Kiro (Example team)): kiro, profiles work, flat";
    assert!(common::lines(&check.out).contains(&line), "{check:?}");
}

#[cfg(unix)]
#[test]
fn config_check_says_what_a_rule_through_a_link_is_matched_as() {
    let bench = Bench::bare();
    let real = bench.dir("volume/work");
    let link = bench.home().join("linked");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    bench.write_config(&format!(
        "version = 1\n[[profile]]\nname = \"work\"\npaths = [\"{}/*\"]\n",
        link.display()
    ));
    let check = bench.call(&["config", "check"]).run();
    let line = format!(
        "  work: paths {}/* (matched as {}/*)",
        link.display(),
        common::dir_text(&real)
    );
    assert!(
        common::lines(&check.out).contains(&line.as_str()),
        "{check:?}"
    );
}

#[test]
fn config_check_says_what_it_understood() {
    let bench = Bench::new("on_mismatch = \"block\"\nwarn_at = [90]", common::POTS);
    let check = bench.call(&["config", "check"]).run();
    let expected = [
        "profiles:",
        "  work: remotes git.example.com/*; paths ~/work/*",
        "  private: paths ~/src/*",
        "pots:",
        "  kiro-work: kiro, profiles work, flat",
        "  claude-private: claude-code, profiles private, flat",
        "  copilot-work: copilot, profiles work, flat",
        "settings that differ from the defaults:",
        "  on_mismatch = block",
        "  warn_at = [90]",
    ];
    assert_eq!(common::lines(&check.out)[1..], expected);
}

#[test]
fn config_check_never_prints_a_value_of_a_pots_env() {
    let pot = format!(
        "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n\
         env = {{ EXAMPLE_TOKEN = \"{MARKER}\" }}\n"
    );
    let bench = Bench::new("", &pot);
    let check = bench.call(&["config", "check"]).run();
    assert_eq!(check.code, 0, "{check:?}");
    assert!(
        !check.out.contains(MARKER) && !check.err.contains(MARKER),
        "{check:?}"
    );
}

#[test]
fn config_check_of_a_file_that_does_not_parse_fails_with_exit_code_4() {
    let bench = Bench::bare();
    bench.write_config("version = 1\n[[pot]]\nid = ");
    let check = bench.call(&["config", "check"]).run();
    assert_eq!((check.out.as_str(), check.code), ("", 4), "{check:?}");
}

#[test]
fn config_check_creates_no_state_directory() {
    let bench = Bench::standard();
    bench.call(&["config", "check"]).run();
    assert!(!bench.state().exists());
}

#[test]
fn config_path_prints_where_the_configuration_is_expected() {
    let bench = Bench::bare();
    let path = bench.call(&["config", "path"]).run();
    assert_eq!(path.out, format!("{}\n", bench.config_file().display()));
}

#[test]
fn doctor_exits_1_and_marks_what_is_missing() {
    let bench = Bench::standard();
    let doctor = bench.call(&["doctor"]).run();
    assert_eq!(doctor.code, 1, "{doctor:?}");
    assert!(
        doctor.out.contains("!! kiro: kiro-cli is not on PATH\n"),
        "{doctor:?}"
    );
    let marks = ["ok ", "-- ", "!! "];
    let marked = |line: &&str| marks.iter().any(|mark| line.starts_with(mark));
    assert!(common::lines(&doctor.out).iter().all(marked), "{doctor:?}");
}

#[test]
fn doctor_names_an_account_variable_no_pot_expects_and_never_its_value() {
    let bench = Bench::standard();
    let doctor = bench.call(&["doctor"]).env("KIRO_API_KEY", MARKER).run();
    assert!(
        doctor
            .out
            .contains("!! kiro: KIRO_API_KEY set in this environment"),
        "{doctor:?}"
    );
    assert!(
        !doctor.out.contains(MARKER) && !doctor.err.contains(MARKER),
        "{doctor:?}"
    );
}

#[test]
fn doctor_accepts_an_account_variable_that_a_pot_passes_on() {
    let pot = "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n\
               env_pass = [\"KIRO_API_*\"]\n";
    let bench = Bench::new("", pot);
    let doctor = bench.call(&["doctor"]).env("KIRO_API_KEY", MARKER).run();
    let line = "ok kiro: no account variable is set that no pot expects";
    assert!(common::lines(&doctor.out).contains(&line), "{doctor:?}");
}

/// A Kiro pot with a limit of its own, the one pot of the machine.
#[cfg(unix)]
const KIRO_POT: &str = "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n\
                        limit = { amount = 1000, unit = \"credits\" }\n";

/// A machine right after a correct install: the client is on `PATH` and
/// its hooks are in place, and the client was never used, so no reading is
/// stored.
#[cfg(unix)]
fn installed_bench() -> Bench {
    let bench = Bench::new("", KIRO_POT);
    bench.recording_stand_in("kiro-cli", "Example answer", 0);
    install(&bench, Client::Kiro, &["--apply"]);
    bench
}

/// A machine on which everything `doctor` looks at is in order: the client
/// is on `PATH`, its hooks are installed, and a reading with a limit is
/// stored.
#[cfg(unix)]
fn healthy_bench() -> Bench {
    let bench = installed_bench();
    // The client's logs exist and hold nothing yet: nothing is used.
    bench.dir(".kiro/sessions");
    bench.call(&["status", "--profile", "work"]).run();
    bench
}

#[cfg(unix)]
#[test]
fn doctor_exits_0_right_after_an_install_while_no_reading_is_there() {
    let bench = installed_bench();
    let doctor = bench.call(&["doctor"]).run();
    assert_eq!(doctor.code, 0, "{doctor:?}");
}

#[cfg(unix)]
#[test]
fn doctor_notes_a_pot_without_a_reading_on_a_line_that_starts_with_two_dashes() {
    let bench = installed_bench();
    let doctor = bench.call(&["doctor"]).run();
    let note = format!(
        "-- pot kiro-work: no reading yet; use the client once, then run: {} status",
        program()
    );
    assert!(
        common::lines(&doctor.out).contains(&note.as_str()),
        "{doctor:?}"
    );
}

#[cfg(unix)]
#[test]
fn doctor_exits_1_on_a_pins_file_that_cannot_be_read() {
    let bench = healthy_bench();
    fs::write(bench.state().join("pins.json"), "{garbage").unwrap();
    let doctor = bench.call(&["doctor"]).run();
    assert_eq!(doctor.code, 1, "{doctor:?}");
    assert!(
        doctor
            .out
            .contains("!! directory pins cannot be read, so status and run refuse: "),
        "{doctor:?}"
    );
}

#[cfg(unix)]
#[test]
fn doctor_exits_0_when_everything_is_in_order() {
    let bench = healthy_bench();
    let doctor = bench.call(&["doctor"]).run();
    assert_eq!(doctor.code, 0, "{doctor:?}");
    let passed = |line: &&str| line.starts_with("ok ");
    assert!(common::lines(&doctor.out).iter().all(passed), "{doctor:?}");
}

/// A Copilot pot in a directory of its own and without a limit, the one pot
/// of the machine. The `require` entry is what a configuration with two
/// profiles asks of a Copilot pot.
#[cfg(unix)]
const COPILOT_POT: &str = "[[pot]]\nid = \"copilot-work\"\nclient = \"copilot\"\n\
                           profiles = [\"work\"]\nhome = \"~/.copilot-work\"\n\
                           require = [{ file = \"~/.copilot-work/config.json\", \
                           contains = \"example-user\" }]\n";

/// What the `config.json` of a Copilot directory says about its sign-in.
#[cfg(unix)]
const COPILOT_SIGN_IN: &str =
    r#"{"loggedInUsers":[{"host":"https://example.com","login":"example-user"}]}"#;

/// The line Copilot CLI writes into the event log of a session when a turn
/// has ended: the totals of the session so far.
#[cfg(unix)]
const COPILOT_CHECKPOINT: &str = r#"{"type":"session.usage_checkpoint","data":{"totalNanoAiu":80388000,"totalPremiumRequests":1,"modelCacheState":[]},"id":"3e46e50a-0000-4000-8000-000000000002","timestamp":"2026-11-27T23:23:14.551Z","parentId":"4d8ed984-0000-4000-8000-000000000003"}"#;

/// A machine on which Copilot works out of a directory of its own: the
/// client is on `PATH`, the directory holds its sign-in and the event log of
/// one session, the hooks are installed, and a look at the client has stored
/// a reading. The pot has no limit, so the reading knows none.
#[cfg(unix)]
fn copilot_bench() -> Bench {
    let bench = Bench::new("", COPILOT_POT);
    bench.recording_stand_in("copilot", "Example answer", 0);
    let dir = bench.dir(".copilot-work");
    fs::write(dir.join("config.json"), COPILOT_SIGN_IN).unwrap();
    let session = bench.dir(&format!(".copilot-work/session-state/{}", common::SESSION));
    fs::write(
        session.join("events.jsonl"),
        format!("{COPILOT_CHECKPOINT}\n"),
    )
    .unwrap();
    install(&bench, Client::Copilot, &["--apply"]);
    bench.call(&["status", "--profile", "work"]).run();
    bench
}

/// `doctor` on the [`copilot_bench`], started from a shell that exports
/// `COPILOT_HOME` as `dir` below the home directory.
#[cfg(unix)]
fn doctor_with_copilot_home(bench: &Bench, dir: &str) -> Ran {
    let exported = bench.home().join(dir);
    bench
        .call(&["doctor"])
        .env("COPILOT_HOME", &exported.to_string_lossy())
        .run()
}

#[cfg(unix)]
#[test]
fn doctor_exits_0_on_a_pot_in_its_own_directory_whose_limit_is_not_known() {
    let bench = copilot_bench();
    let doctor = doctor_with_copilot_home(&bench, ".copilot-work");
    assert_eq!(doctor.code, 0, "{doctor:?}");
    let failed = |line: &&str| line.starts_with("!!");
    assert!(!common::lines(&doctor.out).iter().any(failed), "{doctor:?}");
}

#[cfg(unix)]
#[test]
fn doctor_notes_a_limit_that_is_not_known_and_says_to_set_it_for_a_copilot_pot() {
    let bench = copilot_bench();
    let doctor = doctor_with_copilot_home(&bench, ".copilot-work");
    let noted = |line: &&str| {
        line.starts_with("-- pot copilot-work: reading from copilot-sessions, taken ")
            && line.ends_with("; its limit is not known: set `limit` for the pot")
    };
    assert!(common::lines(&doctor.out).iter().any(noted), "{doctor:?}");
}

#[cfg(unix)]
#[test]
fn doctor_expects_the_directory_variable_that_names_the_home_of_a_pot() {
    let bench = copilot_bench();
    let doctor = doctor_with_copilot_home(&bench, ".copilot-work");
    let line = "ok copilot: no account variable is set that no pot expects";
    assert!(common::lines(&doctor.out).contains(&line), "{doctor:?}");
}

#[cfg(unix)]
#[test]
fn doctor_exits_1_on_a_directory_variable_no_pot_has_and_names_the_configured_directory() {
    let bench = copilot_bench();
    let doctor = doctor_with_copilot_home(&bench, ".copilot-other");
    assert_eq!(doctor.code, 1, "{doctor:?}");
    let line = "!! copilot: COPILOT_HOME set in this environment names a directory that no \
                copilot pot has; the configured pots have: ~/.copilot-work";
    assert!(common::lines(&doctor.out).contains(&line), "{doctor:?}");
}

#[cfg(unix)]
#[test]
fn doctor_never_prints_the_directory_a_stray_directory_variable_names() {
    let bench = copilot_bench();
    let doctor = doctor_with_copilot_home(&bench, MARKER);
    assert_eq!(doctor.code, 1, "{doctor:?}");
    assert!(
        !doctor.out.contains(MARKER) && !doctor.err.contains(MARKER),
        "{doctor:?}"
    );
}

#[cfg(unix)]
#[test]
fn doctor_starts_no_client() {
    let bench = healthy_bench();
    bench.call(&["doctor"]).run();
    assert_eq!(bench.note("kiro-cli", "args"), None);
}

/// Where `install` writes the `/td` chat command of a client.
fn command_file(bench: &Bench, client: Client) -> PathBuf {
    let dir = match client {
        Client::Claude => ".claude",
        Client::Kiro => ".kiro",
        Client::Copilot => ".copilot",
    };
    bench
        .home()
        .join(dir)
        .join("skills")
        .join("td")
        .join("SKILL.md")
}

#[test]
fn an_install_writes_the_td_command_that_pins_the_open_chat() {
    for client in Client::ALL {
        let bench = Bench::standard();
        let applied = install(&bench, client, &["--apply"]);
        let file = command_file(&bench, client);
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("---\nname: td\n"), "{text}");
        assert!(
            text.contains(tokendealer::install::COMMAND_MARKER),
            "{text}"
        );
        let pin = format!(
            "profile set <name> --client {} --this-session",
            client.name()
        );
        assert!(text.contains(&pin), "{text}");
        assert!(text.contains("work, private"), "{text}");
        let line = format!("{}: written", file.display());
        assert!(
            common::lines(&applied.out).contains(&line.as_str()),
            "{applied:?}"
        );
        let doctor = bench.call(&["doctor"]).run();
        let in_place = format!(
            "ok {}: the /td command is in place in {}",
            client.name(),
            file.display()
        );
        assert!(
            common::lines(&doctor.out).contains(&in_place.as_str()),
            "{doctor:?}"
        );
    }
}

#[test]
fn a_removal_takes_the_td_command_and_its_folder_away() {
    for client in Client::ALL {
        let bench = Bench::standard();
        install(&bench, client, &["--apply"]);
        install(&bench, client, &["--remove", "--apply"]);
        let file = command_file(&bench, client);
        assert!(!file.exists(), "{client:?}");
        assert!(!file.parent().unwrap().exists(), "{client:?}");
    }
}

#[test]
fn a_td_command_of_another_author_is_left_alone_and_the_hooks_go_in() {
    let foreign = "---\nname: td\n---\nSomeone else's command. It quotes the marker: \
                   <!-- Written by `tokendealer install`; run it again rather than editing \
                   this file. --> inside a line.\n";
    for client in Client::ALL {
        let bench = Bench::standard();
        let file = command_file(&bench, client);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, foreign).unwrap();
        let applied = install(&bench, client, &["--apply"]);
        let notice = format!(
            "{}: a /td command of another author; left alone",
            file.display()
        );
        assert!(
            common::lines(&applied.out).contains(&notice.as_str()),
            "{applied:?}"
        );
        assert!(hook_file(&bench, client).exists(), "{client:?}");
        let doctor = bench.call(&["doctor"]).run();
        let note = format!(
            "-- {}: {} is a /td command of another author, so tokendealer's is not there",
            client.name(),
            file.display()
        );
        assert!(
            common::lines(&doctor.out).contains(&note.as_str()),
            "{doctor:?}"
        );
        install(&bench, client, &["--remove", "--apply"]);
        assert_eq!(fs::read_to_string(&file).unwrap(), foreign);
    }
}

#[test]
fn a_td_command_file_that_cannot_be_read_as_text_does_not_stop_the_hooks() {
    for client in Client::ALL {
        let bench = Bench::standard();
        let file = command_file(&bench, client);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, [0xff, 0xfe, 0x00, 0x41]).unwrap();
        let applied = install(&bench, client, &["--apply"]);
        assert!(hook_file(&bench, client).exists(), "{applied:?}");
        assert!(
            applied
                .out
                .contains("a /td command of another author; left alone"),
            "{applied:?}"
        );
        install(&bench, client, &["--remove", "--apply"]);
        assert_eq!(fs::read(&file).unwrap(), [0xff, 0xfe, 0x00, 0x41]);
    }
}

#[test]
fn doctor_without_a_configuration_says_so_and_still_looks_for_the_clients() {
    let bench = Bench::standard();
    fs::remove_file(bench.config_file()).unwrap();
    let doctor = bench.call(&["doctor"]).run();
    assert_eq!(doctor.code, 1, "{doctor:?}");
    let lines = common::lines(&doctor.out);
    assert!(
        lines
            .first()
            .is_some_and(|line| line.starts_with("!! configuration: no configuration file at")),
        "{doctor:?}"
    );
    assert_eq!(lines.len(), 4, "{doctor:?}");
    for (line, program) in lines[1..].iter().zip(["claude", "kiro-cli", "copilot"]) {
        let found = line.starts_with("ok ") && line.contains(&format!("{program} is at"));
        let missing = line.ends_with(&format!("{program} is not on PATH"));
        assert!(found || missing, "{line}");
    }
}

#[test]
fn every_client_gets_the_tool_hook_whatever_the_global_settings_say() {
    // A project file may switch a tree to handover later, and the hook has
    // to be there already for the refusal to happen.
    for client in Client::ALL {
        let bench = Bench::standard();
        install(&bench, client, &["--apply"]);
        let text = fs::read_to_string(hook_file(&bench, client)).unwrap();
        let tool_event = if client == Client::Copilot {
            "preToolUse"
        } else {
            "PreToolUse"
        };
        assert!(text.contains(tool_event), "{client:?}: {text}");
    }
}
