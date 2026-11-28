//! What /usage says and how it is kept, and the state keys.

use super::*;

#[test]
fn the_usage_output_gives_count_limit_and_reset() {
    let read = parse_usage(USAGE_OUTPUT, now()).unwrap();
    assert_eq!((read.used, read.limit), (199.37, 10_000.0));
    assert_eq!(read.resets_at, time::parse_date("2026-12-01").unwrap());
}

#[test]
fn a_calibration_is_observed_at_the_time_it_was_parsed() {
    assert_eq!(parse_usage(USAGE_OUTPUT, now()).unwrap().observed_at, now());
}

#[test]
fn a_number_with_thousands_separators_is_read_whole() {
    let output = USAGE_OUTPUT.replace("199.37 of 10000", "1,199.37 of 10,000");
    let read = parse_usage(&output, now()).unwrap();
    assert_eq!((read.used, read.limit), (1199.37, 10_000.0));
}

#[test]
fn a_count_without_decimals_is_read() {
    let output = USAGE_OUTPUT.replace("199.37 of", "199 of");
    assert_eq!(parse_usage(&output, now()).unwrap().used, 199.0);
}

#[test]
fn output_without_the_credits_line_is_no_usage() {
    let output = USAGE_OUTPUT.replace("Credits (", "Requests (");
    assert_eq!(parse_usage(&output, now()), None);
}

#[test]
fn output_without_a_reset_date_is_no_usage() {
    let output = USAGE_OUTPUT.replace("resets on 2026-12-01", "resets soon");
    assert_eq!(parse_usage(&output, now()), None);
}

#[test]
fn a_reset_date_that_does_not_exist_is_no_usage() {
    let output = USAGE_OUTPUT.replace("2026-12-01", "2026-13-01");
    assert_eq!(parse_usage(&output, now()), None);
}

#[test]
fn a_limit_of_zero_is_no_usage() {
    let output = USAGE_OUTPUT.replace("of 10000", "of 0");
    assert_eq!(parse_usage(&output, now()), None);
}

#[test]
fn a_count_that_is_not_plain_digits_is_no_usage() {
    for count in ["inf", "NaN", "1e3", "-5", ""] {
        let output = USAGE_OUTPUT.replace("199.37", count);
        assert_eq!(parse_usage(&output, now()), None, "{count:?}");
    }
}

#[test]
fn a_pot_id_cannot_lead_a_state_key_out_of_the_kiro_directory() {
    assert_eq!(calibration_key("../x"), "kiro/.._x.calibration.json");
    assert_eq!(scan_key("../x"), "kiro/.._x.scan.json");
}
