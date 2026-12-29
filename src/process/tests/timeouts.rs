use super::*;

#[test]
fn a_program_that_runs_out_of_time_is_ended_and_reported_as_a_timeout() {
    // Three seconds leave a busy machine time to start the script and
    // let it write its process id before the limit.
    let stage = Stage::new("echo $$ > pid\nexec sleep 20");
    let started = Instant::now();
    let code = run_to_end(&stage.plan, stage.dir.path(), 3, &stage.env()).unwrap();
    assert_eq!(code, TIMEOUT_EXIT);
    assert!(started.elapsed() >= Duration::from_secs(3));
    assert!(started.elapsed() < SOON);
    assert!(!shell_kill("-0", stage.pid("pid")));
}

/// A script that notes that it was asked to end, and then does.
fn obliging() -> Stage {
    Stage::new(&format!(
        "trap 'echo asked > asked; exit 0' TERM\necho ready > ready\n{WAIT_20S}"
    ))
}

#[test]
fn a_program_that_ran_out_of_time_is_first_asked_to_end() {
    if !can_ask_to_end() {
        return;
    }
    let stage = obliging();
    let mut child = stage.spawn_ready();
    let status = wait_limited(
        &mut child,
        out_of_time(ROOMY.grace),
        Reach::Program,
        &env_of(&[]),
    )
    .unwrap();
    assert!(status.is_none());
    assert_eq!(stage.note("asked"), Some("asked".to_string()));
}

#[test]
fn a_program_that_ends_when_asked_is_not_given_the_whole_grace_period() {
    if !can_ask_to_end() {
        return;
    }
    let stage = obliging();
    let mut child = stage.spawn_ready();
    let started = Instant::now();
    wait_limited(
        &mut child,
        out_of_time(ROOMY.grace),
        Reach::Program,
        &env_of(&[]),
    )
    .unwrap();
    assert!(started.elapsed() < SOON);
}

#[test]
fn a_program_that_ignores_the_request_is_killed_after_the_grace_period() {
    if !can_ask_to_end() {
        return;
    }
    let stage = Stage::new(&format!("trap '' TERM\necho ready > ready\n{WAIT_20S}"));
    let mut child = stage.spawn_ready();
    let pid = child.id();
    // Long enough that a busy machine starts the helper within it.
    let grace = Duration::from_secs(3);
    let started = Instant::now();
    wait_limited(&mut child, out_of_time(grace), Reach::Program, &env_of(&[])).unwrap();
    // It outlived the request, so only the kill can have ended it.
    assert!(started.elapsed() >= grace);
    assert!(started.elapsed() < SOON);
    assert!(!shell_kill("-0", pid));
}

#[test]
fn a_program_nobody_could_ask_is_killed_without_waiting() {
    let stage = Stage::new(&format!("echo ready > ready\n{WAIT_20S}"));
    let mut child = stage.spawn_ready();
    let pid = child.id();
    let started = Instant::now();
    end(&mut child, None, None, ROOMY.grace).unwrap();
    assert!(started.elapsed() < SOON);
    assert!(!shell_kill("-0", pid));
}

#[test]
fn a_helper_that_hangs_is_ended_and_has_not_asked() {
    let request = ("/bin/sleep".to_string(), vec!["30".to_string()]);
    let started = Instant::now();
    assert!(!ask(Some(request), Duration::from_millis(100)));
    assert!(started.elapsed() < SOON);
}

#[test]
fn a_watched_program_that_ends_by_itself_keeps_its_exit_code() {
    let stage = Stage::new("exit 7");
    let ending = run_watched(&stage.plan, stage.dir.path(), 20, &stage.env(), || false);
    assert_eq!(ending.unwrap(), Ending::Exited(7));
}

#[test]
fn a_watched_program_is_ended_when_the_watch_says_so() {
    let stage = Stage::new("echo $$ > pid\nexec sleep 20");
    let started = Instant::now();
    let mut looks = 0;
    let ending = run_watched(&stage.plan, stage.dir.path(), 20, &stage.env(), || {
        looks += 1;
        looks == 2
    });
    assert_eq!(ending.unwrap(), Ending::Stopped);
    assert!(started.elapsed() >= 2 * WATCH_INTERVAL);
    assert!(started.elapsed() < SOON);
    assert!(!shell_kill("-0", stage.pid("pid")));
}

#[test]
fn a_watched_program_still_has_its_time_limit() {
    let stage = Stage::new("exec sleep 20");
    let started = Instant::now();
    let ending = run_watched(&stage.plan, stage.dir.path(), 2, &stage.env(), || false);
    assert_eq!(ending.unwrap(), Ending::Exited(TIMEOUT_EXIT));
    assert!(started.elapsed() < SOON);
}
