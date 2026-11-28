use super::*;

#[test]
fn an_exit_code_from_0_to_255_is_reported_as_it_is() {
    for code in [0, 1, 2, 124, 255] {
        assert_eq!(exit_code(Some(code), None), code);
    }
}

#[test]
fn an_exit_code_outside_0_to_255_is_reported_as_1() {
    // 0xC0000005 is how Windows reports an access violation.
    for code in [-1, 256, i32::MIN, i32::MAX, -1_073_741_819] {
        assert_eq!(exit_code(Some(code), None), 1);
    }
}

#[test]
fn a_signal_is_reported_as_128_plus_its_number() {
    for signal in [1, 9, 15] {
        assert_eq!(exit_code(None, Some(signal)), 128 + signal);
    }
}

#[test]
fn an_end_without_code_and_signal_is_never_reported_as_0() {
    assert_eq!(exit_code(None, None), 1);
    assert_eq!(exit_code(None, Some(0)), 1);
    assert_eq!(exit_code(None, Some(i32::MAX)), 1);
}

/// The request to end the process 4242 on a Unix machine on which
/// exactly `files` can be run.
fn unix_end_request(files: &[&str]) -> Option<EndRequest> {
    end_request(4242, Reach::Program, &env_of(&[]), false, &only(files))
}

/// `program` with these arguments, as a request.
fn helper(program: &str, args: &[&str]) -> Option<EndRequest> {
    let args = args.iter().map(ToString::to_string).collect();
    Some((program.to_string(), args))
}

#[test]
fn on_unix_a_program_in_a_group_of_its_own_is_asked_to_end_with_its_group() {
    let request = end_request(4242, Reach::Group, &env_of(&[]), false, &anything);
    assert_eq!(request, helper("/bin/kill", &["-TERM", "--", "-4242"]));
}

#[test]
fn on_unix_the_group_of_a_program_is_killed_and_a_program_alone_has_none() {
    let kill = group_kill(4242, Reach::Group, false, &anything);
    assert_eq!(kill, helper("/bin/kill", &["-KILL", "--", "-4242"]));
    assert_eq!(group_kill(4242, Reach::Program, false, &anything), None);
    assert_eq!(group_kill(4242, Reach::Group, false, &only(&[])), None);
}

#[test]
fn on_windows_no_group_is_killed_because_taskkill_ends_the_tree() {
    assert_eq!(group_kill(4242, Reach::Group, true, &anything), None);
    let env = env_of(&[("SystemRoot", r"C:\Windows")]);
    let request = end_request(4242, Reach::Group, &env, true, &anything);
    let args = ["/T", "/F", "/PID", "4242"];
    assert_eq!(request, helper(r"C:\Windows\System32\taskkill.exe", &args));
}

/// The request that `program` sends the process 4242 the signal to end.
fn term_with(program: &str) -> Option<EndRequest> {
    let args = vec!["-TERM".to_string(), "4242".to_string()];
    Some((program.to_string(), args))
}

#[test]
fn on_unix_a_program_is_asked_to_end_with_bin_kill_and_term() {
    let both = unix_end_request(&["/usr/bin/kill", "/bin/kill"]);
    assert_eq!(both, term_with("/bin/kill"));
}

#[test]
fn on_unix_the_kill_of_usr_bin_asks_where_bin_has_none() {
    assert_eq!(
        unix_end_request(&["/usr/bin/kill"]),
        term_with("/usr/bin/kill")
    );
}

#[test]
fn on_unix_without_a_kill_program_nobody_is_asked() {
    assert_eq!(unix_end_request(&["/usr/local/bin/kill"]), None);
}

/// The request of a machine that has the shell and no `kill` program.
fn shell_only(signal: &str, reach: Reach) -> Option<EndRequest> {
    unix_signal(signal, 4242, reach, &only(&[KILL_SHELL]))
}

#[test]
fn on_unix_without_a_kill_program_the_shell_kills_in_its_place() {
    assert_eq!(
        shell_only("-TERM", Reach::Program),
        helper(
            "/bin/sh",
            &["-c", "kill \"$@\"", "sh", "-s", "TERM", "4242"]
        )
    );
    let group = ["-c", "kill \"$@\"", "sh", "-s", "KILL", "--", "-4242"];
    assert_eq!(shell_only("-KILL", Reach::Group), helper("/bin/sh", &group));
}

#[test]
fn on_unix_a_kill_program_is_preferred_to_the_shell() {
    let both = unix_signal("-TERM", 4242, Reach::Program, &anything);
    assert_eq!(both, term_with("/bin/kill"));
}

#[test]
fn a_group_is_killed_on_a_machine_with_the_shell_and_no_kill_program() {
    let kill = group_kill(4242, Reach::Group, false, &only(&[KILL_SHELL]));
    assert_eq!(kill, shell_only("-KILL", Reach::Group));
}

#[cfg(unix)]
#[test]
fn the_shells_kill_ends_a_process() {
    let mut child = Command::new("/bin/sleep").arg("20").spawn().unwrap();
    let request = unix_signal("-TERM", child.id(), Reach::Program, &only(&[KILL_SHELL]));
    assert!(ask(request, Duration::from_secs(30)));
    let status = child.wait().unwrap();
    assert_eq!(signal_of(status), Some(15));
}

#[test]
fn on_windows_a_program_is_asked_to_end_with_taskkill_below_the_system_root() {
    let env = env_of(&[("SystemRoot", r"C:\Windows")]);
    let args = ["/T", "/F", "/PID", "4242"].map(str::to_string).to_vec();
    assert_eq!(
        end_request(4242, Reach::Program, &env, true, &anything),
        Some((r"C:\Windows\System32\taskkill.exe".to_string(), args))
    );
}

#[test]
fn on_windows_there_is_no_helper_without_an_absolute_system_root() {
    let none = env_of(&[]);
    assert_eq!(
        end_request(4242, Reach::Program, &none, true, &anything),
        None
    );
    let relative = env_of(&[("SystemRoot", "Windows")]);
    assert_eq!(
        end_request(4242, Reach::Program, &relative, true, &anything),
        None
    );
}

#[test]
fn a_helper_that_cannot_be_started_has_not_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("no-such-helper");
    let request = (missing.to_string_lossy().into_owned(), Vec::new());
    assert!(!ask(Some(request), Duration::from_secs(30)));
    assert!(!ask(None, Duration::from_secs(30)));
}
