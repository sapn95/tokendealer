use super::*;

#[test]
fn output_up_to_the_limit_is_kept_whole() {
    let (kept, cut) = read_bounded(&b"Example"[..], 7).unwrap();
    assert_eq!((kept.as_slice(), cut), (&b"Example"[..], false));
}

#[test]
fn output_past_the_limit_is_cut_and_said_to_be() {
    let (kept, cut) = read_bounded(&b"Example output"[..], 7).unwrap();
    assert_eq!((kept.as_slice(), cut), (&b"Example"[..], true));
}

#[test]
fn output_past_the_limit_is_still_read_to_its_end() {
    let mut source = io::Cursor::new(vec![b'x'; 10_000]);
    read_bounded(&mut source, 100).unwrap();
    assert_eq!(source.position(), 10_000);
}

#[test]
fn a_character_the_limit_cut_in_two_is_dropped() {
    let text = "Büro";
    let cut_in_u_umlaut = text.as_bytes()[..2].to_vec();
    assert_eq!(text_of(cut_in_u_umlaut, true), Some("B".to_string()));
}

#[test]
fn half_a_character_at_the_end_of_whole_output_is_not_text() {
    let half = "Büro".as_bytes()[..2].to_vec();
    assert_eq!(text_of(half, false), None);
}

#[test]
fn a_wrong_byte_inside_cut_output_is_not_text() {
    assert_eq!(text_of(vec![b'a', 0xff, b'b'], true), None);
}

#[cfg(unix)]
#[test]
fn capture_reports_a_timeout_as_a_client_error() {
    let stage = Stage::new("echo Example-output\nexec sleep 20");
    let limits = Limits {
        time: Duration::from_secs(1),
        grace: ROOMY.grace,
    };
    let message = client_error(stage.capture(limits));
    assert_eq!(message, "example-tool ran out of time");
}

#[cfg(unix)]
#[test]
fn capture_reports_a_failed_program_without_quoting_what_it_printed() {
    let stage = Stage::new("echo Example-output\nexit 3");
    let message = client_error(stage.capture(ROOMY));
    assert_eq!(message, "example-tool ended with exit code 3");
}

#[cfg(unix)]
#[test]
fn capture_refuses_output_that_is_not_utf8_without_quoting_it() {
    let stage = Stage::new("printf 'Example-output \\377\\376\\n'");
    let message = client_error(stage.capture(ROOMY));
    assert_eq!(message, "example-tool printed text that is not UTF-8");
}

#[cfg(unix)]
#[test]
fn capture_discards_standard_error() {
    // The script itself says where its standard error leads.
    let stage = Stage::new(
        "echo Example-error >&2\n\
             if [ /dev/fd/2 -ef /dev/null ]; then echo discarded; else echo kept; fi",
    );
    assert_eq!(stage.capture(ROOMY).unwrap(), "discarded\n");
}

#[cfg(unix)]
#[test]
fn capture_keeps_the_limit_and_lets_the_program_write_the_rest() {
    // Past the limit by far more than a pipe holds: a program nobody
    // reads from any more would stop here, or fail at writing, and
    // either way never reach its last command.
    let written = MAX_CAPTURE_BYTES + 512 * 1024;
    let stage = Stage::new(&format!(
        "head -c {written} /dev/zero | tr '\\0' 'x' && echo end > finished"
    ));
    let output = stage.capture(ROOMY).unwrap();
    assert_eq!(output.len() as u64, MAX_CAPTURE_BYTES);
    assert!(output.bytes().all(|byte| byte == b'x'));
    assert_eq!(stage.note("finished"), Some("end".to_string()));
}

#[cfg(unix)]
#[test]
fn capture_does_not_wait_for_output_something_else_holds_open() {
    // The sleep in the background inherits the output and would keep it
    // open for twenty seconds after the script has ended.
    let stage = Stage::new("sleep 20 &\necho $! > holder\necho Example-output");
    let limits = Limits {
        time: ROOMY.time,
        grace: Duration::from_millis(300),
    };
    let started = Instant::now();
    let result = stage.capture(limits);
    let took = started.elapsed();
    // The sleep is this test's own, and is not left to run out.
    shell_kill("-TERM", stage.pid("holder"));
    assert_eq!(
        client_error(result),
        "example-tool left its output open or unreadable"
    );
    assert!(took < SOON);
}

#[cfg(unix)]
#[test]
fn capture_all_keeps_both_outputs_apart_with_the_exit_code() {
    let mut stage = Stage::new("cat\necho Example-error >&2\nexit 3");
    stage.plan.stdin = Some("Example-input".to_string());
    let captured =
        capture_all_within(&stage.plan, stage.dir.path(), ROOMY, &stage.env(), 1024).unwrap();
    assert_eq!(captured.code, 3);
    assert_eq!(captured.stdout, b"Example-input");
    assert_eq!(captured.stderr, b"Example-error\n");
    assert!(!captured.cut);
}

#[cfg(unix)]
#[test]
fn capture_all_says_when_an_output_was_cut() {
    let stage = Stage::new("echo 0123456789\necho Example >&2");
    let captured =
        capture_all_within(&stage.plan, stage.dir.path(), ROOMY, &stage.env(), 4).unwrap();
    assert_eq!(captured.stdout, b"0123");
    assert_eq!(captured.stderr, b"Exam");
    assert!(captured.cut);
}

#[cfg(unix)]
#[test]
fn capture_all_ends_a_run_that_takes_too_long_with_the_timeout_code() {
    let stage = Stage::new(&format!("echo Example-output\n{WAIT_20S}"));
    let limits = Limits {
        time: Duration::from_secs(1),
        grace: ROOMY.grace,
    };
    let started = std::time::Instant::now();
    let captured =
        capture_all_within(&stage.plan, stage.dir.path(), limits, &stage.env(), 1024).unwrap();
    assert_eq!(captured.code, TIMEOUT_EXIT);
    assert_eq!(captured.stdout, b"Example-output\n");
    assert!(started.elapsed() < SOON);
}

#[cfg(unix)]
#[test]
fn capture_all_refuses_output_that_a_left_behind_child_keeps_open() {
    let stage = Stage::new(&format!("( {WAIT_20S} ) &\nexit 0"));
    let limits = Limits {
        time: ROOMY.time,
        grace: Duration::from_millis(300),
    };
    let message = client_error(capture_all_within(
        &stage.plan,
        stage.dir.path(),
        limits,
        &stage.env(),
        1024,
    ));
    assert_eq!(message, "example-tool left its output open or unreadable");
}

#[test]
fn capture_all_of_a_missing_program_is_a_client_error() {
    let tmp = tempfile::tempdir().unwrap();
    let env = env_of(&[("PATH", &tmp.path().to_string_lossy())]);
    let plan = plan_for("example-tool");
    let message = client_error(capture_all(&plan, tmp.path(), 30, &env, 1024));
    assert_eq!(message, "example-tool is not on PATH");
}
