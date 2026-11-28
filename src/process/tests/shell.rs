use super::*;

#[test]
fn a_command_line_runs_through_sh_as_one_argument() {
    let command = "example-statusline --short \"a b\"";
    let line = shell_line(command, "{}", false);
    let args = vec!["-c".to_string(), command.to_string()];
    assert_eq!((line.plan.program.as_str(), line.plan.args), ("sh", args));
    assert_eq!(line.raw_tail, None);
}

#[test]
fn on_windows_a_command_line_reaches_cmd_unquoted_by_us_inside_one_pair_of_quotes() {
    let command = r#"node "C:\Program Files\example\status.js""#;
    let line = shell_line(command, "{}", true);
    let flags = ["/D", "/S", "/C"].map(str::to_string).to_vec();
    assert_eq!((line.plan.program.as_str(), line.plan.args), ("cmd", flags));
    assert_eq!(line.raw_tail, Some(format!("\"{command}\"")));
}

#[test]
fn a_command_line_gets_the_input_and_the_environment_as_they_are() {
    for windows in [false, true] {
        let plan = shell_line("example-statusline", "{\"example\":1}", windows).plan;
        assert_eq!(plan.stdin.as_deref(), Some("{\"example\":1}"));
        assert!(plan.env.is_empty() && plan.env_remove.is_empty());
    }
}
