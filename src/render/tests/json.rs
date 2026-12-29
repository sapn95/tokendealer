//! The JSON status.

use super::*;

// status_json

#[test]
fn the_json_status_holds_the_profile_the_own_pot_and_every_pot_in_order() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let claude = metered("claude-work", ClientKind::ClaudeCode);
    let reset = NOW + DAY;
    let month = credits(2_500.0, 10_000.0, DAY);
    let ranked = [
        ready(&kiro, month.left(NOW), DAY, "would expire unused"),
        unknown(&claude, "billed per use"),
    ];
    let readings = by_pot([estimate(&kiro, vec![month.clone()])]);
    let expected = json!({
        "profile": {
            "name": "work",
            "because": "remote git.example.com/team/repo matches git.example.com/*",
        },
        "own_pot": "claude-work",
        "mismatch": false,
        "pots": [
            {
                "id": "kiro-work",
                "label": null,
                "client": "kiro",
                "state": "ready",
                "cost": "flat",
                "left": 0.75,
                "pressure": 1.5,
                "resets_at": reset,
                "reason": "would expire unused",
                "observed_at": NOW - 60,
                "estimate": true,
                "source": "kiro-sessions",
                "note": null,
                "windows": [{ "name": "month", "used": month.used, "resets_at": reset }],
                "spend": null,
            },
            {
                "id": "claude-work",
                "label": null,
                "client": "claude-code",
                "state": "unknown",
                "cost": "metered",
                "left": null,
                "pressure": null,
                "resets_at": null,
                "reason": "billed per use",
                "observed_at": null,
                "estimate": null,
                "source": null,
                "note": null,
                "windows": [],
                "spend": null,
            },
        ],
    });
    let value = status_json(
        Some(&work()),
        Some(&claude),
        false,
        &ranked,
        &readings,
        &no_spending(),
    );
    assert_eq!(value, expected);
}

#[test]
fn a_mismatch_is_stated_at_the_top_of_the_json_status() {
    let claude = private_pot("claude-private", ClientKind::ClaudeCode);
    let ranked = [unknown(&claude, "")];
    let value = status_json(
        Some(&work()),
        Some(&claude),
        true,
        &ranked,
        &none(),
        &no_spending(),
    );
    assert_eq!(value["mismatch"], Value::Bool(true));
}

#[test]
fn unknown_numbers_are_null_in_json() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let value = status_json(
        None,
        None,
        false,
        &[unknown(&copilot, "")],
        &none(),
        &no_spending(),
    );
    for key in ["left", "pressure", "resets_at"] {
        assert_eq!(value["pots"][0].get(key), Some(&Value::Null), "{key}");
    }
}

#[test]
fn a_pot_without_a_reading_has_null_for_what_a_reading_would_say() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let value = status_json(
        None,
        None,
        false,
        &[unknown(&copilot, "")],
        &none(),
        &no_spending(),
    );
    for key in ["observed_at", "estimate", "source", "note"] {
        assert_eq!(value["pots"][0].get(key), Some(&Value::Null), "{key}");
    }
}

#[test]
fn the_label_of_a_pot_is_part_of_the_json_status() {
    let labelled = Pot {
        label: Some("Kiro (Example team)".to_string()),
        ..pot("kiro-work", ClientKind::Kiro)
    };
    let value = status_json(
        None,
        None,
        false,
        &[unknown(&labelled, "")],
        &none(),
        &no_spending(),
    );
    assert_eq!(
        value["pots"][0].get("label"),
        Some(&json!("Kiro (Example team)"))
    );
}

#[test]
fn a_pot_without_a_label_has_null_for_it_in_json() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let value = status_json(
        None,
        None,
        false,
        &[unknown(&copilot, "")],
        &none(),
        &no_spending(),
    );
    assert_eq!(value["pots"][0].get("label"), Some(&Value::Null));
}

#[test]
fn a_pot_without_a_reading_has_an_empty_list_of_windows() {
    let copilot = pot("copilot-work", ClientKind::Copilot);
    let value = status_json(
        None,
        None,
        false,
        &[unknown(&copilot, "")],
        &none(),
        &no_spending(),
    );
    assert_eq!(value["pots"][0].get("windows"), Some(&json!([])));
}

#[test]
fn the_note_of_a_reading_is_part_of_the_json_status() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let noted = Reading {
        note: Some("199.4 credits used this month, limit unknown".to_string()),
        ..estimate(&kiro, Vec::new())
    };
    let ranked = [unknown(&kiro, "")];
    let value = status_json(None, None, false, &ranked, &by_pot([noted]), &no_spending());
    assert_eq!(
        value["pots"][0]["note"],
        "199.4 credits used this month, limit unknown"
    );
}

#[test]
fn every_window_of_a_reading_is_listed_with_name_use_and_reset() {
    let claude = pot("claude-work", ClientKind::ClaudeCode);
    let ranked = [ready(&claude, 0.39, 3 * DAY, "")];
    let windows = vec![
        window("5h", 0.34, 2 * HOUR, 5 * HOUR),
        Window {
            resets_at: None,
            ..window("7d", 0.61, 0, 7 * DAY)
        },
    ];
    let readings = by_pot([reading(&claude, windows)]);
    let value = status_json(None, None, false, &ranked, &readings, &no_spending());
    let expected = json!([
        { "name": "5h", "used": 0.34, "resets_at": NOW + 2 * HOUR },
        { "name": "7d", "used": 0.61, "resets_at": null },
    ]);
    assert_eq!(value["pots"][0]["windows"], expected);
}

#[test]
fn a_number_that_json_cannot_hold_is_null() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let entry = Ranked {
        pressure: Some(f64::NAN),
        ..ready(&kiro, 0.5, DAY, "")
    };
    let value = status_json(None, None, false, &[entry], &none(), &no_spending());
    assert_eq!(value["pots"][0]["pressure"], Value::Null);
}

#[test]
fn no_profile_and_no_own_pot_are_null_in_json() {
    let expected = json!({
        "profile": null,
        "own_pot": null,
        "mismatch": false,
        "pots": [],
    });
    assert_eq!(
        status_json(None, None, false, &[], &none(), &no_spending()),
        expected
    );
}

#[test]
fn the_keys_of_the_json_status_come_in_the_documented_order() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let ranked = [unknown(&kiro, "")];
    let readings = by_pot([estimate(&kiro, vec![window("month", 0.5, DAY, 30 * DAY)])]);
    let text = status_json(None, None, false, &ranked, &readings, &no_spending()).to_string();
    let expected = format!(
        concat!(
            r#"{{"profile":null,"own_pot":null,"mismatch":false,"pots":[{{"id":"kiro-work","#,
            r#""label":null,"#,
            r#""client":"kiro","state":"unknown","cost":"flat","left":null,"pressure":null,"#,
            r#""resets_at":null,"reason":"","observed_at":{observed},"estimate":true,"#,
            r#""source":"kiro-sessions","note":null,"#,
            r#""windows":[{{"name":"month","used":0.5,"resets_at":{reset}}}],"spend":null}}]}}"#,
        ),
        observed = NOW - 60,
        reset = NOW + DAY,
    );
    assert_eq!(text, expected);
}

#[test]
fn every_state_has_its_own_name_in_json() {
    let kiro = pot("kiro-work", ClientKind::Kiro);
    let states = [
        State::Ready,
        State::Unknown,
        State::Reserved,
        State::Exhausted,
    ];
    let ranked = states.map(|state| Ranked {
        state,
        ..unknown(&kiro, "")
    });
    let value = status_json(None, None, false, &ranked, &none(), &no_spending());
    let names: Vec<&Value> = (0..states.len())
        .map(|at| &value["pots"][at]["state"])
        .collect();
    assert_eq!(names, ["ready", "unknown", "reserved", "exhausted"]);
}
