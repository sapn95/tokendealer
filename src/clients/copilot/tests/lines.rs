//! The lines of an event log that state usage.

use super::*;

#[test]
fn a_usage_checkpoint_states_credits_and_premium_requests() {
    let nano = 80_388_000;
    let line = checkpoint(THIS_MONTH, nano, 1);
    let expected = Totals {
        at: instant(THIS_MONTH),
        credits: nano as f64 / NANO_PER_CREDIT,
        requests: 1.0,
    };
    assert_eq!(totals_of_line(&line), Some(expected));
}

#[test]
fn a_shutdown_states_the_totals_of_its_accounting_snapshot() {
    let nano = 80_388_000;
    let line = shutdown(THIS_MONTH, nano, 2);
    let expected = Totals {
        at: instant(THIS_MONTH),
        credits: nano as f64 / NANO_PER_CREDIT,
        requests: 2.0,
    };
    assert_eq!(totals_of_line(&line), Some(expected));
}

#[test]
fn a_line_of_conversation_states_no_totals() {
    assert_eq!(totals_of_line(&user_message(THIS_MONTH)), None);
}

#[test]
fn totals_under_another_event_name_are_not_totals() {
    let line = checkpoint(THIS_MONTH, CREDIT, 1).replace("usage_checkpoint", "usage_report");
    assert_eq!(totals_of_line(&line), None);
}

#[test]
fn a_line_that_is_not_json_states_no_totals() {
    let line = checkpoint(THIS_MONTH, CREDIT, 1);
    let cut = &line[..line.len() - 1];
    assert_eq!(totals_of_line(cut), None);
}

#[test]
fn a_line_without_a_readable_timestamp_states_no_totals() {
    assert_eq!(totals_of_line(&checkpoint("yesterday", CREDIT, 1)), None);
    let without =
        r#"{"type":"session.usage_checkpoint","data":{"totalNanoAiu":1,"totalPremiumRequests":1}}"#;
    assert_eq!(totals_of_line(without), None);
}

#[test]
fn a_line_that_lacks_one_of_its_two_totals_states_none() {
    let line = checkpoint(THIS_MONTH, CREDIT, 1);
    assert!(totals_of_line(&line).is_some());
    let without = line.replace(r#","totalPremiumRequests":1"#, "");
    assert_eq!(totals_of_line(&without), None);
}

#[test]
fn a_negative_total_is_not_a_total() {
    let line = checkpoint(THIS_MONTH, CREDIT, 1);
    let negative = line.replace(
        r#""totalPremiumRequests":1"#,
        r#""totalPremiumRequests":-1"#,
    );
    assert_eq!(totals_of_line(&negative), None);
}

#[test]
fn a_usage_record_states_the_units_and_the_premium_requests_of_one_call() {
    let nano = 80_388_000;
    let expected = Call {
        at: instant(THIS_MONTH),
        nano: nano as f64,
        requests: 0.33,
    };
    let line = usage_record(THIS_MONTH, nano, 0.33, "user");
    assert_eq!(call_of_line(&line), Some(expected));
}

#[test]
fn a_call_the_assistant_made_on_its_own_has_its_units_and_no_premium_request() {
    let call = call_of_line(&agent_call(THIS_MONTH, CREDIT)).unwrap();
    assert_eq!((call.nano, call.requests), (CREDIT as f64, 0.0));
}

#[test]
fn a_record_states_no_totals_and_a_checkpoint_records_no_call() {
    assert_eq!(totals_of_line(&user_call(THIS_MONTH, CREDIT)), None);
    assert_eq!(call_of_line(&checkpoint(THIS_MONTH, CREDIT, 1)), None);
}

#[test]
fn a_record_without_its_units_is_no_call() {
    let line = user_call(THIS_MONTH, CREDIT);
    assert!(call_of_line(&line).is_some());
    let without = line.replace("totalNanoAiu", "totalTokens");
    assert_eq!(call_of_line(&without), None);
}

#[test]
fn a_record_of_the_user_without_its_cost_is_no_call() {
    let line = user_call(THIS_MONTH, CREDIT);
    let without = line.replace(r#""cost":1.0,"#, "");
    assert_ne!(without, line);
    assert_eq!(call_of_line(&without), None);
}

#[test]
fn a_record_with_a_negative_number_is_no_call() {
    let line = usage_record(THIS_MONTH, CREDIT, -1.0, "user");
    assert_eq!(call_of_line(&line), None);
}

#[test]
fn a_record_without_a_readable_timestamp_is_no_call() {
    assert_eq!(call_of_line(&user_call("yesterday", CREDIT)), None);
}

#[test]
fn the_scan_cache_of_a_pot_is_keyed_by_its_safe_name() {
    assert_eq!(scan_key("copilot-work"), "copilot/copilot-work.scan.json");
    assert_eq!(scan_key("../other"), "copilot/.._other.scan.json");
}

#[test]
fn a_line_of_another_event_is_no_call_whatever_it_holds() {
    let other = user_call(THIS_MONTH, CREDIT).replace("session.usage_record", "session.example");
    assert_eq!(call_of_line(&other), None);
}
