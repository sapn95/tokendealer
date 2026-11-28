use super::*;

/// A tempdir with one `.cmd` file in it, and the plan that starts it by
/// its name without the extension.
fn cmd_stage(body: &str) -> (tempfile::TempDir, ExecPlan) {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("example-tool.cmd");
    fs::write(script, format!("@echo off\r\n{body}\r\n")).unwrap();
    (dir, plan_for("example-tool"))
}

/// The machine a [`cmd_stage`] is found on: a `PATH` of its tempdir only.
fn cmd_env(dir: &tempfile::TempDir) -> impl Fn(&str) -> Option<String> + use<> {
    env_of(&[("PATH", &dir.path().to_string_lossy())])
}

#[test]
fn on_windows_a_cmd_file_gets_the_variables_the_plan_sets() {
    let (dir, mut plan) = cmd_stage("echo %EXAMPLE_SETTING%");
    plan.env = BTreeMap::from([("EXAMPLE_SETTING".to_string(), "example".to_string())]);
    let output = capture(&plan, dir.path(), 60, &cmd_env(&dir)).unwrap();
    assert_eq!(output.trim_end(), "example");
}

#[test]
fn on_windows_a_command_line_with_quotes_arrives_as_it_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let spaced = dir.path().join("Example Tools");
    fs::create_dir(&spaced).unwrap();
    let script = spaced.join("example-status.cmd");
    fs::write(&script, "@echo off\r\necho %~1\r\n").unwrap();
    // Both the program and its argument hold a space, so both are in
    // quotes, the way a user writes a status line command.
    let command = format!("\"{}\" \"Example Model\"", script.display());
    let system = std::env::var("SystemRoot").unwrap();
    let path = format!("{system}\\System32");
    let env = env_of(&[("PATH", path.as_str())]);
    let limit = Duration::from_secs(30);
    let running = start_shell_briefly(&command, "", dir.path(), &env).unwrap();
    let printed = running.finish(limit, &env).unwrap();
    assert_eq!(printed.trim_end(), "Example Model");
}

#[test]
fn on_windows_the_exit_code_of_a_cmd_file_is_returned() {
    let (dir, plan) = cmd_stage("exit /b 7");
    let code = run_to_end(&plan, dir.path(), 60, &cmd_env(&dir)).unwrap();
    assert_eq!(code, 7);
}

#[test]
fn on_windows_a_program_without_a_runnable_file_is_a_client_error() {
    let (dir, _) = cmd_stage("exit /b 0");
    let plan = plan_for("example-other-tool");
    let message = client_error(run_to_end(&plan, dir.path(), 60, &cmd_env(&dir)));
    assert_eq!(message, "example-other-tool is not on PATH");
}
