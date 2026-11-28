//! End to end: the status line, `status`, `next` and `refresh`.
//!
//! Usage reaches the binary the way it does on a real machine: Claude Code's
//! through the JSON of its status line, Kiro's through session logs in the
//! home directory and through the text its usage command prints.

// Test code may fail loudly; that is what it is for.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use tokendealer::time;

use common::{Bench, MARKER, POTS, Ran, SESSION};

/// A Kiro pot both profiles may use, which goes first whatever the date,
/// and the Claude Code pot of `private`.
const TWO_POTS: &str = r#"
[[pot]]
id = "kiro-shared"
client = "kiro"
profiles = ["work", "private"]
priority = 1
limit = { amount = 1000, unit = "credits" }

[[pot]]
id = "claude-private"
client = "claude-code"
profiles = ["private"]
"#;

/// The share of the five-hour window the status line fixtures report used,
/// in percent.
const USED_5H: u32 = 34;

/// The share of the seven-day window they report used, in percent.
const USED_7D: u32 = 61;

/// Our segment for a session of `private` on its own pot with the two
/// windows of the fixtures: what is left is 100 minus what is used.
fn private_segment() -> String {
    format!(
        "private | claude-private 5h {}% 7d {}% left",
        100 - USED_5H,
        100 - USED_7D
    )
}

/// What Claude Code hands its status line for a session in `cwd`, with
/// these members of `rate_limits`.
fn status_json(cwd: &Path, rate_limits: Value) -> String {
    json!({
        "session_id": SESSION,
        "workspace": { "current_dir": cwd.to_string_lossy() },
        "model": { "display_name": "Example Model" },
        "rate_limits": rate_limits,
    })
    .to_string()
}

/// The two windows of a subscription, both resetting well after the test.
fn two_windows() -> Value {
    let now = time::now();
    json!({
        "five_hour": { "used_percentage": USED_5H, "resets_at": now + 3_600 },
        "seven_day": { "used_percentage": USED_7D, "resets_at": now + 3 * 86_400 },
    })
}

/// Draw the status line of a session in `cwd` that reports the two windows.
fn status_line(bench: &Bench, cwd: &Path, args: &[&str]) -> Ran {
    let mut all = vec!["statusline"];
    all.extend(args);
    bench
        .call(&all)
        .input(status_json(cwd, two_windows()))
        .dir(cwd)
        .run()
}

/// The cells of the row of `pot` in a status table.
fn row_of<'a>(table: &'a str, pot: &str) -> Vec<&'a str> {
    let has_pot = |line: &&str| line.split_whitespace().nth(1) == Some(pot);
    let row = table.lines().find(has_pot);
    row.unwrap_or_else(|| panic!("no row for {pot} in:\n{table}"))
        .split_whitespace()
        .collect()
}

#[test]
fn the_status_line_shows_the_profile_and_what_the_sessions_pot_has_left() {
    let bench = Bench::standard();
    let ran = status_line(&bench, &bench.dir("src/example"), &[]);
    assert_eq!(ran.out, format!("{}\n", private_segment()));
    assert_eq!((ran.code, ran.err.as_str()), (0, ""));
}

#[test]
fn the_windows_of_a_status_line_are_stored_and_show_in_the_next_status() {
    let bench = Bench::standard();
    let cwd = bench.dir("src/example");
    status_line(&bench, &cwd, &[]);
    let status = bench.call(&["status"]).dir(&cwd).run();
    let left = format!("{}%", 100 - USED_7D);
    assert_eq!(
        row_of(&status.out, "claude-private")[..4],
        ["1", "claude-private", "claude-code", left.as_str()]
    );
}

#[test]
fn a_status_line_that_shows_no_window_keeps_the_stored_reading() {
    let bench = Bench::standard();
    let cwd = bench.dir("src/example");
    status_line(&bench, &cwd, &[]);
    let later = bench.call(&["statusline"]).dir(&cwd);
    let later = later.input(status_json(&cwd, json!({}))).run();
    assert_eq!(later.out, format!("{}\n", private_segment()));
}

#[test]
fn a_session_on_a_pot_outside_its_profile_shows_the_warning_form() {
    let bench = Bench::standard();
    let ran = status_line(&bench, &bench.dir("work/example"), &[]);
    let expected = format!(
        "!! work on claude-private | claude-private 5h {}% 7d {}% left | next kiro-work\n",
        100 - USED_5H,
        100 - USED_7D
    );
    assert_eq!(ran.out, expected);
}

#[test]
fn with_a_configuration_that_does_not_parse_the_status_line_says_config_error() {
    let bench = Bench::bare();
    bench.write_config(&format!("version = 1\n[[pot]]\nid = {MARKER}"));
    let ran = status_line(&bench, &bench.home(), &[]);
    assert_eq!(ran.out, "tokendealer: config error\n");
    assert_eq!((ran.code, ran.err.as_str()), (0, ""));
}

#[test]
fn without_a_configuration_file_the_status_line_prints_nothing() {
    let bench = Bench::bare();
    let ran = status_line(&bench, &bench.home(), &[]);
    assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.code), ("", "", 0));
}

#[test]
fn a_status_line_with_an_unknown_flag_exits_0_and_prints_nothing() {
    let bench = Bench::standard();
    let ran = status_line(&bench, &bench.home(), &["--example-flag"]);
    assert_eq!((ran.out.as_str(), ran.code), ("", 0));
    assert!(common::lines(&ran.err).len() <= 1, "{ran:?}");
}

#[test]
fn a_status_line_given_input_that_is_not_json_exits_0() {
    let bench = Bench::standard();
    let ran = bench.call(&["statusline"]).input("Example text").run();
    // No session and no directory of a profile: the profile is unknown.
    assert_eq!((ran.out.as_str(), ran.code), ("?\n", 0));
}

#[test]
fn a_chain_that_cannot_be_decoded_is_left_out() {
    let bench = Bench::standard();
    let ran = status_line(&bench, &bench.dir("src/example"), &["--chain-b64", "***"]);
    assert_eq!(ran.out, format!("{}\n", private_segment()));
}

/// The `--chain-b64` arguments that carry `command`, as `install` writes
/// them into a settings file.
#[cfg(unix)]
fn chain(command: &str) -> [String; 2] {
    [
        "--chain-b64".to_string(),
        tokendealer::install::b64_encode(command),
    ]
}

/// Draw the status line of a session of `private` with a chained command,
/// within the deadline a status line has.
#[cfg(unix)]
fn chained_status_line(bench: &Bench, command: &str) -> Ran {
    let chain = chain(command);
    let args: Vec<&str> = chain.iter().map(String::as_str).collect();
    status_line(bench, &bench.dir("src/example"), &args)
}

/// A deadline long enough for a test that is not about time: a busy machine
/// can take longer than the second a chained command gets to start a shell.
#[cfg(unix)]
const ROOMY_DEADLINE_MS: &str = "30000";

/// [`chained_status_line`] for a test that is not about time, with a
/// deadline a busy machine cannot miss.
#[cfg(unix)]
fn roomy_chained_status_line(bench: &Bench, command: &str) -> Ran {
    let chain = chain(command);
    let cwd = bench.dir("src/example");
    bench
        .call(&["statusline", &chain[0], &chain[1]])
        .env(tokendealer::cli::TEST_DEADLINE_ENV, ROOMY_DEADLINE_MS)
        .input(status_json(&cwd, two_windows()))
        .dir(&cwd)
        .run()
}

#[cfg(unix)]
#[test]
fn the_output_of_a_chained_command_comes_first() {
    let bench = Bench::standard();
    let ran = roomy_chained_status_line(&bench, "printf 'Example Model in example'");
    let expected = format!("Example Model in example | {}\n", private_segment());
    assert_eq!(ran.out, expected);
}

#[cfg(unix)]
#[test]
fn only_the_last_line_of_a_chained_command_is_joined_with_ours() {
    let bench = Bench::standard();
    let ran = roomy_chained_status_line(&bench, "printf 'first line\\nsecond line\\n'");
    let expected = format!("first line\nsecond line | {}\n", private_segment());
    assert_eq!(ran.out, expected);
}

#[cfg(unix)]
#[test]
fn a_chained_command_gets_the_input_of_the_status_line() {
    let bench = Bench::standard();
    let cwd = bench.dir("src/example");
    let copy = bench.notes().join("chain.stdin");
    let chain = chain(&format!("cat > '{}'", copy.display()));
    let input = status_json(&cwd, two_windows());
    let call = bench.call(&["statusline", &chain[0], &chain[1]]);
    let call = call.env(tokendealer::cli::TEST_DEADLINE_ENV, ROOMY_DEADLINE_MS);
    call.input(&input).dir(&cwd).run();
    assert_eq!(fs::read_to_string(copy).unwrap(), input);
}

#[cfg(unix)]
#[test]
fn a_chained_command_that_fails_costs_only_its_own_output() {
    let bench = Bench::standard();
    let ran = chained_status_line(&bench, "printf 'half a line'; exit 3");
    assert_eq!(ran.out, format!("{}\n", private_segment()));
}

#[cfg(unix)]
#[test]
fn a_chained_command_that_takes_too_long_costs_only_its_own_output() {
    let bench = Bench::standard();
    let started = std::time::Instant::now();
    let ran = chained_status_line(&bench, "exec sleep 20");
    assert_eq!(ran.out, format!("{}\n", private_segment()));
    // The deadline of a hook covers the chained command as well.
    let deadline = std::time::Duration::from_millis(tokendealer::cli::HOOK_DEADLINE_MS);
    assert!(started.elapsed() < deadline * 2, "{:?}", started.elapsed());
}

#[cfg(unix)]
#[test]
fn a_chained_command_still_shows_while_the_configuration_is_missing() {
    let bench = Bench::bare();
    let chain = chain("printf 'Example Model'");
    let call = bench.call(&["statusline", &chain[0], &chain[1]]);
    let call = call.env(tokendealer::cli::TEST_DEADLINE_ENV, ROOMY_DEADLINE_MS);
    assert_eq!(call.input("{}").run().out, "Example Model\n");
}

/// Write a Kiro session log into the home directory in which two turns of
/// this moment cost `credits` each.
fn kiro_log(bench: &Bench, credits: f64) {
    let turn = json!({
        "timestamp": time::format_rfc3339(time::now()),
        "payload": {
            "type": "usage_summary",
            "promptTurnSummaries": [{ "unit": "credit", "usage": credits }],
        },
    });
    let other = json!({
        "timestamp": time::format_rfc3339(time::now()),
        "payload": { "type": "assistant", "content": "Example answer" },
    });
    let dir = bench.dir(".kiro/sessions/workspace-a/sess_0a1b2c3d");
    fs::write(
        dir.join("messages.jsonl"),
        format!("{turn}\n{other}\n{turn}\n"),
    )
    .unwrap();
}

/// A machine with the [`TWO_POTS`]: Kiro has used a quarter of its thousand
/// credits according to its logs, and Claude Code has reported two windows
/// through its status line.
fn fed_bench() -> Bench {
    let bench = Bench::new("", TWO_POTS);
    kiro_log(&bench, 125.0);
    status_line(&bench, &bench.dir("src/example"), &[]);
    bench
}

#[test]
fn status_lists_the_pots_of_the_profile_with_what_each_has_left() {
    let bench = fed_bench();
    let status = bench.call(&["status"]).dir(&bench.dir("src/example")).run();
    assert_eq!(
        common::lines(&status.out)[0],
        "profile: private (directory matches ~/src/*)"
    );
    // Kiro's count comes from its logs, so it is marked as an estimate.
    assert_eq!(
        row_of(&status.out, "kiro-shared")[..4],
        ["1", "kiro-shared", "kiro", "~75%"]
    );
    assert_eq!(
        row_of(&status.out, "claude-private")[..4],
        ["2", "claude-private", "claude-code", "39%"]
    );
}

#[test]
fn status_as_json_holds_the_same_pots_for_a_program() {
    let bench = fed_bench();
    let cwd = bench.dir("src/example");
    let status = bench.call(&["status", "--json"]).dir(&cwd).run().json();
    assert_eq!(status["profile"]["name"], json!("private"));
    let (kiro, claude) = (&status["pots"][0], &status["pots"][1]);
    let facts = |pot: &Value| {
        (
            pot["id"].clone(),
            pot["source"].clone(),
            pot["estimate"].clone(),
        )
    };
    assert_eq!(
        facts(kiro),
        (json!("kiro-shared"), json!("kiro-sessions"), json!(true))
    );
    assert_eq!(kiro["left"], json!(0.75));
    assert_eq!(
        facts(claude),
        (
            json!("claude-private"),
            json!("claude-statusline"),
            json!(false)
        )
    );
    let used: Vec<&Value> = claude["windows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| &w["used"])
        .collect();
    assert_eq!(used, [&json!(0.34), &json!(0.61)]);
}

#[test]
fn status_as_json_carries_the_label_of_a_pot_and_null_where_it_has_none() {
    let pots = TWO_POTS.replacen(
        "id = \"kiro-shared\"",
        "id = \"kiro-shared\"\nlabel = \"Kiro (Example team)\"",
        1,
    );
    let bench = Bench::new("", &pots);
    let call = bench.call(&["status", "--json", "--profile", "private"]);
    let status = call.run().json();
    let labels: Vec<&Value> = status["pots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pot| &pot["label"])
        .collect();
    assert_eq!(labels, [&json!("Kiro (Example team)"), &Value::Null]);
}

#[test]
fn next_names_a_pot_that_takes_no_tasks_because_it_is_the_one_to_turn_to() {
    // `run` would pass this pot over; `next` answers another question.
    let pots = TWO_POTS.replacen("priority = 1", "priority = 1\nexecutor = false", 1);
    let bench = Bench::new("", &pots);
    let next = bench.call(&["next", "--profile", "work"]).run();
    assert_eq!((next.out.as_str(), next.code), ("kiro-shared\n", 0));
}

#[test]
fn the_help_of_next_says_which_pot_it_prints() {
    let bench = Bench::bare();
    let help = bench.call(&["next", "--help"]).run();
    assert_eq!(help.code, 0, "{help:?}");
    assert!(
        help.out.contains("first usable pot of the profile"),
        "{help:?}"
    );
}

#[test]
fn next_prints_the_id_of_the_best_pot_of_the_profile() {
    let bench = fed_bench();
    let next = bench.call(&["next"]).dir(&bench.dir("src/example")).run();
    assert_eq!((next.out.as_str(), next.code), ("kiro-shared\n", 0));
}

#[test]
fn next_without_a_profile_is_refused_with_exit_code_3() {
    let bench = fed_bench();
    let next = bench.call(&["next"]).dir(&bench.dir("elsewhere")).run();
    assert_eq!((next.out.as_str(), next.code), ("", 3), "{next:?}");
}

#[test]
fn next_is_refused_with_exit_code_3_when_no_pot_of_the_profile_has_anything_left() {
    let bench = Bench::new("", TWO_POTS);
    kiro_log(&bench, 500.0);
    let next = bench.call(&["next", "--profile", "work"]).run();
    assert_eq!((next.out.as_str(), next.code), ("", 3), "{next:?}");
    assert!(next.err.contains("kiro-shared (empty"), "{next:?}");
}

#[test]
fn status_marks_the_pot_the_calling_session_draws_from() {
    let bench = fed_bench();
    let call = bench.call(&["status"]).dir(&bench.dir("src/example"));
    let status = call.env("CLAUDE_CODE_SESSION_ID", SESSION).run();
    assert_eq!(row_of(&status.out, "claude-private*")[0], "2");
}

#[test]
fn status_for_a_named_profile_shows_that_profile_and_says_so() {
    let bench = fed_bench();
    let call = bench.call(&["status", "--profile", "work"]);
    let status = call.dir(&bench.dir("src/example")).run();
    assert_eq!(
        common::lines(&status.out)[0],
        "profile: work (named with --profile)"
    );
    assert_eq!(common::lines(&status.out).len(), 3, "{status:?}");
    assert_eq!(row_of(&status.out, "kiro-shared")[0], "1");
}

#[test]
fn status_with_all_ranks_every_pot_also_without_a_profile() {
    let bench = fed_bench();
    let status = bench
        .call(&["status", "--all"])
        .dir(&bench.dir("elsewhere"))
        .run();
    assert!(
        common::lines(&status.out)[0].starts_with("profile: none set"),
        "{status:?}"
    );
    assert_eq!(row_of(&status.out, "kiro-shared")[0], "1");
    assert_eq!(row_of(&status.out, "claude-private")[0], "2");
}

#[test]
fn status_for_a_profile_that_does_not_exist_is_a_usage_error() {
    let bench = fed_bench();
    let status = bench
        .call(&["status", "--profile", "example-profile"])
        .run();
    assert_eq!((status.out.as_str(), status.code), ("", 2), "{status:?}");
}

#[test]
fn a_command_without_a_configuration_file_fails_with_exit_code_4() {
    let bench = Bench::bare();
    let status = bench.call(&["status"]).run();
    assert_eq!((status.out.as_str(), status.code), ("", 4), "{status:?}");
    assert!(
        status.err.starts_with("tokendealer: configuration: "),
        "{status:?}"
    );
}

#[test]
fn a_command_without_a_configuration_file_names_the_command_that_writes_one() {
    let bench = Bench::bare();
    let status = bench.call(&["status"]).run();
    assert!(
        status.err.contains("`tokendealer config init`"),
        "{status:?}"
    );
}

#[test]
fn refresh_of_a_named_pot_without_a_usage_command_names_the_pot_and_its_client() {
    let bench = Bench::new("", POTS);
    let refresh = bench.call(&["refresh", "copilot-work"]).run();
    let expected = "copilot-work: the client copilot has no command that prints its usage\n";
    assert_eq!((refresh.out.as_str(), refresh.code), (expected, 0));
}

#[cfg(unix)]
#[test]
fn refresh_names_the_pot_and_the_client_that_printed_no_usage() {
    let bench = Bench::standard();
    bench.stand_in("kiro-cli", "printf 'Example text without usage'");
    let refresh = bench.call(&["refresh", "kiro-work"]).run();
    let expected = "kiro-work: the client kiro (kiro-cli) printed no usage\n";
    assert_eq!((refresh.out.as_str(), refresh.code), (expected, 0));
}

/// Put a stand-in `kiro-cli` on `PATH` that writes down its arguments and
/// prints what the real one prints for `/usage`, colour codes included: a
/// plan of ten thousand credits that resets with the coming month.
#[cfg(unix)]
fn kiro_usage_stand_in(bench: &Bench) {
    let reset = time::format_date(time::next_month_start(time::now()));
    let notes = bench.notes().join("kiro-cli.args");
    bench.stand_in(
        "kiro-cli",
        &format!(
            "printf '%s\\n' \"$@\" > '{}'\n\
             printf '\\033[1mEstimated Usage\\033[0m | resets on {reset} | KIRO POWER\\n'\n\
             printf '\\033[38;5;141mCredits (199.37 of 10000 covered in plan)\\033[0m, 2.0%%\\n'\n\
             printf 'Overages: \\033[32mEnabled\\033[0m\\n'",
            notes.display()
        ),
    );
}

#[cfg(unix)]
#[test]
fn refresh_reads_the_limit_from_the_coloured_usage_text_of_the_client() {
    let bench = Bench::standard();
    kiro_usage_stand_in(&bench);
    let before = bench.call(&["status", "--profile", "work"]).run();
    assert_eq!(row_of(&before.out, "kiro-work")[3], "-");
    let refresh = bench.call(&["refresh"]).run();
    assert_eq!(refresh.code, 0, "{refresh:?}");
    assert!(
        refresh.out.starts_with("kiro-work (98% left, resets in "),
        "{refresh:?}"
    );
    let after = bench.call(&["status", "--profile", "work"]).run();
    assert_eq!(row_of(&after.out, "kiro-work")[3], "98%");
    assert!(after.out.contains("199.4 of 10000 credits"), "{after:?}");
}

#[cfg(unix)]
#[test]
fn refresh_starts_the_usage_command_of_the_client_and_nothing_else() {
    let bench = Bench::standard();
    kiro_usage_stand_in(&bench);
    bench.call(&["refresh", "kiro-work"]).run();
    let args = bench.note("kiro-cli", "args").unwrap();
    assert_eq!(
        common::lines(&args),
        ["chat", "--v2", "--no-interactive", "/usage"]
    );
}

#[cfg(unix)]
#[test]
fn refresh_reports_a_client_that_fails_and_exits_with_the_code_of_a_client_error() {
    let bench = Bench::standard();
    bench.stand_in("kiro-cli", "printf 'Example failure'\nexit 1");
    let refresh = bench.call(&["refresh"]).run();
    assert_eq!((refresh.out.as_str(), refresh.code), ("", 5), "{refresh:?}");
    assert_eq!(
        refresh.err,
        "tokendealer: kiro-work: client: kiro-cli ended with exit code 1\n"
    );
}

#[test]
fn refresh_for_a_pot_that_does_not_exist_is_a_usage_error() {
    let bench = Bench::new("", POTS);
    let refresh = bench.call(&["refresh", "example-pot"]).run();
    assert_eq!((refresh.out.as_str(), refresh.code), ("", 2), "{refresh:?}");
}
