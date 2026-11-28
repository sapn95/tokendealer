//! End to end: `tokendealer run`, from the refusals to a real hand-over.
//!
//! The clients are stand-ins: shell scripts on the `PATH` of the test that
//! write down what they were given. The refusals need none and run on every
//! system.

// Test code may fail loudly; that is what it is for.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Bench, MARKER, Ran};

/// The task that is handed over.
const TASK: &str = "Summarise the README.";

/// A Kiro pot for `work` whose tasks may inherit one variable of the cloud
/// account, while the default settings clear the whole `AWS_` family.
const WORK_POT: &str = r#"
[[pot]]
id = "kiro-work"
client = "kiro"
profiles = ["work"]
env_pass = ["AWS_PROFILE"]
"#;

/// A pot for `work` that is paid per use, and nothing else.
const METERED_POT: &str = r#"
[[pot]]
id = "claude-work"
client = "claude-code"
profiles = ["work"]
cost = "metered"
"#;

/// Ask for [`TASK`] to be handed over from a directory of the profile
/// `work`, with these arguments in front of the task.
fn run_task(bench: &Bench, args: &[&str]) -> Ran {
    let mut all = vec!["run"];
    all.extend(args);
    all.extend(["--", TASK]);
    bench.call(&all).dir(&bench.dir("work/example")).run()
}

/// Assert that a task was refused by a rule: exit code 3, a reason on
/// standard error, and nothing on standard output.
fn assert_refused(ran: &Ran, reason: &str) {
    assert_eq!((ran.code, ran.out.as_str()), (3, ""), "{ran:?}");
    assert!(ran.err.starts_with("tokendealer: refused: "), "{ran:?}");
    assert!(ran.err.contains(reason), "{ran:?}");
}

#[test]
fn a_task_from_a_directory_without_a_profile_is_refused_with_exit_code_3() {
    let bench = Bench::new("", WORK_POT);
    let call = bench.call(&["run", "--", TASK]);
    let ran = call.dir(&bench.dir("elsewhere")).run();
    assert_refused(&ran, "no profile applies to the directory of the task");
}

#[test]
fn a_task_that_asks_for_more_than_max_mode_is_refused() {
    let bench = Bench::new("", WORK_POT);
    let ran = run_task(&bench, &["--mode", "write"]);
    assert_refused(
        &ran,
        "the mode write is above settings.max_mode, which is read",
    );
}

#[test]
fn a_metered_pot_gets_no_task_that_does_not_name_it() {
    let bench = Bench::new("", METERED_POT);
    let ran = run_task(&bench, &["--dry-run"]);
    assert_refused(
        &ran,
        "claude-work (metered, and settings.run_metered is off)",
    );
}

#[test]
fn a_metered_pot_takes_a_task_that_names_it() {
    let bench = Bench::new("", METERED_POT);
    bench.installed("claude");
    let ran = run_task(&bench, &["--dry-run", "--pot", "claude-work"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert_eq!(
        common::lines(&ran.out)[0],
        "pot: claude-work (profile work)"
    );
}

#[cfg(unix)]
#[test]
fn a_metered_pot_takes_a_task_when_the_settings_allow_it() {
    let bench = Bench::new("run_metered = true", METERED_POT);
    bench.recording_stand_in("claude", "Example answer", 0);
    let ran = run_task(&bench, &["--dry-run"]);
    assert_eq!(
        common::lines(&ran.out)[0],
        "pot: claude-work (profile work)"
    );
}

#[test]
fn a_task_for_a_pot_of_another_profile_is_refused() {
    let bench = Bench::new("", common::POTS);
    let ran = run_task(&bench, &["--dry-run", "--pot", "claude-private"]);
    assert_refused(&ran, "the pot claude-private is not for the profile work");
}

#[test]
fn a_dry_run_prints_no_part_of_the_task() {
    let bench = Bench::new("", WORK_POT);
    bench.installed("kiro-cli");
    let task = format!("{MARKER} Example-task-word");
    let call = bench.call(&["run", "--dry-run", "--pot", "kiro-work", "--", &task]);
    let ran = call.dir(&bench.dir("work/example")).run();
    assert_eq!(ran.code, 0, "{ran:?}");
    assert!(
        ran.out
            .starts_with("pot: kiro-work (profile work)\nruns: kiro-cli chat ")
    );
    for word in task.split(' ') {
        assert!(
            !ran.out.contains(word) && !ran.err.contains(word),
            "{ran:?}"
        );
    }
}

#[test]
fn a_dry_run_names_the_variable_that_env_pass_keeps() {
    let bench = Bench::new("", WORK_POT);
    bench.installed("kiro-cli");
    let ran = run_task(&bench, &["--dry-run", "--pot", "kiro-work"]);
    assert_eq!(common::lines(&ran.out).last(), Some(&"keeps: AWS_PROFILE"));
}

#[test]
fn a_task_of_nothing_but_white_space_is_a_usage_error() {
    let bench = Bench::new("", WORK_POT);
    let ran = bench.call(&["run"]).input("  \n").run();
    assert_eq!((ran.code, ran.out.as_str()), (2, ""), "{ran:?}");
}

#[test]
fn a_timeout_of_zero_seconds_is_a_usage_error() {
    let bench = Bench::new("", WORK_POT);
    let ran = run_task(&bench, &["--timeout", "0"]);
    assert_eq!((ran.code, ran.out.as_str()), (2, ""), "{ran:?}");
}

/// The answer the stand-in client gives.
#[cfg(unix)]
const ANSWER: &str = "Example answer from the stand-in";

/// The exit code the stand-in client ends with.
#[cfg(unix)]
const CLIENT_EXIT: i32 = 7;

/// A machine with the [`WORK_POT`] and a stand-in `kiro-cli` that writes
/// down what it is given.
#[cfg(unix)]
fn bench_with_client() -> Bench {
    let bench = Bench::new("", WORK_POT);
    bench.recording_stand_in("kiro-cli", ANSWER, CLIENT_EXIT);
    bench
}

/// Hand [`TASK`] over on `bench`, from an environment that holds a token of
/// another client and two variables of a cloud account.
#[cfg(unix)]
fn hand_over(bench: &Bench) -> Ran {
    bench
        .call(&["run", "--", TASK])
        .dir(&bench.dir("work/example"))
        .env("GH_TOKEN", "example-token-value")
        .env("AWS_REGION", "example-region")
        .env("AWS_PROFILE", "example-profile")
        .run()
}

/// The names of the variables the stand-in client was started with.
#[cfg(unix)]
fn client_variables(bench: &Bench) -> Vec<String> {
    let names = bench.note("kiro-cli", "env").unwrap();
    names.lines().map(str::to_string).collect()
}

#[cfg(unix)]
#[test]
fn the_answer_of_the_client_arrives_on_standard_output() {
    let bench = bench_with_client();
    assert_eq!(hand_over(&bench).out, format!("{ANSWER}\n"));
}

#[cfg(unix)]
#[test]
fn the_exit_code_of_the_client_is_passed_on() {
    let bench = bench_with_client();
    assert_eq!(hand_over(&bench).code, CLIENT_EXIT);
}

#[cfg(unix)]
#[test]
fn the_client_gets_the_wrapped_task_on_standard_input() {
    use tokendealer::config::{DEFAULT_TEMPLATE, TEXT_ACCESS_READ, fill};
    let bench = bench_with_client();
    hand_over(&bench);
    let cwd = bench.dir("work/example");
    let values = [
        ("task", TASK),
        ("cwd", &*cwd.to_string_lossy()),
        ("access", TEXT_ACCESS_READ),
    ];
    let wrapped = fill(DEFAULT_TEMPLATE, &values);
    assert_eq!(bench.note("kiro-cli", "stdin"), Some(wrapped));
}

#[cfg(unix)]
#[test]
fn the_client_is_started_with_the_arguments_of_a_read_only_task() {
    let bench = bench_with_client();
    hand_over(&bench);
    let args = bench.note("kiro-cli", "args").unwrap();
    let expected = [
        "chat",
        "--agent-engine",
        "v2",
        "--no-interactive",
        "--wrap",
        "never",
        "--trust-tools=fs_read,grep,glob",
    ];
    assert_eq!(common::lines(&args), expected);
}

#[cfg(unix)]
#[test]
fn the_client_is_told_that_it_runs_a_handed_over_task() {
    let bench = bench_with_client();
    hand_over(&bench);
    assert!(client_variables(&bench).contains(&"TOKENDEALER_DEPTH".to_string()));
}

#[cfg(unix)]
#[test]
fn an_account_variable_of_another_client_does_not_reach_the_client() {
    let bench = bench_with_client();
    hand_over(&bench);
    assert!(!client_variables(&bench).contains(&"GH_TOKEN".to_string()));
}

#[cfg(unix)]
#[test]
fn a_variable_of_the_cloud_account_does_not_reach_the_client() {
    let bench = bench_with_client();
    hand_over(&bench);
    assert!(!client_variables(&bench).contains(&"AWS_REGION".to_string()));
}

#[cfg(unix)]
#[test]
fn a_variable_that_env_pass_names_reaches_the_client_despite_its_prefix() {
    let bench = bench_with_client();
    hand_over(&bench);
    assert!(client_variables(&bench).contains(&"AWS_PROFILE".to_string()));
}

#[cfg(unix)]
#[test]
fn the_value_of_a_variable_reaches_no_file_of_the_state_directory() {
    let bench = bench_with_client();
    let ran = hand_over(&bench);
    assert!(!ran.out.contains("example-token-value") && !ran.err.contains("example-token-value"));
    assert_eq!(
        bench.state_files_with("example-token-value"),
        Vec::<std::path::PathBuf>::new()
    );
}

#[cfg(unix)]
#[test]
fn a_task_on_standard_input_is_handed_over_like_one_in_the_arguments() {
    let bench = bench_with_client();
    let call = bench.call(&["run"]).dir(&bench.dir("work/example"));
    let ran = call.input(format!("{MARKER} on standard input")).run();
    assert_eq!(ran.code, CLIENT_EXIT, "{ran:?}");
    let given = bench.note("kiro-cli", "stdin").unwrap();
    assert!(
        given.contains(&format!("Task:\n{MARKER} on standard input\n")),
        "{given}"
    );
}

#[cfg(unix)]
#[test]
fn a_handed_over_task_does_not_hand_over_again() {
    let bench = bench_with_client();
    let call = bench
        .call(&["run", "--", TASK])
        .dir(&bench.dir("work/example"));
    let ran = call.env("TOKENDEALER_DEPTH", "1").run();
    assert_refused(&ran, "a handed-over task does not hand over again");
    assert_eq!(bench.note("kiro-cli", "args"), None);
}

#[cfg(unix)]
#[test]
fn a_dry_run_starts_no_client() {
    let bench = bench_with_client();
    let ran = run_task(&bench, &["--dry-run"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert_eq!(bench.note("kiro-cli", "args"), None);
}

#[cfg(unix)]
#[test]
fn a_client_that_runs_out_of_time_is_ended_and_the_exit_code_is_124() {
    let bench = Bench::new("", WORK_POT);
    // `exec`, so that the request to end reaches the program that sleeps.
    bench.stand_in("kiro-cli", "exec sleep 30");
    let started = std::time::Instant::now();
    let ran = run_task(&bench, &["--timeout", "1"]);
    assert_eq!(ran.code, tokendealer::process::TIMEOUT_EXIT, "{ran:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(15));
}

#[test]
fn a_dry_run_for_a_named_pot_whose_client_is_not_installed_fails_like_the_run() {
    let bench = Bench::new("", WORK_POT);
    for args in [
        &["--dry-run", "--pot", "kiro-work"][..],
        &["--pot", "kiro-work"],
    ] {
        let ran = run_task(&bench, args);
        assert_eq!((ran.code, ran.out.as_str()), (5, ""), "{ran:?}");
        assert_eq!(ran.err, "tokendealer: client: kiro-cli is not on PATH\n");
    }
}

#[test]
fn a_task_for_a_client_that_is_not_installed_is_refused() {
    let bench = Bench::new("", WORK_POT);
    let ran = run_task(&bench, &[]);
    assert_refused(&ran, "kiro-work (kiro-cli is not on PATH)");
}
