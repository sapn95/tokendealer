//! The status line, what it holds and the reading that follows from it.

use super::*;

// parse_statusline

#[test]
fn the_five_hour_member_becomes_the_window_5h() {
    let expected = Window {
        name: "5h".to_string(),
        used: 34.5 / 100.0,
        resets_at: Some(1_795_830_000),
        length_secs: Some(18_000),
        detail: None,
    };
    assert_eq!(parsed(usual_limits()).windows.first(), Some(&expected));
}

#[test]
fn the_seven_day_member_becomes_the_window_7d() {
    let expected = Window {
        name: "7d".to_string(),
        used: 61.0 / 100.0,
        resets_at: Some(1_796_200_000),
        length_secs: Some(604_800),
        detail: None,
    };
    assert_eq!(parsed(usual_limits()).windows.get(1), Some(&expected));
}

#[test]
fn the_windows_come_as_5h_then_7d_whatever_order_the_client_wrote() {
    let limits = json!({
        "seven_day": {"used_percentage": 61},
        "five_hour": {"used_percentage": 34.5},
    });
    assert_eq!(window_names(&parsed(limits)), ["5h", "7d"]);
}

#[test]
fn any_other_member_with_a_share_is_an_extra_and_not_a_window() {
    let input = parsed(usual_limits());
    assert_eq!(window_names(&input), ["5h", "7d"]);
    assert_eq!(input.extras, [("seven_day_opus".to_string(), 10.0 / 100.0)]);
}

#[test]
fn extras_are_sorted_by_name() {
    let limits = json!({
        "seven_day_sonnet": {"used_percentage": 25},
        "seven_day_opus": {"used_percentage": 100},
        "example_window": {"used_percentage": 5},
    });
    let names: Vec<String> = parsed(limits).extras.into_iter().map(|e| e.0).collect();
    assert_eq!(
        names,
        ["example_window", "seven_day_opus", "seven_day_sonnet"]
    );
}

#[test]
fn the_session_id_of_the_status_line_is_kept() {
    let input = parsed(usual_limits());
    assert_eq!(input.session_id.as_deref(), Some(SESSION));
}

#[test]
fn the_session_directory_is_the_one_of_the_workspace_rather_than_cwd() {
    let mut status = status_json(usual_limits());
    status["workspace"]["current_dir"] = Value::from("/home/example-user/src/example/docs");
    let input = parse_statusline(&status.to_string());
    let expected = PathBuf::from("/home/example-user/src/example/docs");
    assert_eq!(input.cwd, Some(expected));
}

#[test]
fn without_a_workspace_directory_cwd_is_the_session_directory() {
    let mut status = status_json(usual_limits());
    status["workspace"] = json!({"project_dir": "/home/example-user/src"});
    let input = parse_statusline(&status.to_string());
    assert_eq!(input.cwd, Some(PathBuf::from(PROJECT)));
}

#[test]
fn a_status_line_without_rate_limits_has_neither_window_nor_extra() {
    let mut status = status_json(Value::Null);
    status.as_object_mut().unwrap().shift_remove("rate_limits");
    let expected = StatusInput {
        session_id: Some(SESSION.to_string()),
        cwd: Some(PathBuf::from(PROJECT)),
        ..empty_input()
    };
    assert_eq!(parse_statusline(&status.to_string()), expected);
}

#[test]
fn rate_limits_of_another_shape_give_neither_window_nor_extra() {
    let shapes = [json!(null), json!([]), json!("five_hour"), json!(34.5)];
    for shape in shapes {
        let input = parsed(shape.clone());
        assert_eq!((input.windows.len(), input.extras.len()), (0, 0), "{shape}");
    }
}

#[test]
fn a_member_that_is_null_is_skipped() {
    let limits = json!({
        "five_hour": null,
        "seven_day": {"used_percentage": 61},
        "seven_day_opus": null,
    });
    let input = parsed(limits);
    assert_eq!(window_names(&input), ["7d"]);
    assert_eq!(input.extras, []);
}

#[test]
fn a_member_without_a_numeric_percentage_is_skipped() {
    let limits = json!({
        "five_hour": {"used_percentage": "34.5"},
        "seven_day": {"resets_at": 1_796_200_000},
        "seven_day_opus": {"used_percentage": true},
        "seven_day_sonnet": 25,
    });
    let input = parsed(limits);
    assert_eq!((input.windows.len(), input.extras.len()), (0, 0));
}

#[test]
fn a_reset_time_that_is_not_a_number_is_left_out_and_the_window_stays() {
    let limits = json!({
        "five_hour": {"used_percentage": 34.5, "resets_at": "2026-11-28T12:00:00Z"},
        "seven_day": {"used_percentage": 61},
    });
    let resets: Vec<Option<Unix>> = parsed(limits).windows.iter().map(|w| w.resets_at).collect();
    assert_eq!(resets, [None, None]);
}

#[test]
fn a_reset_time_with_a_fraction_is_cut_to_its_second() {
    let limits = json!({"five_hour": {"used_percentage": 34.5, "resets_at": 1_795_830_000.75}});
    let window = parsed(limits).windows.remove(0);
    assert_eq!(window.resets_at, Some(1_795_830_000));
}

#[test]
fn a_reset_time_no_clock_can_hold_is_left_out() {
    let limits = json!({"five_hour": {"used_percentage": 34.5, "resets_at": 1e30}});
    let window = parsed(limits).windows.remove(0);
    assert_eq!(window.resets_at, None);
}

#[test]
fn text_that_is_not_a_json_object_gives_an_input_with_nothing_in_it() {
    for payload in ["", "not json", "[]", "42", "null", "\"five_hour\"", "{"] {
        assert_eq!(parse_statusline(payload), empty_input(), "{payload}");
    }
}

#[test]
fn a_session_id_and_a_directory_of_the_wrong_type_count_as_absent() {
    let status = json!({
        "session_id": 7,
        "cwd": {"dir": PROJECT},
        "workspace": "/home/example-user",
    });
    assert_eq!(parse_statusline(&status.to_string()), empty_input());
}

#[test]
fn a_session_id_and_a_directory_that_are_empty_count_as_absent() {
    let status = json!({"session_id": "", "cwd": "", "workspace": {"current_dir": ""}});
    assert_eq!(parse_statusline(&status.to_string()), empty_input());
}

#[test]
fn an_empty_workspace_directory_gives_way_to_cwd() {
    let mut status = status_json(usual_limits());
    status["workspace"]["current_dir"] = Value::from("");
    let input = parse_statusline(&status.to_string());
    assert_eq!(input.cwd, Some(PathBuf::from(PROJECT)));
}

#[test]
fn at_most_eight_extras_are_kept_the_first_by_name() {
    let mut limits = Map::new();
    // Written last name first, so that neither the order of the file nor
    // the cut can stand in for the sorting.
    for number in (0..12).rev() {
        limits.insert(
            format!("example_{number:02}"),
            json!({"used_percentage": 1}),
        );
    }
    let names: Vec<String> = parsed(Value::Object(limits))
        .extras
        .into_iter()
        .map(|extra| extra.0)
        .collect();
    let expected: Vec<String> = (0..8)
        .map(|number| format!("example_{number:02}"))
        .collect();
    assert_eq!(names, expected);
}

#[test]
fn an_extra_whose_name_is_too_long_to_show_is_skipped() {
    let (fits, too_long) = ("a".repeat(40), "b".repeat(41));
    let mut limits = Map::new();
    limits.insert(fits.clone(), json!({"used_percentage": 1}));
    limits.insert(too_long, json!({"used_percentage": 2}));
    assert_eq!(parsed(Value::Object(limits)).extras, [(fits, 1.0 / 100.0)]);
}

#[test]
fn an_extra_without_a_name_is_skipped() {
    let limits = json!({"": {"used_percentage": 50}});
    assert_eq!(parsed(limits).extras, []);
}

// reading

#[test]
fn a_reading_names_its_pot_its_time_and_the_status_line_as_its_source() {
    let reading = reading(&pot(""), &parsed(usual_limits()), NOW).unwrap();
    assert_eq!(
        (
            reading.pot.as_str(),
            reading.observed_at,
            reading.source.as_str()
        ),
        ("claude-work", NOW, "claude-statusline")
    );
}

#[test]
fn a_reading_from_the_status_line_is_not_an_estimate() {
    let reading = reading(&pot(""), &parsed(usual_limits()), NOW).unwrap();
    assert!(!reading.estimate);
}

#[test]
fn the_windows_of_a_reading_are_the_parsed_ones() {
    let input = parsed(usual_limits());
    let reading = reading(&pot(""), &input, NOW).unwrap();
    assert_eq!(reading.windows, input.windows);
}

#[test]
fn the_windows_of_a_reading_carry_no_detail() {
    let mut input = parsed(usual_limits());
    for window in &mut input.windows {
        window.detail = Some("34.5 of 100 percent".to_string());
    }
    let reading = reading(&pot(""), &input, NOW).unwrap();
    let details: Vec<Option<String>> = reading.windows.into_iter().map(|w| w.detail).collect();
    assert_eq!(details, [None, None]);
}

#[test]
fn a_reset_further_ahead_than_twice_its_window_is_left_out_of_a_reading() {
    // The same instant in milliseconds, as a client that changed its unit
    // would send it.
    let limits = json!({
        "five_hour": {"used_percentage": 12, "resets_at": 1_795_803_600_000_i64},
        "seven_day": {"used_percentage": 61, "resets_at": NOW + 14 * 86_400 + 1},
    });
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    let resets: Vec<Option<Unix>> = reading.windows.iter().map(|w| w.resets_at).collect();
    assert_eq!(resets, [None, None]);
    let used: Vec<f64> = reading.windows.iter().map(|w| w.used).collect();
    assert_eq!(used, [0.12, 0.61]);
}

#[test]
fn a_reset_within_twice_its_window_is_kept_in_a_reading() {
    let limits = json!({
        "five_hour": {"used_percentage": 12, "resets_at": NOW + 10 * 3_600},
        "seven_day": {"used_percentage": 61, "resets_at": NOW + 14 * 86_400},
    });
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    let resets: Vec<Option<Unix>> = reading.windows.iter().map(|w| w.resets_at).collect();
    assert_eq!(resets, [Some(NOW + 10 * 3_600), Some(NOW + 14 * 86_400)]);
}

#[test]
fn a_reading_with_a_reset_that_cannot_be_one_does_not_hold_the_window_for_good() {
    let wrong = json!({"five_hour": {"used_percentage": 12, "resets_at": 1_795_803_600_000_i64}});
    let stored = reading(&pot(""), &parsed(wrong), NOW).unwrap();
    let right = json!({"five_hour": {"used_percentage": 40, "resets_at": NOW + 3_600}});
    let next = reading(&pot(""), &parsed(right), NOW + 60).unwrap();
    let kept = next.clone().kept_against(Some(&stored));
    assert_eq!(kept, next);
    assert_eq!(kept.windows.first().map(|w| w.used), Some(0.4));
}

#[test]
fn a_window_without_a_length_keeps_whatever_reset_it_has() {
    let far = NOW + 1_000 * 86_400;
    let window = Window {
        name: "example".to_string(),
        used: 0.5,
        resets_at: Some(far),
        length_secs: None,
        detail: None,
    };
    let input = StatusInput {
        windows: vec![window],
        ..empty_input()
    };
    let reading = reading(&pot(""), &input, NOW).unwrap();
    assert_eq!(reading.windows.first().and_then(|w| w.resets_at), Some(far));
}

#[test]
fn there_is_no_reading_without_a_window() {
    let only_an_extra = json!({"seven_day_opus": {"used_percentage": 100}});
    let input = parsed(only_an_extra);
    assert_eq!(input.extras.len(), 1);
    assert_eq!(reading(&pot(""), &input, NOW), None);
}

#[test]
fn an_extra_is_said_in_the_note_of_the_reading() {
    let mut limits = usual_limits();
    limits["seven_day_opus"]["used_percentage"] = Value::from(100);
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    assert_eq!(reading.note.as_deref(), Some("seven_day_opus 100% used"));
}

#[test]
fn several_extras_are_joined_with_a_comma() {
    let mut limits = usual_limits();
    limits["seven_day_sonnet"] = json!({"used_percentage": 25});
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    assert_eq!(
        reading.note.as_deref(),
        Some("seven_day_opus 10% used, seven_day_sonnet 25% used")
    );
}

#[test]
fn a_reading_without_extras_has_no_note() {
    let limits = json!({"five_hour": {"used_percentage": 34.5}});
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    assert_eq!(reading.note, None);
}

#[test]
fn a_model_window_at_its_limit_does_not_make_the_pot_look_empty() {
    let mut limits = usual_limits();
    limits["seven_day_opus"]["used_percentage"] = Value::from(100);
    let reading = reading(&pot(""), &parsed(limits), NOW).unwrap();
    // The week is the emptiest of the two real windows.
    assert_eq!(reading.left(NOW), Some(1.0 - 61.0 / 100.0));
}
