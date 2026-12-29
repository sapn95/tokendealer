//! A guard at work on a machine with invented Copilot logs.

use std::path::Path;

use super::super::alive::Alive;
use super::super::guard::Guard;
use super::*;
use crate::clients;
use crate::dealer::World;
use crate::dealer::fixtures::{Machine, NOW};
use crate::error::Error;

/// The pot of the tests with these lines in its budget.
fn machine(budget: &str) -> Machine {
    Machine::new("", &format!("{COPILOT}[pot.budget]\n{budget}"))
}

/// Run `act` with the guard of the pot, whose client is the real adapter and
/// offers these models.
fn guarded<R>(machine: &Machine, models: &[&str], act: impl FnOnce(Guard) -> R) -> R {
    machine.with(|world| {
        let world = World {
            clients: clients::client,
            ..*world
        };
        let models = models.iter().map(|id| Model {
            id: id.to_string(),
            note: None,
        });
        let pot = world.config.pot("copilot-work").unwrap();
        act(Guard::new(&world, pot, "work", models.collect()).unwrap())
    })
}

/// The reason in a refusal.
fn reason<T>(result: crate::Result<T>) -> String {
    match result {
        Err(Error::Policy(why)) => why,
        Err(other) => panic!("expected a refusal, got {other:?}"),
        Ok(_) => panic!("expected a refusal"),
    }
}

/// The ledger of the pot as it is stored.
fn stored(machine: &Machine) -> Ledger {
    machine.with(|world| Ledger::load(world, "copilot-work").unwrap())
}

/// Store a ledger of these runs for the pot.
fn store(machine: &Machine, runs: impl IntoIterator<Item = Run>) {
    let key = ledger_key("copilot-work");
    machine.store.write(&key, &ledger(runs)).unwrap();
}

/// Move a run to the clock of the machine.
fn at_now(run: Run) -> Run {
    let moved = NOW - super::NOW;
    Run {
        started: run.started + moved,
        ended: run.ended.map(|ended| ended + moved),
        ..run
    }
}

/// Write the event log of the session `id`: `credits` used just now.
fn log(machine: &Machine, id: &str, credits: f64) {
    let dir = machine.dir(&format!(".copilot/session-state/{id}"));
    let nano = credits * 1e9;
    let at = time::format_rfc3339(NOW);
    let line = format!(
        r#"{{"type":"session.usage_checkpoint","data":{{"totalNanoAiu":{nano},"totalPremiumRequests":1}},"timestamp":"{at}"}}"#
    );
    std::fs::write(dir.join("events.jsonl"), format!("{line}\n")).unwrap();
}

/// Admit a run on `model` that waits for nothing, and collect what it says.
fn admit(machine: &Machine, model: Option<&str>) -> (crate::Result<String>, Vec<String>) {
    let mut said = Vec::new();
    let admitted = guarded(machine, &[], |guard| {
        let mut say = |line: &str| said.push(line.to_string());
        let ticket = guard.admit(model, Path::new("/"), 0, &mut say)?;
        // The arguments start with the session the run gets.
        Ok(ticket.args()[1].clone())
    });
    (admitted, said)
}

#[test]
fn a_model_that_is_not_allowed_is_refused_with_those_that_are() {
    let machine = machine("models = [\"example-*\"]");
    let why = guarded(&machine, &[], |guard| {
        assert!(guard.check_model(Some("example-a"), false).is_ok());
        assert!(guard.check_model(None, false).is_ok());
        reason(guard.check_model(Some("other"), true))
    });
    assert_eq!(
        why,
        "pot copilot-work: the pot does not allow the model other; budget.models has example-*"
    );
}

#[test]
fn an_expensive_model_has_to_be_asked_for_and_the_refusal_names_a_cheaper_one() {
    let machine = machine("");
    let models = ["example-opus-1", "example-sonnet-1", "example-haiku-1"];
    let why = guarded(&machine, &models, |guard| {
        assert!(guard.check_model(Some("example-opus-1"), true).is_ok());
        reason(guard.check_model(Some("example-opus-1"), false))
    });
    assert_eq!(
        why,
        "pot copilot-work: example-opus-1 counts as an expensive model. Cheaper: --pot \
         copilot-work --model example-haiku-1, about 9.9 credits. If it has to be this model, \
         add --allow-expensive"
    );
}

#[test]
fn the_cheaper_way_is_the_default_model_before_any_other() {
    let machine = machine("default_model = \"example-sonnet-1\"");
    let models = ["example-sonnet-1", "example-haiku-1"];
    let why = guarded(&machine, &models, |guard| {
        reason(guard.check_model(Some("example-opus-1"), false))
    });
    assert!(why.contains("--model example-sonnet-1, about 30"), "{why}");
}

#[test]
fn without_a_cheaper_model_another_pot_is_named_or_what_else_to_do() {
    let other = "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]";
    let machine = Machine::new("", &format!("{COPILOT}{other}"));
    let why = guarded(&machine, &[], |guard| {
        reason(guard.check_model(Some("example-opus-1"), false))
    });
    assert!(why.contains("--pot kiro-work"), "{why}");
    let alone = Machine::new("", COPILOT);
    let why = guarded(&alone, &[], |guard| {
        reason(guard.check_model(Some("example-opus-1"), false))
    });
    assert!(why.contains("Give the task a smaller model"), "{why}");
}

#[test]
fn a_pot_whose_arguments_pick_the_model_is_not_told_to_name_another() {
    let args = COPILOT.replace(
        "limit =",
        "args = [\"--model\", \"example-opus-1\"]\nlimit =",
    );
    let machine = Machine::new("", &args);
    let why = guarded(&machine, &["example-haiku-1"], |guard| {
        reason(guard.check_model(Some("example-opus-1"), false))
    });
    assert!(!why.contains("--model example-haiku-1"), "{why}");
}

#[test]
fn a_preview_says_what_is_left_and_what_the_run_would_use_and_stores_no_run() {
    let machine = machine("max_per_day = 80\nmax_per_run = 40");
    log(&machine, "example-session", 20.0);
    let said = guarded(&machine, &[], |guard| guard.preview(Some("example-a"))).unwrap();
    assert_eq!(
        said,
        "budget: copilot-work has 980 of 1000 credits left, 60 of 80 for today; a run on \
         example-a uses about 30 credits by the size of the model, and this one is ended at 40"
    );
    assert_eq!(stored(&machine), Ledger::default());
}

#[test]
fn a_run_beyond_the_day_is_refused_with_the_numbers_and_the_cheaper_way() {
    let machine =
        machine("max_per_day = 45\nmax_per_run = 40\ndefault_model = \"example-haiku-1\"");
    log(&machine, "example-session", 20.0);
    let models = ["example-haiku-1"];
    let why = guarded(&machine, &models, |guard| {
        reason(guard.preview(Some("example-a")))
    });
    assert_eq!(
        why,
        "pot copilot-work: a run on example-a does not fit the budget, counted in credits: it \
         would use about 30, and 25 of the 45 for today are left. Cheaper: --pot copilot-work \
         --model example-haiku-1, about 9.9 credits."
    );
    let (refused, said) = admit(&machine, None);
    assert!(reason(refused).starts_with("pot copilot-work: a run does not fit"));
    assert!(said.is_empty(), "{said:?}");
}

#[test]
fn an_admitted_run_stands_in_the_ledger_under_the_session_it_was_given() {
    let machine = machine("max_per_run = 40");
    let (session, said) = admit(&machine, Some("example-a"));
    let runs = stored(&machine).runs;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, session.unwrap());
    assert_eq!((runs[0].estimate, runs[0].cap), (30.0, 40.0));
    assert_eq!(said.len(), 1);
    // A version 4 UUID, which is what the client takes.
    let parts: Vec<usize> = runs[0].id.split('-').map(str::len).collect();
    assert_eq!(parts, [8, 4, 4, 4, 12]);
    assert_eq!(runs[0].id.as_bytes()[14], b'4');
    assert!(b"89ab".contains(&runs[0].id.as_bytes()[19]));
}

#[test]
fn a_run_that_finds_no_place_in_time_is_refused() {
    let machine = machine("");
    let running = at_now(active("run-1", "example-a"));
    store(&machine, [running]);
    let _alive = Alive::mark(machine.store.root(), "run-1").unwrap();
    let (refused, _) = admit(&machine, Some("example-a"));
    assert_eq!(
        reason(refused),
        "pot copilot-work: no place became free within 0 seconds: 1 of 1 runs at a time are \
         under way"
    );
    assert_eq!(stored(&machine).runs.len(), 1);
}

#[test]
fn a_run_whose_process_is_gone_frees_its_place_and_counts_with_no_less_than_expected() {
    for (logged, counts) in [(4.0, 10.0), (25.0, 25.0)] {
        let machine = machine("");
        store(&machine, [at_now(active("run-1", "example-a"))]);
        log(&machine, "run-1", logged);
        let (admitted, _) = admit(&machine, Some("example-a"));
        admitted.unwrap();
        let runs = stored(&machine).runs;
        assert!(!runs[0].is_active());
        assert_eq!(runs[0].counts(), counts);
    }
}

#[test]
fn a_ledger_that_cannot_be_read_stops_every_run() {
    let machine = machine("");
    let file = machine.store.root().join(ledger_key("copilot-work"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, "no ledger").unwrap();
    assert!(admit(&machine, None).0.is_err());
    assert!(guarded(&machine, &[], |guard| guard.preview(None)).is_err());
}

/// Admit a run, let its session have used `used` credits, and settle it with
/// this exit code. What is said about it, and the ledger after it.
fn settled_with(used: Option<f64>, code: Option<i32>) -> (String, Ledger) {
    let machine = machine("max_per_run = 40");
    let said = guarded(&machine, &[], |guard| {
        let ticket = guard
            .admit(Some("example-a"), Path::new("/"), 0, &mut |_| {})
            .unwrap();
        if let Some(used) = used {
            log(&machine, &ticket.args()[1], used);
        }
        assert_eq!(ticket.is_over(), used.is_some_and(|used| used > 40.0));
        ticket.settle(code)
    });
    (said, stored(&machine))
}

#[test]
fn a_run_that_ended_is_noted_with_what_the_client_counted() {
    let (said, runs) = settled_with(Some(12.5), Some(0));
    assert_eq!(said, "budget: the run on copilot-work used 12.5 credits");
    assert_eq!(runs.runs[0].used, Some(12.5));
    assert_eq!(runs.active().count(), 0);
}

#[test]
fn a_run_over_its_limit_is_noted_with_all_it_used() {
    let (_, runs) = settled_with(Some(44.0), None);
    assert_eq!(runs.runs[0].used, Some(44.0));
}

#[test]
fn a_run_nobody_could_measure_counts_with_its_estimate() {
    for (used, code) in [(None, Some(0)), (None, Some(124)), (Some(0.0), Some(0))] {
        let (said, runs) = settled_with(used, code);
        assert!(said.contains("counts as the estimate"), "{said}");
        assert_eq!((runs.runs[0].used, runs.runs[0].counts()), (None, 30.0));
        assert_eq!(runs.active().count(), 0);
    }
}

#[test]
fn a_client_that_failed_before_it_began_costs_nothing() {
    let (said, runs) = settled_with(None, Some(1));
    assert!(said.contains("failed before it used anything"), "{said}");
    assert_eq!(runs, Ledger::default());
}

/// The refusal of `model` on a pot with this budget that offers `models`.
fn refusal_of(budget: &str, models: &[&str], model: &str) -> String {
    guarded(&machine(budget), models, |guard| {
        reason(guard.check_model(Some(model), false))
    })
}

#[test]
fn only_a_model_that_is_allowed_cheap_and_fits_is_named_as_the_cheaper_way() {
    let none = "Give the task a smaller model";
    // Not allowed.
    let why = refusal_of(
        "models = [\"*opus*\"]",
        &["example-haiku-1"],
        "example-opus-1",
    );
    assert!(why.contains(none), "{why}");
    // Expensive by the budget, although it costs little.
    let why = refusal_of(
        "expensive = [\"*haiku*\", \"*opus*\"]",
        &["example-haiku-1"],
        "example-opus-1",
    );
    assert!(why.contains(none), "{why}");
    // Cheaper, and still more than one run may use.
    let why = refusal_of("max_per_run = 5", &["example-haiku-1"], "example-opus-1");
    assert!(why.contains(none), "{why}");
}

#[test]
fn a_run_on_an_expensive_model_is_noted_as_one() {
    let machine = machine(
        "expensive = [\"example-a\"]\nmax_per_run = 200\nmax_per_day = 900\nmax_expensive_per_day = 200",
    );
    for (model, expensive) in [("example-a", true), ("example-b", false)] {
        store(&machine, []);
        admit(&machine, Some(model)).0.unwrap();
        assert_eq!(stored(&machine).runs[0].expensive, expensive, "{model}");
    }
}

#[test]
fn a_client_that_failed_and_left_an_unreadable_session_counts_with_the_estimate() {
    let machine = machine("max_per_run = 40");
    let said = guarded(&machine, &[], |guard| {
        let ticket = guard
            .admit(Some("example-a"), Path::new("/"), 0, &mut |_| {})
            .unwrap();
        let session = &ticket.args()[1];
        machine.dir(&format!(".copilot/session-state/{session}/events.jsonl"));
        ticket.settle(Some(1))
    });
    assert!(said.contains("counts as the estimate"), "{said}");
    assert_eq!(stored(&machine).runs[0].counts(), 30.0);
}
