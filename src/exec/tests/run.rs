//! The time limit of a task and the refusal to run one.

use super::*;

#[test]
fn a_task_runs_for_the_configured_time_when_none_is_asked_for() {
    assert_eq!(time_limit(None, 900), 900);
}

#[test]
fn a_task_may_ask_for_less_time_than_is_configured() {
    assert_eq!(time_limit(Some(60), 900), 60);
}

#[test]
fn a_task_never_runs_longer_than_is_configured() {
    assert_eq!(time_limit(Some(5_000), 900), 900);
}

#[test]
fn a_task_that_is_refused_is_not_run() {
    let mut machine = machine();
    machine.set(DEPTH_ENV, "1");
    let repo = machine.dir("work/repo");
    let result = machine.with(|world| run(world, &request(&repo), &mut |_| {}));
    assert!(matches!(result, Err(Error::Policy(_))));
}
