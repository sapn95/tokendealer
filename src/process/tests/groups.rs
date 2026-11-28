use super::*;

#[test]
fn a_brief_capture_returns_what_the_program_printed() {
    let stage = Stage::new("printf 'Example line'");
    let printed = stage.capture_briefly(ROOMY.time);
    assert_eq!(printed.unwrap(), "Example line");
}

#[test]
fn a_brief_capture_ends_a_program_that_takes_longer_than_its_part_of_a_second() {
    // The script ignores the request to end, so only the kill after the
    // brief grace can end it. Two seconds leave a busy machine time to
    // write the process id before the limit; the bound below still tells
    // a brief grace from the five seconds a task gets.
    let stage = Stage::new("trap '' TERM\necho $$ > pid\nexec sleep 20");
    let limit = Duration::from_secs(2);
    let started = Instant::now();
    let result = stage.capture_briefly(limit);
    let took = started.elapsed();
    assert_eq!(client_error(result), "example-tool ran out of time");
    assert!(took >= limit);
    assert!(
        took < limit + Duration::from_secs(KILL_GRACE_SECS),
        "{took:?}"
    );
    assert!(!shell_kill("-0", stage.pid("pid")));
}

/// Whether the process `pid` is still running. One that has ended and is
/// not yet reaped is a zombie: `kill -0` still finds it, but nothing of it
/// runs, and no signal removes it. An orphan stays one for as long as its
/// new parent does not reap it, as in a container whose first process does
/// not. Where `ps` is missing, a zombie counts as running.
fn running(pid: u32) -> bool {
    if !shell_kill("-0", pid) {
        return false;
    }
    let ps = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output();
    let zombie = ps.is_ok_and(|ps| String::from_utf8_lossy(&ps.stdout).trim().starts_with('Z'));
    !zombie
}

/// Wait until no process `pid` is running, and say whether that happened
/// within [`SOON`]. A process that was killed is gone only once its
/// parent has reaped it, which for an orphan takes a moment; one that
/// nobody reaps counts as gone from the moment it ended.
fn gone_soon(pid: u32) -> bool {
    let waiting = Instant::now();
    while running(pid) {
        if waiting.elapsed() > SOON {
            return false;
        }
        thread::sleep(POLL);
    }
    true
}

#[test]
fn an_ended_process_that_nobody_has_reaped_is_gone() {
    if group_of(std::process::id()).is_none() {
        eprintln!("skipped: /bin/ps is not on this machine");
        return;
    }
    let mut child = Command::new("/bin/sleep").arg("20").spawn().unwrap();
    assert!(running(child.id()));
    child.kill().unwrap();
    // Not waited for: the child stays a zombie until `wait` below, which
    // `kill -0` still finds.
    assert!(gone_soon(child.id()));
    child.wait().unwrap();
}

/// A script that starts a sleep of its own in the background, notes its
/// process id in `holder`, and then waits for twenty seconds. With
/// `ignore` both ignore the request to end.
fn with_a_background_sleep(ignore: bool) -> Stage {
    let trap = if ignore { "trap '' TERM\n" } else { "" };
    Stage::new(&format!(
        "{trap}sleep 20 &\necho $! > holder\necho ready > ready\nexec sleep 20"
    ))
}

/// Capture `stage` in a group of its own until it runs out of a time
/// long enough for it to write `ready`, assert that it did, and return
/// the id of the sleep it started in the background.
fn captured_until_out_of_time(stage: &Stage, grace: Duration) -> u32 {
    let limits = Limits {
        time: Duration::from_secs(3),
        grace,
    };
    let message = client_error(stage.capture_in_group(limits));
    assert_eq!(message, "example-tool ran out of time");
    assert_eq!(stage.note("ready"), Some("ready".to_string()));
    stage.pid("holder")
}

#[test]
fn a_capture_in_a_group_that_runs_out_of_time_ends_what_the_program_started() {
    if !can_ask_to_end() {
        return;
    }
    let stage = with_a_background_sleep(false);
    let holder = captured_until_out_of_time(&stage, ROOMY.grace);
    let gone = gone_soon(holder);
    // The sleep is this test's own, and is not left to run out.
    shell_kill("-KILL", holder);
    assert!(gone, "the background sleep outlived the capture");
}

#[test]
fn a_capture_in_a_group_that_runs_out_of_time_kills_what_ignores_the_request_to_end() {
    if !can_ask_to_end() {
        return;
    }
    let stage = with_a_background_sleep(true);
    let holder = captured_until_out_of_time(&stage, Duration::from_millis(300));
    let gone = gone_soon(holder);
    shell_kill("-KILL", holder);
    assert!(gone, "the background sleep outlived the capture");
}

#[test]
fn a_capture_in_a_group_kills_what_holds_its_output_open() {
    if !can_ask_to_end() {
        return;
    }
    let stage = Stage::new("sleep 20 &\necho $! > holder\necho Example-output");
    let limits = Limits {
        time: ROOMY.time,
        grace: Duration::from_millis(300),
    };
    let result = stage.capture_in_group(limits);
    let holder = stage.pid("holder");
    let gone = gone_soon(holder);
    shell_kill("-KILL", holder);
    assert_eq!(
        client_error(result),
        "example-tool left its output open or unreadable"
    );
    assert!(gone, "the sleep that held the output outlived the capture");
}

/// The process group of the process `pid`, as `ps` reports it; `None`
/// on a machine without `/bin/ps`.
fn group_of(pid: u32) -> Option<String> {
    let ps = Command::new("/bin/ps")
        .args(["-o", "pgid=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&ps.stdout).trim().to_string())
}

/// The process group the script noted with [`NOTE_GROUP`]. `ps` pads the
/// number with blanks on the left, which are not part of it.
fn noted_group(stage: &Stage) -> Option<String> {
    stage.note("pgid").map(|group| group.trim().to_string())
}

/// A script that notes its process group in the file `pgid`.
const NOTE_GROUP: &str = "/bin/ps -o pgid= -p $$ > pgid";

#[test]
fn a_task_stays_in_the_process_group_of_its_caller() {
    let Some(ours) = group_of(std::process::id()) else {
        eprintln!("skipped: /bin/ps is not on this machine");
        return;
    };
    let stage = Stage::new(NOTE_GROUP);
    assert_eq!(stage.run(ROOMY).unwrap(), 0);
    assert_eq!(noted_group(&stage), Some(ours));
}

#[test]
fn a_capture_stays_in_the_process_group_of_its_caller() {
    let Some(ours) = group_of(std::process::id()) else {
        eprintln!("skipped: /bin/ps is not on this machine");
        return;
    };
    let stage = Stage::new(NOTE_GROUP);
    stage.capture(ROOMY).unwrap();
    assert_eq!(noted_group(&stage), Some(ours));
}

#[test]
fn a_brief_capture_leads_a_process_group_of_its_own() {
    if group_of(std::process::id()).is_none() {
        eprintln!("skipped: /bin/ps is not on this machine");
        return;
    }
    let stage = Stage::new(&format!("echo $$ > pid\n{NOTE_GROUP}"));
    stage.capture_briefly(ROOMY.time).unwrap();
    assert_eq!(noted_group(&stage), Some(stage.pid("pid").to_string()));
}
