use super::*;

#[test]
fn the_program_reads_the_plans_input_and_then_its_end() {
    let mut stage = Stage::new("cat");
    stage.plan.stdin = Some("Example input\nsecond line\n".to_string());
    assert_eq!(
        stage.capture(ROOMY).unwrap(),
        "Example input\nsecond line\n"
    );
}

#[test]
fn input_larger_than_a_pipe_goes_in_while_the_output_comes_out() {
    let mut stage = Stage::new("cat");
    let input = "Example input\n".repeat(20_000);
    stage.plan.stdin = Some(input.clone());
    assert_eq!(stage.capture(ROOMY).unwrap(), input);
}

#[test]
fn without_input_the_program_reads_the_end_at_once() {
    let stage = Stage::new("cat\necho done");
    assert_eq!(stage.capture(ROOMY).unwrap(), "done\n");
}

#[test]
fn a_program_that_does_not_read_its_input_is_not_an_error() {
    let mut stage = Stage::new("exit 0");
    // More than a pipe holds, so the write cannot have gone through.
    stage.plan.stdin = Some("Example input\n".repeat(100_000));
    assert_eq!(stage.run(ROOMY).unwrap(), 0);
}

#[test]
fn arguments_reach_the_program_one_by_one_and_unread_by_a_shell() {
    let mut stage = Stage::new("printf '%s\\n' \"$@\"");
    let args = ["two words", "$HOME", "*", "a;b", ""];
    stage.plan.args = args.iter().map(ToString::to_string).collect();
    assert_eq!(
        stage.capture(ROOMY).unwrap(),
        "two words\n$HOME\n*\na;b\n\n"
    );
}

#[test]
fn a_program_that_cannot_be_started_is_a_client_error() {
    let stage = Stage::new("exit 0");
    let missing = stage.dir.path().join("no-such-directory");
    let result = run_within(&stage.plan, &missing, ROOMY, &stage.env());
    let message = client_error(result);
    assert!(message.starts_with("example-tool could not be started: "));
}

#[test]
fn the_program_runs_in_the_given_directory() {
    let stage = Stage::new("pwd -P");
    let printed = stage.capture(ROOMY).unwrap();
    assert_eq!(
        Path::new(printed.trim_end()),
        fs::canonicalize(stage.dir.path()).unwrap()
    );
}

/// A script that prints one variable cargo gives every test run, or
/// `removed` when it is not set.
const PRINT_PKG_NAME: &str = "printf '%s' \"${CARGO_PKG_NAME-removed}\"";

#[test]
fn the_program_inherits_the_environment_of_this_process() {
    // Fails when the tests are not started by cargo; the two tests after
    // this one mean nothing then.
    let inherited = std::env::var("CARGO_PKG_NAME").expect("run the tests with cargo");
    let stage = Stage::new(PRINT_PKG_NAME);
    assert_eq!(stage.capture(ROOMY).unwrap(), inherited);
}

#[test]
fn a_variable_the_plan_removes_does_not_reach_the_program() {
    let mut stage = Stage::new(PRINT_PKG_NAME);
    stage.plan.env_remove = vec!["CARGO_PKG_*".to_string()];
    assert_eq!(stage.capture(ROOMY).unwrap(), "removed");
}

#[test]
fn a_variable_the_plan_keeps_reaches_the_program_despite_the_prefix() {
    let mut stage = Stage::new(PRINT_PKG_NAME);
    stage.plan.env_remove = vec!["CARGO_PKG_*".to_string()];
    stage.plan.env_keep = vec!["CARGO_PKG_NAME".to_string()];
    assert_eq!(stage.capture(ROOMY).unwrap(), env!("CARGO_PKG_NAME"));
}

#[test]
fn a_variable_next_to_a_kept_one_is_still_removed() {
    let mut stage = Stage::new("printf '%s' \"${CARGO_PKG_VERSION-removed}\"");
    stage.plan.env_remove = vec!["CARGO_PKG_*".to_string()];
    stage.plan.env_keep = vec!["CARGO_PKG_NAME".to_string()];
    assert_eq!(stage.capture(ROOMY).unwrap(), "removed");
}

#[test]
fn a_variable_the_plan_sets_reaches_the_program() {
    let mut stage = Stage::new("printf '%s' \"$EXAMPLE_SETTING\"");
    stage.plan.env = BTreeMap::from([("EXAMPLE_SETTING".to_string(), "a value".to_string())]);
    assert_eq!(stage.capture(ROOMY).unwrap(), "a value");
}

#[test]
fn a_variable_the_plan_removes_and_sets_has_the_plans_value() {
    let mut stage = Stage::new(PRINT_PKG_NAME);
    stage.plan.env_remove = vec!["CARGO_PKG_*".to_string()];
    stage.plan.env = BTreeMap::from([("CARGO_PKG_NAME".to_string(), "Example".to_string())]);
    assert_eq!(stage.capture(ROOMY).unwrap(), "Example");
}

#[test]
fn the_exit_code_of_the_program_is_returned() {
    assert_eq!(Stage::new("exit 7").run(ROOMY).unwrap(), 7);
    assert_eq!(Stage::new("exit 0").run(ROOMY).unwrap(), 0);
}

#[test]
fn a_program_ended_by_a_signal_gives_128_plus_the_signal() {
    const SIGKILL: i32 = 9;
    let stage = Stage::new("kill -KILL $$");
    assert_eq!(stage.run(ROOMY).unwrap(), 128 + SIGKILL);
}

#[test]
fn text_behind_the_arguments_is_one_more_argument_off_windows() {
    let stage = Stage::new("printf '%s' \"$1\" > args");
    let outputs = (Stdio::null(), Stdio::null());
    let mut child = start(
        &stage.plan,
        Some("\"a b\" c"),
        stage.dir.path(),
        &stage.env(),
        outputs,
        Reach::Program,
    )
    .unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(stage.note("args").as_deref(), Some("\"a b\" c"));
}
