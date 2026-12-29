//! What `status` says about the spending of a pot.

use super::*;

/// A pot that has used 520 of 1000 credits.
fn half() -> Spend {
    Spend {
        unit: Unit::Credits,
        today: 12.0,
        day_limit: Some(63.25),
        last_hour: 0.0,
        per_day: 40.0,
        running: 0,
        warning: None,
    }
}

#[test]
fn the_words_leave_out_what_says_nothing() {
    let quiet = Spend {
        day_limit: None,
        ..half()
    };
    assert_eq!(quiet.in_words(), "today 12 credits; 40 a day so far");
}

#[test]
fn the_words_put_the_warning_first() {
    let busy = Spend {
        last_hour: 5.0,
        running: 1,
        warning: Some(50),
        ..half()
    };
    assert_eq!(
        busy.in_words(),
        "WARNING: over 50% of the period used; today 12 of 63.2 credits; 40 a day so far; 5 in \
         the last hour; 1 run under way"
    );
    let two = Spend {
        unit: Unit::Requests,
        running: 2,
        ..half()
    };
    let words = two.in_words();
    assert!(words.contains("requests"), "{words}");
    assert!(words.ends_with("2 runs under way"), "{words}");
}

/// What a machine whose one Copilot session used `credits` spends.
fn spent(credits: Option<f64>) -> Option<Spend> {
    use crate::dealer::World;
    use crate::dealer::fixtures::{Machine, NOW};
    let machine = Machine::new("", COPILOT);
    if let Some(credits) = credits {
        let dir = machine.dir(".copilot/session-state/example");
        let line = format!(
            r#"{{"type":"session.usage_checkpoint","data":{{"totalNanoAiu":{},"totalPremiumRequests":1}},"timestamp":"{}"}}"#,
            credits * 1e9,
            time::format_rfc3339(NOW)
        );
        std::fs::write(dir.join("events.jsonl"), format!("{line}\n")).unwrap();
    }
    machine.with(|world| {
        let world = World {
            clients: crate::clients::client,
            ..*world
        };
        spend(&world, world.config.pot("copilot-work").unwrap())
    })
}

#[test]
fn a_warning_comes_at_half_and_at_four_fifths_of_the_quota() {
    let warning = |credits| spent(Some(credits)).unwrap().warning;
    assert_eq!(warning(499.0), None);
    assert_eq!(warning(500.0), Some(50));
    assert_eq!(warning(799.0), Some(50));
    assert_eq!(warning(800.0), Some(80));
}

#[test]
fn what_was_used_today_and_a_day_on_average_is_counted() {
    let spend = spent(Some(100.0)).unwrap();
    assert_eq!((spend.today, spend.running), (100.0, 0));
    assert!(spend.per_day > 0.0 && spend.per_day <= 100.0);
    assert!(spend.day_limit.is_some());
}

#[test]
fn a_pot_nothing_is_known_of_spends_nothing_that_could_be_shown() {
    assert_eq!(spent(None), None);
}

#[test]
fn a_run_whose_process_is_gone_is_not_shown_as_under_way() {
    use crate::dealer::World;
    use crate::dealer::fixtures::Machine;
    let machine = Machine::new("", COPILOT);
    let runs = ledger([active("run-1", "example-a"), active("run-2", "example-a")]);
    machine
        .store
        .write(&ledger_key("copilot-work"), &runs)
        .unwrap();
    let _alive = super::super::alive::Alive::mark(machine.store.root(), "run-1").unwrap();
    let running = machine.with(|world| {
        let world = World {
            clients: crate::clients::client,
            ..*world
        };
        spend(&world, world.config.pot("copilot-work").unwrap()).map(|spend| spend.running)
    });
    assert_eq!(running, Some(1));
}
