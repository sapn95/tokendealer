//! The lines of a session log that state usage.

use super::*;

#[test]
fn a_usage_line_gives_its_time_and_its_credits() {
    let line = r#"{"id":"db14fc99-0000-4000-8000-000000000001-usage","timestamp":"2026-11-27T22:49:22.345Z","payload":{"type":"usage_summary","promptTurnSummaries":[{"unit":"credit","unitPlural":"credits","usage":0.1548172399668325}],"elapsedTime":2244,"status":"success","executionId":"db14fc99-0000-4000-8000-000000000001"}}"#;
    let expected = (at("2026-11-27T22:49:22Z"), 0.1548172399668325);
    assert_eq!(usage_of_line(line), Some(expected));
}

#[test]
fn several_summaries_of_one_line_add_up() {
    let line = usage_json("2026-11-27T22:49:22.345Z", &[0.25, 0.5]);
    assert_eq!(usage_of_line(&line).unwrap().1, 0.25 + 0.5);
}

#[test]
fn a_summary_in_another_unit_is_not_counted() {
    let line = usage_json("2026-11-27T22:49:22.345Z", &[0.25, 0.5]).replacen(
        "\"unit\":\"credit\"",
        "\"unit\":\"request\"",
        1,
    );
    assert_eq!(usage_of_line(&line).unwrap().1, 0.5);
}

#[test]
fn a_negative_usage_is_not_counted() {
    let line = usage_json("2026-11-27T22:49:22.345Z", &[-0.25, 0.5]);
    assert_eq!(usage_of_line(&line).unwrap().1, 0.5);
}

#[test]
fn a_usage_that_is_not_a_finite_number_is_not_counted() {
    let infinite = TurnSummary {
        unit: CREDIT_UNIT.to_string(),
        usage: f64::INFINITY,
    };
    assert!(!is_credit(&infinite));
    let not_a_number = TurnSummary {
        usage: f64::NAN,
        ..infinite
    };
    assert!(!is_credit(&not_a_number));
}

#[test]
fn a_line_whose_amounts_add_up_past_what_a_number_holds_is_no_entry() {
    let line = usage_json("2026-11-27T22:49:22.345Z", &[1.7e308, 1.7e308]);
    assert_eq!(entry_of_line(line.as_bytes()), None);
}

#[test]
fn a_failed_turn_adds_no_credits() {
    let line = usage_json("2026-11-27T22:49:22.345Z", &[]);
    assert_eq!(
        usage_of_line(&line),
        Some((at("2026-11-27T22:49:22Z"), 0.0))
    );
}

#[test]
fn a_line_of_another_payload_type_is_no_usage() {
    // An answer that talks about usage summaries is still an answer.
    let line = usage_json("2026-11-27T22:49:22.345Z", &[0.25]).replace(
        "\"type\":\"usage_summary\"",
        "\"type\":\"assistant\",\"content\":\"usage_summary\"",
    );
    assert!(line.contains(USAGE_TYPE));
    assert_eq!(usage_of_line(&line), None);
}

#[test]
fn a_line_that_is_not_json_is_no_usage() {
    let line = usage_json("2026-11-27T22:49:22.345Z", &[0.25]);
    let cut = &line[..line.len() - 1];
    assert_eq!(usage_of_line(cut), None);
}

#[test]
fn a_usage_line_without_a_readable_timestamp_is_no_usage() {
    assert_eq!(usage_of_line(&usage_json("yesterday", &[0.25])), None);
}

/// A reader whose first `fill_buf` fails with `kind`, the way a signal
/// interrupts a read, and which then holds `rest`.
struct Flaky<'a> {
    kind: io::ErrorKind,
    failed: bool,
    rest: &'a [u8],
}

impl io::Read for Flaky<'_> {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}

impl io::BufRead for Flaky<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if !self.failed {
            self.failed = true;
            return Err(io::Error::from(self.kind));
        }
        Ok(self.rest)
    }

    fn consume(&mut self, amount: usize) {
        self.rest = self.rest.get(amount..).unwrap_or_default();
    }
}

#[test]
fn an_interrupted_read_is_tried_again() {
    let mut reader = Flaky {
        kind: io::ErrorKind::Interrupted,
        failed: false,
        rest: b"abc\n",
    };
    let mut line = Vec::new();
    let read = read_line(&mut reader, &mut line, false).unwrap();
    assert_eq!((read.bytes, read.complete, read.too_long), (4, true, false));
    assert_eq!(line, b"abc");
}

#[test]
fn any_other_read_error_ends_the_line_with_that_error() {
    let mut reader = Flaky {
        kind: io::ErrorKind::PermissionDenied,
        failed: false,
        rest: b"abc\n",
    };
    let error = read_line(&mut reader, &mut Vec::new(), false)
        .err()
        .unwrap();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}
