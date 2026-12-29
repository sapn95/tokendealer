//! What one handed-over run has used.

use super::*;
use crate::clients::{RunKey, RunUsage};

/// The directory the run works in.
const RUN_DIR: &str = "/home/example-user/work/example";

impl Machine {
    /// Write a session of the v2 engine that was created `after` seconds
    /// after [`now`] in `cwd`, with this metering and these message lines.
    fn write_run(&self, id: &str, cwd: &str, after: i64, metering: &str, lines: &str) {
        let dir = self.sessions().join("cli");
        fs::create_dir_all(&dir).unwrap();
        let created = crate::time::format_rfc3339(now() + after);
        let state = format!(
            r#"{{"session_id":"{id}","cwd":"{cwd}","created_at":"{created}","session_state":{{"conversation_metadata":{{"user_turn_metadatas":[{metering}]}}}}}}"#
        );
        fs::write(dir.join(format!("{id}.json")), state).unwrap();
        fs::write(dir.join(format!("{id}.jsonl")), lines).unwrap();
    }

    /// What the run that began at [`now`] has used, when these sessions
    /// belong to others.
    fn run(&self, claimed: &[String]) -> Option<RunUsage> {
        let run = RunKey {
            session: "example-run",
            started: now(),
            cwd: Path::new(RUN_DIR),
            own: None,
            claimed,
        };
        Kiro.run_usage(&pot(), self.home.path(), &run)
    }
}

/// One turn that was metered at these credits and at something else.
fn turn(credits: &[f64]) -> String {
    let mut usage: Vec<String> = credits
        .iter()
        .map(|value| format!(r#"{{"value":{value},"unit":"credit"}}"#))
        .collect();
    usage.push(r#"{"value":99,"unit":"second"}"#.to_string());
    format!(r#"{{"metering_usage":[{}]}}"#, usage.join(","))
}

#[test]
fn a_finished_run_has_used_what_its_turn_was_metered_at() {
    let machine = Machine::new();
    machine.write_run("session-a", RUN_DIR, 1, &turn(&[0.5, 1.25, -3.0]), "");
    let expected = RunUsage {
        amount: Some(1.75),
        calls: 0,
        session: "session-a".to_string(),
    };
    assert_eq!(machine.run(&[]), Some(expected));
}

#[test]
fn a_run_under_way_shows_how_many_answers_it_has_had() {
    let machine = Machine::new();
    let long = "x".repeat(5_000);
    let lines = format!(
        "{}\n{}\n{}\n{}",
        r#"{"version":"v1","kind":"Prompt","data":{}}"#,
        format_args!(r#"{{"version":"v1","kind":"AssistantMessage","data":"{long}"}}"#),
        // Text that quotes a log line has its quotes escaped.
        r#"{"version":"v1","kind":"ToolResults","data":"\"kind\":\"AssistantMessage\""}"#,
        r#"{"version":"v1","kind":"AssistantMessage","data":{}}"#,
    );
    machine.write_run("session-a", RUN_DIR, 1, "", &lines);
    let usage = machine.run(&[]).unwrap();
    assert_eq!((usage.amount, usage.calls), (None, 2));
}

#[test]
fn a_session_of_another_directory_time_or_run_is_not_the_runs() {
    let machine = Machine::new();
    machine.write_run(
        "elsewhere",
        "/home/example-user/other",
        1,
        &turn(&[1.0]),
        "",
    );
    machine.write_run("before", RUN_DIR, -5, &turn(&[2.0]), "");
    machine.write_run("claimed", RUN_DIR, 1, &turn(&[3.0]), "");
    let claimed = ["claimed".to_string()];
    assert_eq!(machine.run(&claimed), None);
    machine.write_run("later", RUN_DIR, 9, &turn(&[5.0]), "");
    machine.write_run("own", RUN_DIR, 2, &turn(&[4.0]), "");
    assert_eq!(machine.run(&claimed).unwrap().session, "own");
}

#[test]
fn a_state_that_cannot_be_read_is_passed_over() {
    let machine = Machine::new();
    assert_eq!(machine.run(&[]), None);
    machine.write_run("session-a", RUN_DIR, 1, &turn(&[1.0]), "");
    fs::write(machine.sessions().join("cli/broken.json"), "{").unwrap();
    fs::remove_file(machine.sessions().join("cli/session-a.jsonl")).unwrap();
    assert_eq!(machine.run(&[]).unwrap().amount, Some(1.0));
}

#[test]
fn the_tally_says_from_when_on_runs_are_missing_and_what_today_used() {
    let machine = Machine::new();
    let today = usage_line(&crate::time::format_rfc3339(now() - 60), 2.5);
    let earlier = usage_line(&crate::time::format_rfc3339(now() - 86_400), 4.0);
    machine.write_log("example", SESSION, &format!("{earlier}{today}"));
    let tally = Kiro
        .tally(&pot(), &machine.ctx(now(), None))
        .unwrap()
        .unwrap();
    assert_eq!((tally.used, tally.today), (6.5, 2.5));
    assert_eq!(tally.limit, Some(POT_LIMIT));
    assert_eq!(tally.runs_missing_from, Some(tally.start));
}

#[test]
fn a_run_that_has_its_session_keeps_it_when_an_earlier_one_appears() {
    let machine = Machine::new();
    machine.write_run("own", RUN_DIR, 5, &turn(&[4.0]), "");
    machine.write_run("earlier", RUN_DIR, 1, &turn(&[1.0]), "");
    let run = RunKey {
        session: "example-run",
        started: now(),
        cwd: Path::new(RUN_DIR),
        own: Some("own"),
        claimed: &[],
    };
    let usage = Kiro.run_usage(&pot(), machine.home.path(), &run).unwrap();
    assert_eq!(usage.amount, Some(4.0));
}
