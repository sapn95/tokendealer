//! End to end: what a pot's budget lets through, with stand-in clients that
//! report usage the way the real ones do.

// Test code may fail loudly; that is what it is for.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
// The stand-ins are shell scripts.
#![cfg(unix)]

mod common;

use std::process::Child;
use std::time::Duration;

use common::{Bench, Ran, ends_within};

/// The task that is handed over.
const TASK: &str = "Summarise the README.";

/// Longer than any run of these tests takes on a busy machine.
const PATIENCE: Duration = Duration::from_secs(60);

/// A stand-in for Copilot. It takes its session from `--session-id`, writes
/// down when it starts and ends, and states `credits` in its event log. The
/// lines of `then` run before it ends.
fn copilot(bench: &Bench, credits: u32, then: &str) {
    let notes = bench.notes();
    let notes = notes.display();
    bench.stand_in(
        "copilot",
        &format!(
            r#"printf '%s\n' "$*" >> '{notes}/args'
while [ $# -gt 0 ]; do
  [ "$1" = --session-id ] && session=$2
  shift
done
echo start >> '{notes}/order'
dir="$HOME/.copilot/session-state/$session"
mkdir -p "$dir"
at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
echo '{{"type":"session.usage_checkpoint","data":{{"totalNanoAiu":{credits}000000000,"totalPremiumRequests":1}},"timestamp":"'$at'"}}' >> "$dir/events.jsonl"
{then}
echo end >> '{notes}/order'
echo 'Example answer'"#
        ),
    );
}

/// A machine with one Copilot pot of 1000 credits and these lines in its
/// budget. The day gets a fixed budget, because the one that follows from
/// the quota depends on the date the test runs on.
fn bench(budget: &str) -> Bench {
    let day = if budget.contains("max_per_day") {
        ""
    } else {
        "max_per_day = 900\n"
    };
    Bench::new(
        "",
        &format!(
            "[[pot]]\nid = \"copilot-work\"\nclient = \"copilot\"\nprofiles = [\"work\"]\n\
             limit = {{ amount = 1000 }}\n\
             require = [{{ file = \"~/.copilot/config.json\", contains = \"example-user\" }}]\n\
             [pot.budget]\n{day}{budget}"
        ),
    )
    .signed_in()
}

/// What the tests of this file add to a machine.
trait SignedIn {
    /// Sign the stand-in for Copilot in.
    fn signed_in(self) -> Self;
}

impl SignedIn for Bench {
    fn signed_in(self) -> Self {
        let config = self.dir(".copilot").join("config.json");
        std::fs::write(config, "example-user").unwrap();
        self
    }
}

/// Start `tokendealer run` with these arguments and leave it running.
fn start(bench: &Bench, args: &[&str]) -> Child {
    let mut all = vec!["run"];
    // A model is only taken for a pot that is named.
    if args.contains(&"--model") {
        all.extend(["--pot", "copilot-work"]);
    }
    all.extend(args);
    all.extend(["--", TASK]);
    bench.call(&all).dir(&bench.dir("work/example")).spawn()
}

/// `tokendealer run` with these arguments, from start to end.
fn run(bench: &Bench, args: &[&str]) -> Ran {
    ends_within(start(bench, args), PATIENCE)
}

/// Assert that a run was refused for this reason.
fn assert_refused(ran: &Ran, reason: &str) {
    assert_eq!((ran.code, ran.out.as_str()), (3, ""), "{ran:?}");
    assert!(ran.err.contains(reason), "{ran:?}");
}

/// The file `name` the stand-in left, or nothing.
fn noted(bench: &Bench, name: &str) -> String {
    std::fs::read_to_string(bench.notes().join(name)).unwrap_or_default()
}

#[test]
fn a_run_says_what_is_left_and_what_it_used_on_standard_error_only() {
    let bench = bench("max_per_run = 40");
    copilot(&bench, 5, "");
    let ran = run(&bench, &["--model", "example-a"]);
    assert_eq!((ran.code, ran.out.as_str()), (0, "Example answer\n"));
    assert_eq!(
        common::lines(&ran.err),
        [
            "budget: copilot-work has 1000 of 1000 credits left, 900 of 900 for today; a run on \
             example-a uses about 30 credits by the size of the model, and this one is ended at 40",
            "budget: the run on copilot-work used 5 credits",
        ]
    );
    let args = noted(&bench, "args");
    assert!(args.contains("--max-ai-credits 40"), "{args}");
    // The second run knows what the first one used.
    let ran = run(&bench, &["--model", "example-a"]);
    let expected = "has 995 of 1000 credits left, 895 of 900 for today; a run on example-a uses \
                    about 5 credits by the last run on it";
    assert!(ran.err.contains(expected), "{ran:?}");
}

#[test]
fn a_dry_run_says_the_same_and_starts_nothing() {
    let bench = bench("max_per_run = 40");
    copilot(&bench, 5, "");
    let ran = run(&bench, &["--dry-run"]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert!(
        ran.err.starts_with("budget: copilot-work has 1000"),
        "{ran:?}"
    );
    assert_eq!(noted(&bench, "order"), "");
}

#[test]
fn a_run_that_goes_over_its_limit_is_ended() {
    let bench = bench("max_per_run = 40");
    copilot(&bench, 41, "exec sleep 50");
    let ran = run(&bench, &[]);
    assert_refused(&ran, "used more than the 40 credits it may");
    assert!(ran.err.contains("used 41 credits"), "{ran:?}");
    assert_eq!(noted(&bench, "order"), "start\n");
}

#[test]
fn a_run_above_the_limit_per_run_is_refused() {
    let bench = bench("max_per_run = 20");
    copilot(&bench, 5, "");
    let ran = run(&bench, &["--model", "example-a"]);
    assert_refused(&ran, "one run may use 20");
    assert_eq!(noted(&bench, "order"), "");
}

#[test]
fn the_hour_the_day_and_the_month_refuse_a_run_they_have_no_room_for() {
    let cases = [
        ("max_per_hour = 34", 5, "for sixty minutes are left"),
        ("max_per_day = 34", 5, "for today are left"),
        ("max_per_run = 990", 980, "for the period are left"),
    ];
    for (budget, used, reason) in cases {
        let bench = bench(budget);
        copilot(&bench, used, "");
        let first = run(&bench, &["--model", "example-a"]);
        assert_eq!(first.code, 0, "{first:?}");
        // Another model, so that the size decides again: about 30.
        let ran = run(&bench, &["--model", "example-b"]);
        assert_refused(&ran, reason);
        assert_eq!(noted(&bench, "order"), "start\nend\n");
    }
}

#[test]
fn an_expensive_model_needs_the_flag_and_has_an_allowance_of_its_own() {
    let bench =
        bench("max_per_run = 200\ndefault_model = \"example-small\"\nmax_expensive_per_day = 160");
    copilot(&bench, 100, "");
    let opus = ["--model", "example-opus-1"];
    let ran = run(&bench, &opus);
    assert_refused(&ran, "add --allow-expensive");
    assert!(ran.err.contains("--model example-small"), "{ran:?}");
    let allowed = ["--model", "example-opus-1", "--allow-expensive"];
    assert_eq!(run(&bench, &allowed).code, 0);
    let ran = run(&bench, &allowed);
    assert_refused(&ran, "60 of the 160 for expensive models today");
    // The default model is not held by that allowance.
    let ran = run(&bench, &[]);
    assert_eq!(ran.code, 0, "{ran:?}");
    let args = noted(&bench, "args");
    let last = args.lines().last().unwrap();
    assert!(last.contains("--model example-small"), "{last}");
}

#[test]
fn a_model_outside_the_list_is_refused() {
    let bench = bench("models = [\"example-*\"]");
    copilot(&bench, 5, "");
    let ran = run(&bench, &["--model", "other"]);
    assert_refused(&ran, "does not allow the model other");
}

#[test]
fn runs_that_start_together_go_one_after_the_other() {
    let bench = bench("");
    copilot(&bench, 5, "sleep 1");
    let runs: Vec<Child> = (0..3).map(|_| start(&bench, &[])).collect();
    for child in runs {
        assert_eq!(ends_within(child, PATIENCE).code, 0);
    }
    assert_eq!(noted(&bench, "order"), "start\nend\n".repeat(3));
}

#[test]
fn a_batch_waits_for_the_real_cost_of_its_first_run() {
    // Room for all by the estimate of 30, and for one by the real cost.
    let bench = bench("max_parallel = 4\nmax_per_run = 90\nmax_per_hour = 150");
    copilot(&bench, 80, "sleep 2");
    let runs: Vec<Child> = (0..4).map(|_| start(&bench, &[])).collect();
    let ran: Vec<Ran> = runs
        .into_iter()
        .map(|child| ends_within(child, PATIENCE))
        .collect();
    let codes = |code: i32| ran.iter().filter(|ran| ran.code == code).count();
    assert_eq!((codes(0), codes(3)), (1, 3), "{ran:?}");
    let waited = ran.iter().filter(|ran| ran.err.contains("waiting on"));
    assert_eq!(waited.count(), 3, "{ran:?}");
    assert_eq!(noted(&bench, "order"), "start\nend\n");
}

#[test]
fn a_run_that_is_killed_leaves_no_place_taken() {
    let bench = bench("");
    copilot(&bench, 5, "sleep 3");
    let mut child = start(&bench, &[]);
    while noted(&bench, "order").is_empty() {
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(run(&bench, &[]).code, 0);
}

#[test]
fn a_client_that_cannot_start_a_session_costs_nothing() {
    let bench = bench("max_per_day = 35");
    bench.stand_in("copilot", "echo 'not signed in' >&2; exit 1");
    for _ in 0..3 {
        let ran = run(&bench, &[]);
        assert_eq!(ran.code, 1, "{ran:?}");
        assert!(
            ran.err.contains("failed before it used anything"),
            "{ran:?}"
        );
    }
}

#[test]
fn a_kiro_run_is_measured_by_its_session_and_ended_by_its_answers() {
    let bench = Bench::new(
        "",
        "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n\
         limit = { amount = 1000 }\n[pot.budget]\nmax_per_run = 12\nmax_per_day = 900",
    );
    // Half a credit for each answer: 30 of them are 15 credits.
    let session = |answers: u32, metering: &str, then: &str| {
        format!(
            r#"dir="$HOME/.kiro/sessions/cli"
mkdir -p "$dir"
sleep 1
at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
i=0
while [ $i -lt {answers} ]; do
  echo '{{"version":"v1","kind":"AssistantMessage","data":{{}}}}' >> "$dir/run-$$.jsonl"
  i=$((i + 1))
done
echo '{{"session_id":"run-'$$'","cwd":"'"$(pwd -P)"'","created_at":"'$at'","session_state":{{"conversation_metadata":{{"user_turn_metadatas":[{metering}]}}}}}}' > "$dir/run-$$.json"
{then}"#
        )
    };
    let metered = r#"{"metering_usage":[{"value":2.5,"unit":"credit"}]}"#;
    bench.stand_in("kiro-cli", &session(3, metered, "exit 0"));
    let ran = run(&bench, &[]);
    assert_eq!(ran.code, 0, "{ran:?}");
    assert!(
        ran.err.contains("the run on kiro-work used 2.5 credits"),
        "{ran:?}"
    );
    bench.stand_in("kiro-cli", &session(30, "", "exec sleep 50"));
    let ran = run(&bench, &[]);
    assert_refused(&ran, "used more than the 12 credits it may");
    assert!(ran.err.contains("used about 15 credits"), "{ran:?}");
}

#[test]
fn status_shows_the_spending_and_warns_at_half_of_the_month() {
    let bench = bench("max_per_run = 900");
    copilot(&bench, 510, "");
    assert_eq!(run(&bench, &[]).code, 0);
    let args = ["status", "--profile", "work"];
    let table = bench.call(&args).run().out;
    assert!(
        table.contains("WARNING: over 50% of the period used"),
        "{table}"
    );
    assert!(table.contains("today 510 of 900 credits"), "{table}");
    assert!(table.contains("510 in the last hour"), "{table}");
    let json = bench.call(&["status", "--profile", "work", "--json"]).run();
    let spend = &json.json()["pots"][0]["spend"];
    assert_eq!(spend["today"], 510.0);
    assert_eq!(spend["warning"], 50);
}

#[test]
fn nothing_of_the_task_is_kept_with_the_spending() {
    let bench = bench("");
    copilot(&bench, 5, "");
    assert_eq!(run(&bench, &[]).code, 0);
    assert!(bench.state_files_with("Summarise").is_empty());
    assert!(!bench.state_files_with("estimate").is_empty());
}

#[test]
fn kiro_runs_that_are_under_way_together_are_each_counted() {
    let bench = Bench::new(
        "",
        "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\n\
         limit = { amount = 1000 }\n[pot.budget]\nmax_per_day = 900",
    );
    let body = |then: &str| {
        format!(
            r#"dir="$HOME/.kiro/sessions/cli"
mkdir -p "$dir"
sleep 1
at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
echo '{{"session_id":"run-'$$'","cwd":"'"$(pwd -P)"'","created_at":"'$at'","session_state":{{"conversation_metadata":{{"user_turn_metadatas":[{{"metering_usage":[{{"value":2.5,"unit":"credit"}}]}}]}}}}}}' > "$dir/run-$$.json"
{then}"#
        )
    };
    // The probe, so that the next ones may run side by side.
    bench.stand_in("kiro-cli", &body(""));
    assert_eq!(run(&bench, &[]).code, 0);
    bench.stand_in("kiro-cli", &body("sleep 3"));
    let runs: Vec<Child> = (0..3).map(|_| start(&bench, &[])).collect();
    for child in runs {
        let ran = ends_within(child, PATIENCE);
        assert!(ran.err.contains("used 2.5 credits"), "{ran:?}");
        assert!(!ran.err.contains("waiting on"), "{ran:?}");
    }
    let ledger = std::fs::read_to_string(bench.state().join("spend/kiro-work.json")).unwrap();
    let ledger: serde_json::Value = serde_json::from_str(&ledger).unwrap();
    let runs = ledger["runs"].as_array().unwrap();
    let sessions: std::collections::BTreeSet<&str> = runs
        .iter()
        .filter_map(|run| run["session"].as_str())
        .collect();
    assert_eq!((runs.len(), sessions.len()), (4, 4));
}
