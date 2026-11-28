
use std::time::Duration;

use super::*;
use crate::store::Store;

/// The session most fixtures belong to. The id is invented.
const SESSION: &str = "5619bd77-0000-4000-8000-000000000001";

/// A second session, sorted after [`SESSION`].
const OTHER_SESSION: &str = "5619bd77-0000-4000-8000-000000000002";

/// What the user typed in the fixtures. It must never turn up anywhere.
const PROMPT: &str = "Example prompt text";

/// A moment in the month the tests call the current one.
const THIS_MONTH: &str = "2026-11-27T23:23:14.551Z";

/// A moment in the month before it.
const LAST_MONTH: &str = "2026-10-30T08:00:00.000Z";

/// One AI credit in the nano units the logs count in.
const CREDIT: u64 = 1_000_000_000;

/// The monthly limit of the fixture pot that counts credits.
const CREDIT_LIMIT: f64 = 1000.0;

/// The monthly limit of the fixture pot that counts premium requests.
const REQUEST_LIMIT: f64 = 300.0;

/// The longest line a scan parses, as the contract states it. Written out
/// here so that the tests do not follow the code if its bound changes.
const MEBIBYTE: usize = 1024 * 1024;

/// The instant the tests call "now": the morning of 28 November 2026.
fn now() -> Unix {
    instant("2026-11-28T10:00:00Z")
}

/// The time an RFC 3339 text of a fixture names.
fn instant(text: &str) -> Unix {
    time::parse_rfc3339(text).unwrap()
}

/// The payload of a session start, as the client sends it.
fn session_start_payload() -> String {
    format!(
        r#"{{"sessionId":"{SESSION}","timestamp":1795821794220,"cwd":"/home/example-user/src/example","source":"new","initialPrompt":"{PROMPT}"}}"#
    )
}

/// The payload of a prompt, as the client sends it.
fn prompt_payload() -> String {
    format!(
        r#"{{"sessionId":"{SESSION}","timestamp":1795821794452,"cwd":"/home/example-user/src/example","prompt":"{PROMPT}"}}"#
    )
}

/// An event of `kind` in the fixture session.
fn event(kind: EventKind) -> Event {
    Event {
        client: ClientKind::Copilot,
        kind,
        session_id: Some(SESSION.to_string()),
        cwd: Some(PathBuf::from("/home/example-user/src/example")),
    }
}

/// A decision that refuses with `reason`.
fn block(reason: &str) -> Decision {
    Decision {
        block: Some(reason.to_string()),
        context: None,
    }
}

/// A decision that adds `text` to what the assistant knows.
fn context(text: &str) -> Decision {
    Decision {
        block: None,
        context: Some(text.to_string()),
    }
}

/// What a hook wrote to standard output, read back as JSON.
fn answer(output: &HookOutput) -> Value {
    serde_json::from_str(&output.stdout).unwrap()
}

/// A `session.usage_checkpoint` line as the client writes it, without its
/// newline.
fn checkpoint(at: &str, nano: u64, requests: u32) -> String {
    format!(
        r#"{{"type":"session.usage_checkpoint","data":{{"totalNanoAiu":{nano},"totalPremiumRequests":{requests},"modelCacheState":[]}},"id":"3e46e50a-0000-4000-8000-000000000002","timestamp":"{at}","parentId":"4d8ed984-0000-4000-8000-000000000003"}}"#
    )
}

/// A `session.shutdown` line as the client writes it, without its newline.
fn shutdown(at: &str, nano: u64, cost: u32) -> String {
    format!(
        r#"{{"type":"session.shutdown","data":{{"accountingSnapshot":{{"totalPremiumRequestCost":{cost}.0,"totalUserRequests":1,"totalNanoAiu":{nano}.0,"aiCreditsStatus":"complete"}}}},"id":"3e46e50a-0000-4000-8000-000000000004","timestamp":"{at}"}}"#
    )
}

/// A `session.usage_record` line as the client writes it after one call
/// of a model, without its newline: the call used `nano` units, cost
/// `cost` premium requests and was started by `initiator`, which is
/// `user` for a prompt and `agent` for what the assistant did on its own.
fn usage_record(at: &str, nano: u64, cost: f64, initiator: &str) -> String {
    format!(
        r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"example-model","inputTokens":1200,"outputTokens":80,"cost":{cost:?},"duration":2244,"initiator":"{initiator}","copilotUsage":{{"totalNanoAiu":{nano}}},"accounting":{{"sequence":1,"usageId":"3e46e50a-0000-4000-8000-000000000006"}}}},"apiCallIdFromUsageId":true}},"id":"3e46e50a-0000-4000-8000-000000000007","timestamp":"{at}","parentId":"4d8ed984-0000-4000-8000-000000000003"}}"#
    )
}

/// The record of a call the user's prompt started: one premium request.
fn user_call(at: &str, nano: u64) -> String {
    usage_record(at, nano, 1.0, "user")
}

/// The record of a call the assistant made on its own while working on a
/// prompt. It has a cost like any call, and is no premium request.
fn agent_call(at: &str, nano: u64) -> String {
    usage_record(at, nano, 1.0, "agent")
}

/// A `user.message` line: conversation, which states no totals.
fn user_message(at: &str) -> String {
    format!(
        r#"{{"type":"user.message","data":{{"content":"{PROMPT}"}},"id":"3e46e50a-0000-4000-8000-000000000005","timestamp":"{at}"}}"#
    )
}

/// A checkpoint line of exactly `length` bytes, made that long by a member
/// of padding. It is valid JSON whatever its length.
fn padded_checkpoint(at: &str, nano: u64, length: usize) -> String {
    let line = |padding: &str| {
        format!(
            r#"{{"type":"session.usage_checkpoint","padding":"{padding}","data":{{"totalNanoAiu":{nano},"totalPremiumRequests":1}},"timestamp":"{at}"}}"#
        )
    };
    let padding = "x".repeat(length - line("").len());
    line(&padding)
}

/// Lines as the content of a log: each one ended by a newline.
fn text(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// Set the modification time of a file.
fn date(path: &Path, modified: Unix) {
    let time = UNIX_EPOCH + Duration::from_secs(u64::try_from(modified).unwrap());
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

/// Add text to the end of a file.
fn append(path: &Path, more: &str) {
    use std::io::Write;
    let mut file = File::options().append(true).open(path).unwrap();
    file.write_all(more.as_bytes()).unwrap();
}

/// A configuration with one profile and whatever `body` adds.
fn config(body: &str) -> Config {
    Config::parse(&format!(
        "version = 1\n[[profile]]\nname = \"work\"\n{body}"
    ))
    .unwrap()
}

/// A Copilot pot with the id `id` and whatever `extra` sets, as TOML.
fn pot_table(id: &str, extra: &str) -> String {
    format!("[[pot]]\nid = \"{id}\"\nclient = \"copilot\"\nprofiles = [\"work\"]\n{extra}\n")
}

/// The Copilot pot `copilot-work` with whatever `extra` sets.
fn pot(extra: &str) -> Pot {
    config(&pot_table("copilot-work", extra)).pots.remove(0)
}

/// A pot in the default directory whose plan counts credits.
fn credit_pot() -> Pot {
    pot(&format!(
        "limit = {{ amount = {CREDIT_LIMIT}, unit = \"credits\" }}"
    ))
}

/// A pot in the default directory whose plan counts premium requests.
fn request_pot() -> Pot {
    pot(&format!(
        "limit = {{ amount = {REQUEST_LIMIT}, unit = \"requests\" }}"
    ))
}

/// A machine in a temporary directory: a home directory with the client's
/// files, and a state directory next to it.
struct Machine {
    /// Holds everything; removed when the test ends.
    root: tempfile::TempDir,
    /// The state directory.
    store: Store,
}

impl Machine {
    /// A machine on which the client has never run.
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("state")).unwrap();
        Self { root, store }
    }

    /// The user's home directory.
    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    /// The `session-state` of the client's default directory.
    fn sessions(&self) -> PathBuf {
        self.home().join(DEFAULT_HOME).join(SESSION_STATE)
    }

    /// Where the event log of a session is.
    fn log(&self, session: &str) -> PathBuf {
        self.sessions().join(session).join(EVENT_LOG)
    }

    /// Write the event log of a session and return its path.
    fn write_log(&self, session: &str, lines: &[String]) -> PathBuf {
        let log = self.log(session);
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(&log, text(lines)).unwrap();
        log
    }

    /// What `read_usage` answers for `pot` with this limit on new bytes.
    fn usage(&self, pot: &Pot, max_bytes: Option<u64>) -> Option<Reading> {
        let ctx = SourceCtx {
            store: &self.store,
            home: &self.home(),
            now: now(),
            max_bytes,
        };
        Copilot.read_usage(pot, &ctx).unwrap()
    }

    /// The share of the credit limit an unlimited scan finds used.
    fn share(&self) -> f64 {
        self.usage(&credit_pot(), None).unwrap().windows[0].used
    }

    /// The scan cache of `pot` as it is stored.
    fn cache(&self, pot: &Pot) -> Cache {
        self.store.read(&scan_key(&pot.id)).unwrap().unwrap()
    }

    /// The file the scan cache of `pot` is stored in.
    fn cache_file(&self, pot: &Pot) -> PathBuf {
        self.store.root().join(scan_key(&pot.id))
    }
}

/// The share of the credit limit that `credits` are.
fn of_limit(credits: f64) -> f64 {
    credits / CREDIT_LIMIT
}

// ---- hook events ----

#[test]
fn the_model_list_is_read_from_the_entry_for_model_in_the_config_help() {
    // As `copilot help config` printed it on 1.0.117, shortened.
    let output = "Configuration settings:\n\n  `model`: AI model to use for Copilot CLI, including custom and local models.\n    - \"claude-sonnet-5.5\"\n    - \"gpt-6.2-sol\"\n  `modelProviderId`: Provider owning the selected model.\n    - \"not-a-model\"\n";
    let ids: Vec<String> = Copilot
        .parse_models(output)
        .into_iter()
        .map(|model| model.id)
        .collect();
    assert_eq!(ids, ["claude-sonnet-5.5", "gpt-6.2-sol"]);
    assert!(Copilot.parse_models("no such entry").is_empty());
}

#[test]
fn a_payload_gives_its_session_and_its_directory() {
    let event = Copilot
        .parse_event(Some("sessionStart"), &session_start_payload())
        .unwrap();
    assert_eq!(event, self::event(EventKind::SessionStart));
}

#[test]
fn the_event_is_the_one_the_command_line_names() {
    let named = [
        ("sessionStart", EventKind::SessionStart),
        ("userPromptSubmitted", EventKind::PromptSubmit),
        ("preToolUse", EventKind::PreToolUse),
        ("agentStop", EventKind::Stop),
        ("sessionEnd", EventKind::SessionEnd),
    ];
    for (name, kind) in named {
        let event = Copilot.parse_event(Some(name), &prompt_payload()).unwrap();
        assert_eq!(event.kind, kind, "{name}");
    }
}

#[test]
fn an_event_name_is_matched_without_regard_to_ascii_case() {
    let event = Copilot
        .parse_event(Some("USERpromptSUBMITTED"), &prompt_payload())
        .unwrap();
    assert_eq!(event.kind, EventKind::PromptSubmit);
}

#[test]
fn an_event_name_the_client_does_not_have_is_another_event() {
    let event = Copilot
        .parse_event(Some("postToolUse"), &prompt_payload())
        .unwrap();
    assert_eq!(event.kind, EventKind::Other);
}

#[test]
fn a_missing_event_name_is_another_event() {
    let event = Copilot.parse_event(None, &prompt_payload()).unwrap();
    assert_eq!(event.kind, EventKind::Other);
}

#[test]
fn the_event_holds_nothing_of_the_prompt() {
    for payload in [session_start_payload(), prompt_payload()] {
        let event = Copilot.parse_event(Some("sessionStart"), &payload).unwrap();
        assert!(!format!("{event:?}").contains(PROMPT));
    }
}

#[test]
fn a_prompt_and_tool_arguments_of_any_shape_are_skipped() {
    let payload = format!(
        r#"{{"sessionId":"{SESSION}","prompt":{{"parts":["{PROMPT}"]}},"toolName":"shell","toolArgs":[1,{{"command":"ls"}}]}}"#
    );
    let event = Copilot.parse_event(Some("preToolUse"), &payload).unwrap();
    assert_eq!(event.session_id.as_deref(), Some(SESSION));
}

#[test]
fn a_member_of_the_wrong_type_counts_as_absent() {
    let payload = r#"{"sessionId":42,"cwd":["/home/example-user"]}"#;
    let event = Copilot.parse_event(Some("sessionStart"), payload).unwrap();
    assert_eq!((event.session_id, event.cwd), (None, None));
}

#[test]
fn an_empty_session_id_or_directory_counts_as_absent() {
    let payload = r#"{"sessionId":"","cwd":""}"#;
    let event = Copilot.parse_event(Some("sessionStart"), payload).unwrap();
    assert_eq!((event.session_id, event.cwd), (None, None));
}

#[test]
fn a_payload_without_session_and_directory_is_still_an_event() {
    let event = Copilot.parse_event(Some("sessionEnd"), "{}").unwrap();
    assert_eq!(
        (event.kind, event.session_id, event.cwd),
        (EventKind::SessionEnd, None, None)
    );
}

#[test]
fn a_payload_that_is_an_array_is_a_client_error() {
    // Two texts in a row are exactly what the two members would be read
    // from, were an array taken for an object.
    let payload = format!(r#"["{SESSION}","/home/example-user/src/example"]"#);
    let error = Copilot
        .parse_event(Some("sessionStart"), &payload)
        .unwrap_err();
    assert!(matches!(error, Error::Client(_)));
}

#[test]
fn a_payload_that_is_not_json_is_a_client_error() {
    let error = Copilot
        .parse_event(Some("sessionStart"), "{ not json")
        .unwrap_err();
    assert!(matches!(error, Error::Client(_)));
}

#[test]
fn an_error_never_quotes_the_payload() {
    // The first is cut off inside the prompt, the second is not an object,
    // the third has the prompt where serde would name what it found.
    let broken = [
        format!(r#"{{"sessionId":"{SESSION}","prompt":"{PROMPT}"#),
        format!(r#"["{PROMPT}"]"#),
        format!(r#"{{"sessionId":"{SESSION}"}} {PROMPT}"#),
    ];
    for payload in broken {
        let error = Copilot
            .parse_event(Some("userPromptSubmitted"), &payload)
            .unwrap_err();
        let said = format!("{error} {error:?}");
        assert!(!said.contains(PROMPT), "{said}");
        assert!(!said.contains(SESSION), "{said}");
    }
}

#[test]
fn only_a_tool_call_can_be_refused() {
    let all = [
        EventKind::SessionStart,
        EventKind::PromptSubmit,
        EventKind::PreToolUse,
        EventKind::Stop,
        EventKind::SessionEnd,
        EventKind::Other,
    ];
    let refusable: Vec<EventKind> = all
        .into_iter()
        .filter(|kind| Copilot.can_block(*kind))
        .collect();
    assert_eq!(refusable, [EventKind::PreToolUse]);
}

#[test]
fn only_what_is_said_on_a_prompt_reaches_the_assistant() {
    let all = [
        EventKind::SessionStart,
        EventKind::PromptSubmit,
        EventKind::PreToolUse,
        EventKind::Stop,
        EventKind::SessionEnd,
        EventKind::Other,
    ];
    let taking: Vec<EventKind> = all
        .into_iter()
        .filter(|kind| Copilot.takes_context(*kind))
        .collect();
    assert_eq!(taking, [EventKind::PromptSubmit]);
}

// ---- hook answers ----

#[test]
fn a_decision_that_changes_nothing_is_empty_output_and_exit_code_zero() {
    let output = Copilot.render(&event(EventKind::PromptSubmit), &Decision::nothing());
    assert_eq!(output, HookOutput::default());
}

#[test]
fn context_on_session_start_and_on_a_prompt_is_additional_context() {
    for kind in [EventKind::SessionStart, EventKind::PromptSubmit] {
        let output = Copilot.render(&event(kind), &context("Example context"));
        assert_eq!(output.stdout, r#"{"additionalContext":"Example context"}"#);
    }
}

#[test]
fn a_block_on_a_tool_call_is_a_deny_decision_with_the_reason() {
    let output = Copilot.render(&event(EventKind::PreToolUse), &block("Example reason"));
    assert_eq!(
        output.stdout,
        r#"{"permissionDecision":"deny","permissionDecisionReason":"Example reason"}"#
    );
}

#[test]
fn a_block_on_a_prompt_is_written_as_context() {
    let output = Copilot.render(&event(EventKind::PromptSubmit), &block("Example reason"));
    assert_eq!(
        answer(&output),
        json!({ "additionalContext": "Example reason" })
    );
}

#[test]
fn a_block_written_as_context_comes_before_the_context() {
    let both = Decision {
        block: Some("Example reason".to_string()),
        context: Some("Example context".to_string()),
    };
    let output = Copilot.render(&event(EventKind::PromptSubmit), &both);
    assert_eq!(
        answer(&output),
        json!({ "additionalContext": "Example reason\nExample context" })
    );
}

#[test]
fn a_tool_call_that_is_not_blocked_gets_no_answer() {
    let output = Copilot.render(&event(EventKind::PreToolUse), &context("Example context"));
    assert_eq!(output, HookOutput::default());
}

#[test]
fn every_answer_is_exit_code_zero_and_nothing_or_one_json_object() {
    let kinds = [
        EventKind::SessionStart,
        EventKind::PromptSubmit,
        EventKind::PreToolUse,
        EventKind::Stop,
        EventKind::SessionEnd,
        EventKind::Other,
    ];
    let both = Decision {
        block: Some("Example reason".to_string()),
        context: Some("Example context".to_string()),
    };
    let decisions = [
        Decision::nothing(),
        context("Example context"),
        block("Example reason"),
        both,
    ];
    for kind in kinds {
        for decision in &decisions {
            let output = Copilot.render(&event(kind), decision);
            assert_eq!((output.exit, output.stderr.as_str()), (0, ""));
            assert!(output.stdout.is_empty() || answer(&output).is_object());
        }
    }
}

#[test]
fn quotes_and_line_breaks_in_a_text_are_escaped() {
    let reason = "say \"no\"\nand a backslash \\";
    let output = Copilot.render(&event(EventKind::PreToolUse), &block(reason));
    assert_eq!(answer(&output)["permissionDecisionReason"], reason);
}

// ---- lines of an event log ----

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

// ---- the reading ----

#[test]
fn without_a_session_state_directory_there_is_no_reading() {
    let machine = Machine::new();
    fs::create_dir_all(machine.home().join(DEFAULT_HOME)).unwrap();
    assert_eq!(machine.usage(&credit_pot(), None), None);
}

#[test]
fn a_session_state_without_sessions_reads_as_nothing_used() {
    let machine = Machine::new();
    fs::create_dir_all(machine.sessions()).unwrap();
    assert_eq!(machine.share(), 0.0);
}

#[test]
fn a_session_state_that_cannot_be_listed_is_an_io_error_naming_it() {
    let machine = Machine::new();
    fs::create_dir_all(machine.home().join(DEFAULT_HOME)).unwrap();
    // A file where the directory should be: it is there, and has no listing.
    fs::write(machine.sessions(), "").unwrap();
    let ctx = SourceCtx {
        store: &machine.store,
        home: &machine.home(),
        now: now(),
        max_bytes: None,
    };
    let error = Copilot.read_usage(&credit_pot(), &ctx).unwrap_err();
    assert!(matches!(error, Error::Io { path, .. } if path == machine.sessions()));
}

#[test]
fn a_session_counts_with_the_highest_totals_any_of_its_lines_state() {
    let machine = Machine::new();
    let lines = [
        checkpoint(THIS_MONTH, CREDIT, 1),
        checkpoint(THIS_MONTH, 3 * CREDIT, 2),
        checkpoint(THIS_MONTH, 2 * CREDIT, 2),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(3.0));
}

#[test]
fn the_usage_of_the_month_is_the_sum_over_its_sessions() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[shutdown(THIS_MONTH, 4 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(3.0 + 4.0));
}

#[test]
fn a_session_of_an_earlier_month_does_not_count() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(LAST_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(4.0));
}

#[test]
fn a_session_that_goes_on_in_a_later_month_counts_there_with_what_it_added_only() {
    let machine = Machine::new();
    let lines = [
        checkpoint(LAST_MONTH, 3 * CREDIT, 1),
        checkpoint(THIS_MONTH, 5 * CREDIT, 2),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(5.0 - 3.0));
}

#[test]
fn a_session_resumed_in_a_later_month_leaves_its_premium_requests_in_the_earlier_one() {
    let machine = Machine::new();
    // A long session of last month, closed, and one more request today.
    let lines = [
        checkpoint(LAST_MONTH, 40 * CREDIT, 200),
        shutdown(LAST_MONTH, 40 * CREDIT, 200),
        checkpoint(THIS_MONTH, 41 * CREDIT, 201),
    ];
    machine.write_log(SESSION, &lines);
    let reading = machine.usage(&request_pot(), None).unwrap();
    assert_eq!(reading.windows[0].used, (201.0 - 200.0) / REQUEST_LIMIT);
}

#[test]
fn what_a_session_adds_in_a_month_is_measured_from_what_it_had_reached_before_it() {
    let machine = Machine::new();
    let lines = [
        checkpoint("2026-09-30T08:00:00.000Z", CREDIT, 1),
        checkpoint(LAST_MONTH, 3 * CREDIT, 2),
        checkpoint(THIS_MONTH, 4 * CREDIT, 3),
        checkpoint(THIS_MONTH, 6 * CREDIT, 4),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(6.0 - 3.0));
}

#[test]
fn a_session_killed_in_the_middle_of_a_turn_counts_with_the_records_of_its_calls() {
    let machine = Machine::new();
    // No checkpoint follows: the turn never reached its end.
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        agent_call(THIS_MONTH, 2 * CREDIT),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(1.0 + 2.0));
}

#[test]
fn the_checkpoint_of_a_turn_does_not_count_the_records_of_that_turn_again() {
    let machine = Machine::new();
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        agent_call(THIS_MONTH, 2 * CREDIT),
        checkpoint(THIS_MONTH, 3 * CREDIT, 1),
        shutdown(THIS_MONTH, 3 * CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(3.0));
}

#[test]
fn the_records_of_an_open_turn_count_on_top_of_the_turns_before_it() {
    let machine = Machine::new();
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        checkpoint(THIS_MONTH, CREDIT, 1),
        user_call(THIS_MONTH, 2 * CREDIT),
        agent_call(THIS_MONTH, 4 * CREDIT),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(1.0 + 2.0 + 4.0));
}

#[test]
fn a_checkpoint_that_states_more_than_the_records_add_up_to_is_believed() {
    let machine = Machine::new();
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        checkpoint(THIS_MONTH, 5 * CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(5.0));
}

#[test]
fn only_a_call_the_user_started_is_a_premium_request() {
    let machine = Machine::new();
    let lines = [
        user_call(THIS_MONTH, CREDIT),
        agent_call(THIS_MONTH, CREDIT),
        agent_call(THIS_MONTH, CREDIT),
        user_call(THIS_MONTH, CREDIT),
    ];
    machine.write_log(SESSION, &lines);
    let reading = machine.usage(&request_pot(), None).unwrap();
    assert_eq!(reading.windows[0].used, (1.0 + 1.0) / REQUEST_LIMIT);
}

#[test]
fn the_premium_requests_of_a_call_are_its_cost() {
    let machine = Machine::new();
    // A model that is billed at a third of a request.
    let line = usage_record(THIS_MONTH, CREDIT, 0.33, "user");
    machine.write_log(SESSION, &[line]);
    let reading = machine.usage(&request_pot(), None).unwrap();
    assert_eq!(reading.windows[0].used, 0.33 / REQUEST_LIMIT);
}

#[test]
fn the_records_of_a_session_of_last_month_do_not_count() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[user_call(LAST_MONTH, 3 * CREDIT)]);
    machine.write_log(OTHER_SESSION, &[user_call(THIS_MONTH, 4 * CREDIT)]);
    assert_eq!(machine.share(), of_limit(4.0));
}

#[test]
fn totals_stated_again_stay_with_the_line_that_stated_them_first() {
    let machine = Machine::new();
    // The session used everything last month and was only closed in this one.
    let lines = [
        checkpoint(LAST_MONTH, 3 * CREDIT, 1),
        shutdown(THIS_MONTH, 3 * CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), 0.0);
}

#[test]
fn the_window_counts_premium_requests_when_the_limit_names_them() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 7 * CREDIT, 12)]);
    let reading = machine.usage(&request_pot(), None).unwrap();
    assert_eq!(reading.windows[0].used, 12.0 / REQUEST_LIMIT);
    assert_eq!(
        reading.windows[0].detail.as_deref(),
        Some("12.0 of 300 requests")
    );
}

#[test]
fn the_window_counts_credits_when_the_limit_names_them() {
    let machine = Machine::new();
    let nano = 80_388_000;
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, nano, 12)]);
    let reading = machine.usage(&credit_pot(), None).unwrap();
    assert_eq!(
        reading.windows[0].used,
        nano as f64 / NANO_PER_CREDIT / CREDIT_LIMIT
    );
    assert_eq!(
        reading.windows[0].detail.as_deref(),
        Some("0.1 of 1000 credits")
    );
}

#[test]
fn the_one_window_is_the_utc_month_and_resets_at_the_start_of_the_next() {
    let machine = Machine::new();
    fs::create_dir_all(machine.sessions()).unwrap();
    let reading = machine.usage(&request_pot(), None).unwrap();
    let (start, end) = (
        instant("2026-11-01T00:00:00Z"),
        instant("2026-12-01T00:00:00Z"),
    );
    assert_eq!(reading.windows.len(), 1);
    let window = &reading.windows[0];
    assert_eq!(window.name, "month");
    assert_eq!(window.resets_at, Some(end));
    assert_eq!(window.length_secs, Some(end - start));
    assert_eq!(reading.note, None);
}

#[test]
fn without_a_limit_the_reading_has_no_window_and_a_note_with_both_counts() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 80_388_000, 1)]);
    let reading = machine.usage(&pot(""), None).unwrap();
    assert_eq!(reading.windows, []);
    assert_eq!(
        reading.note.as_deref(),
        Some("0.1 credits and 1 premium requests used since 2026-11-01, limit unknown")
    );
}

#[test]
fn a_reading_is_an_estimate_from_the_session_logs_as_of_now() {
    let machine = Machine::new();
    fs::create_dir_all(machine.sessions()).unwrap();
    let reading = machine.usage(&credit_pot(), None).unwrap();
    assert_eq!(
        (reading.pot.as_str(), reading.source.as_str()),
        ("copilot-work", "copilot-sessions")
    );
    assert!(reading.estimate);
    assert_eq!(reading.observed_at, now());
}

#[test]
fn the_logs_are_those_of_the_pots_own_directory() {
    let machine = Machine::new();
    // The default directory holds a session of another account.
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    let own = machine.home().join(".copilot-work").join(SESSION_STATE);
    fs::create_dir_all(own.join(SESSION)).unwrap();
    let line = checkpoint(THIS_MONTH, 9 * CREDIT, 12);
    fs::write(own.join(SESSION).join(EVENT_LOG), text(&[line])).unwrap();
    let pot = pot("home = \"~/.copilot-work\"");
    assert_eq!(
        machine.usage(&pot, None).unwrap().note.as_deref(),
        Some("9.0 credits and 12 premium requests used since 2026-11-01, limit unknown")
    );
}

// ---- the scan ----

#[test]
fn the_cache_keeps_size_time_offset_and_the_highest_totals_of_each_log() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 2)]);
    date(&log, now());
    machine.share();
    let size = fs::metadata(&log).unwrap().len();
    let expected = LogState {
        size,
        modified: now(),
        offset: size,
        at: Some(instant(THIS_MONTH)),
        credits: 3.0,
        requests: 2.0,
        ..LogState::default()
    };
    let cache = machine.cache(&credit_pot());
    assert_eq!(
        cache.logs,
        BTreeMap::from([(SESSION.to_string(), expected)])
    );
}

#[test]
fn the_cache_keeps_the_sums_of_the_records_and_what_was_reached_before_the_month() {
    let machine = Machine::new();
    let lines = [
        user_call(LAST_MONTH, 3 * CREDIT),
        checkpoint(LAST_MONTH, 3 * CREDIT, 1),
        user_call(THIS_MONTH, 2 * CREDIT),
    ];
    machine.write_log(SESSION, &lines);
    machine.share();
    let state = machine.cache(&credit_pot()).logs[SESSION];
    let sums = (state.record_nano, state.record_requests);
    assert_eq!(sums, ((3 * CREDIT + 2 * CREDIT) as f64, 1.0 + 1.0));
    assert_eq!((state.earlier_credits, state.earlier_requests), (3.0, 1.0));
    assert_eq!((state.credits, state.requests), (3.0 + 2.0, 1.0 + 1.0));
    assert_eq!(state.at, Some(instant(THIS_MONTH)));
}

#[test]
fn a_cache_written_before_the_sums_of_the_records_were_kept_is_built_again() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    let size = fs::metadata(&log).unwrap().len();
    // The state of a log as it was kept before: read to its end, with a
    // count the log does not hold. Believed, it would give nine credits.
    let old = json!({"logs": {SESSION: {
        "size": size, "modified": 0, "offset": size, "in_long_line": false,
        "at": instant(THIS_MONTH), "credits": 9.0, "requests": 1.0,
    }}});
    let file = machine.cache_file(&credit_pot());
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, old.to_string()).unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
}

#[test]
fn only_bytes_after_the_offset_are_read() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(1.0));
    // The line that was read now states more, and a line follows it. A
    // scan that started over would find the nine.
    let lines = [
        checkpoint(THIS_MONTH, 9 * CREDIT, 1),
        checkpoint(THIS_MONTH, 2 * CREDIT, 1),
    ];
    fs::write(&log, text(&lines)).unwrap();
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn a_log_that_shrank_is_read_from_the_start() {
    let machine = Machine::new();
    let first = text(&[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
    let log = machine.write_log(SESSION, &[]);
    // A second line is still being written, so the offset stays behind
    // the first one, which is exactly as long as the log that replaces it.
    fs::write(&log, format!("{first}{{\"type\":\"session.usage_che")).unwrap();
    assert_eq!(machine.share(), of_limit(5.0));
    fs::write(&log, text(&[checkpoint(THIS_MONTH, CREDIT, 1)])).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_log_whose_modification_time_went_backwards_is_read_from_the_start() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 6 * CREDIT, 1)]);
    date(&log, now());
    assert_eq!(machine.share(), of_limit(6.0));
    // The same size, so nothing but the time tells that it is another log.
    fs::write(&log, text(&[checkpoint(THIS_MONTH, 2 * CREDIT, 1)])).unwrap();
    date(&log, now() - 3_600);
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn an_offset_beyond_the_end_of_its_log_is_not_believed() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 2 * CREDIT, 1)]);
    date(&log, now());
    let stale = LogState {
        size: 1,
        modified: now(),
        offset: 1_000_000,
        ..LogState::default()
    };
    let cache = Cache {
        logs: BTreeMap::from([(SESSION.to_string(), stale)]),
    };
    machine
        .store
        .write(&scan_key(&credit_pot().id), &cache)
        .unwrap();
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn a_scan_cache_of_fifty_thousand_sessions_is_written_and_read_back() {
    let machine = Machine::new();
    let pot = credit_pot();
    let state = |session: u64| LogState {
        size: 4_096 + session,
        modified: now(),
        offset: 4_096 + session,
        at: Some(now()),
        credits: 0.080_388,
        requests: 1.0,
        ..LogState::default()
    };
    // Session directories are named by a UUID, 36 characters long.
    let name = |session: u64| format!("0a1b2c3d-0000-4000-8000-{session:012}");
    let cache = Cache {
        logs: (0..50_000).map(|n| (name(n), state(n))).collect(),
    };
    machine.store.write(&scan_key(&pot.id), &cache).unwrap();
    assert!(fs::metadata(machine.cache_file(&pot)).unwrap().len() > 1024 * 1024);
    assert_eq!(machine.cache(&pot), cache);
}

#[test]
fn a_log_that_is_gone_keeps_its_count_and_drops_its_offset() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(3.0 + 4.0));
    fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
    assert_eq!(machine.share(), of_limit(3.0 + 4.0));
    let gone = machine.cache(&credit_pot()).logs[SESSION];
    assert!(gone.gone);
    assert_eq!((gone.size, gone.offset, gone.modified), (0, 0, 0));
}

#[test]
fn a_log_that_is_gone_drops_out_once_its_month_is_over() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[]);
    machine.share();
    fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
    machine.share();
    let next_month = time::next_month_start(now()) + 86_400;
    let ctx = SourceCtx {
        store: &machine.store,
        home: &machine.home(),
        now: next_month,
        max_bytes: None,
    };
    Copilot.read_usage(&credit_pot(), &ctx).unwrap();
    let cache = machine.cache(&credit_pot());
    assert_eq!(cache.logs.keys().collect::<Vec<_>>(), [OTHER_SESSION]);
}

#[test]
fn a_log_that_was_moved_to_another_name_is_counted_once() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(3.0));
    let to = machine.sessions().join(OTHER_SESSION);
    fs::rename(machine.sessions().join(SESSION), &to).unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
    let cache = machine.cache(&credit_pot());
    assert_eq!(cache.logs.keys().collect::<Vec<_>>(), [OTHER_SESSION]);
}

#[cfg(unix)]
#[test]
fn a_log_whose_replacement_cannot_be_opened_keeps_its_state_until_it_can() {
    use std::os::unix::fs::PermissionsExt;
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
    date(&log, now() - 60);
    assert_eq!(machine.share(), of_limit(5.0));
    let before = machine.cache(&credit_pot()).logs[SESSION];
    let lines = [
        user_message(THIS_MONTH),
        checkpoint(THIS_MONTH, 2 * CREDIT, 1),
    ];
    fs::write(&log, text(&lines)).unwrap();
    date(&log, now());
    fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();
    if File::open(&log).is_ok() {
        // Whoever runs this may open any file; nothing can be tried.
        fs::set_permissions(&log, fs::Permissions::from_mode(0o644)).unwrap();
        eprintln!("skipped: a file without permissions can still be opened here");
        return;
    }
    machine.share();
    let kept = machine.cache(&credit_pot()).logs[SESSION];
    fs::set_permissions(&log, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(kept, before);
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn a_gone_log_that_turns_up_again_is_counted_once() {
    let machine = Machine::new();
    let lines = [checkpoint(THIS_MONTH, 3 * CREDIT, 1)];
    machine.write_log(SESSION, &lines);
    machine.write_log(OTHER_SESSION, &[]);
    assert_eq!(machine.share(), of_limit(3.0));
    fs::remove_dir_all(machine.sessions().join(SESSION)).unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(3.0));
}

#[test]
fn a_log_written_anew_with_a_later_time_and_more_bytes_is_read_from_the_start() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 5 * CREDIT, 1)]);
    date(&log, now() - 60);
    assert_eq!(machine.share(), of_limit(5.0));
    // Another log in its place: a longer first line, so a newline does
    // not end where the old one ended, and a count below the old one.
    let lines = [
        user_message(THIS_MONTH),
        checkpoint(THIS_MONTH, 2 * CREDIT, 1),
    ];
    fs::write(&log, text(&lines)).unwrap();
    date(&log, now());
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn a_last_line_without_a_newline_waits_for_the_next_scan() {
    let machine = Machine::new();
    let first = text(&[checkpoint(THIS_MONTH, CREDIT, 1)]);
    let log = machine.write_log(SESSION, &[]);
    // The second line is complete but for its newline.
    let second = checkpoint(THIS_MONTH, 2 * CREDIT, 1);
    fs::write(&log, format!("{first}{second}")).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
    assert_eq!(
        machine.cache(&credit_pot()).logs[SESSION].offset,
        first.len() as u64
    );
    append(&log, "\n");
    assert_eq!(machine.share(), of_limit(2.0));
}

#[test]
fn an_unfinished_last_line_is_charged_to_the_limit_once_and_not_on_every_scan() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[]);
    let unfinished = checkpoint(THIS_MONTH, 2 * CREDIT, 1);
    fs::write(&log, &unfinished).unwrap();
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    // The limit is used up by the unfinished line of the first log.
    let limit = Some(unfinished.len() as u64);
    assert_eq!(machine.usage(&credit_pot(), limit), None);
    let reading = machine.usage(&credit_pot(), limit).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(4.0));
}

#[test]
fn a_line_that_does_not_contain_the_name_of_a_totals_event_is_not_parsed() {
    let machine = Machine::new();
    // An escaped underscore: the same event name to a JSON parser, and
    // not the name to a search of the text.
    let hidden =
        checkpoint(THIS_MONTH, 9 * CREDIT, 1).replace("usage_checkpoint", "usage\\u005fcheckpoint");
    assert!(totals_of_line(&hidden).is_some());
    machine.write_log(SESSION, &[hidden, checkpoint(THIS_MONTH, CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_line_that_is_not_utf8_is_passed_over() {
    let machine = Machine::new();
    let log = machine.write_log(SESSION, &[]);
    let mut bytes = b"\xff session.shutdown \xfe\n".to_vec();
    bytes.extend(text(&[checkpoint(THIS_MONTH, CREDIT, 1)]).as_bytes());
    fs::write(&log, bytes).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_line_longer_than_one_mebibyte_is_passed_over() {
    let machine = Machine::new();
    let too_long = MEBIBYTE + 1;
    let lines = [
        padded_checkpoint(THIS_MONTH, 9 * CREDIT, too_long),
        checkpoint(THIS_MONTH, CREDIT, 1),
    ];
    assert!(totals_of_line(&lines[0]).is_some());
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_line_of_exactly_one_mebibyte_is_read() {
    let machine = Machine::new();
    let lines = [
        padded_checkpoint(THIS_MONTH, 9 * CREDIT, MEBIBYTE),
        checkpoint(THIS_MONTH, CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(9.0));
}

#[test]
fn the_rest_of_a_long_line_is_not_a_line_of_its_own() {
    let machine = Machine::new();
    let filler = "x".repeat(MEBIBYTE + 1);
    // Cut after the filler, what remains of the first line is a totals line.
    let lines = [
        format!("{filler}{}", checkpoint(THIS_MONTH, 9 * CREDIT, 1)),
        checkpoint(THIS_MONTH, CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_scan_that_stops_inside_a_long_line_goes_on_passing_it_over() {
    let machine = Machine::new();
    let filler = "x".repeat(MEBIBYTE + 1);
    let first_piece = filler.len() as u64;
    let lines = [
        format!("{filler}{}", checkpoint(THIS_MONTH, 9 * CREDIT, 1)),
        checkpoint(THIS_MONTH, CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    assert_eq!(machine.usage(&credit_pot(), Some(first_piece)), None);
    let state = machine.cache(&credit_pot()).logs[SESSION];
    assert_eq!((state.offset, state.in_long_line), (first_piece, true));
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_scan_that_reaches_its_limit_gives_no_reading_and_stores_how_far_it_came() {
    let machine = Machine::new();
    let first = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    let limit = fs::metadata(&first).unwrap().len();
    assert_eq!(machine.usage(&credit_pot(), Some(limit)), None);
    let cache = machine.cache(&credit_pot());
    assert_eq!(
        (cache.logs[SESSION].offset, cache.logs[OTHER_SESSION].offset),
        (limit, 0)
    );
}

#[test]
fn a_scan_that_stopped_goes_on_where_it_stopped() {
    let machine = Machine::new();
    let first = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    let limit = fs::metadata(&first).unwrap().len();
    assert_eq!(machine.usage(&credit_pot(), Some(limit)), None);
    // The same limit is enough now: only the second log is still unread.
    let reading = machine.usage(&credit_pot(), Some(limit)).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(3.0 + 4.0));
}

#[test]
fn a_limit_that_is_exactly_enough_does_not_stop_the_scan() {
    let machine = Machine::new();
    let first = machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    let second = machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, 4 * CREDIT, 1)]);
    let both = fs::metadata(&first).unwrap().len() + fs::metadata(&second).unwrap().len();
    let reading = machine.usage(&credit_pot(), Some(both)).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(3.0 + 4.0));
}

#[test]
fn a_limit_of_nothing_reads_nothing() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    assert_eq!(machine.usage(&credit_pot(), Some(0)), None);
    assert_eq!(machine.cache(&credit_pot()).logs[SESSION].offset, 0);
}

#[test]
fn a_scan_with_nothing_new_to_read_is_not_stopped_by_its_limit() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(3.0));
    let reading = machine.usage(&credit_pot(), Some(0)).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(3.0));
}

#[test]
fn a_scan_stops_at_the_end_of_a_line_and_never_inside_one() {
    let machine = Machine::new();
    let lines = [
        checkpoint(THIS_MONTH, CREDIT, 1),
        checkpoint(THIS_MONTH, 2 * CREDIT, 1),
    ];
    machine.write_log(SESSION, &lines);
    // One byte is less than any line, and still the first one is taken in.
    assert_eq!(machine.usage(&credit_pot(), Some(1)), None);
    let state = machine.cache(&credit_pot()).logs[SESSION];
    assert_eq!(state.offset, text(&lines[..1]).len() as u64);
    assert_eq!(state.credits, 1.0);
    let reading = machine.usage(&credit_pot(), Some(1)).unwrap();
    assert_eq!(reading.windows[0].used, of_limit(2.0));
}

#[test]
fn sessions_are_read_in_sorted_order() {
    let machine = Machine::new();
    let names: Vec<String> = (0..12).map(|n| format!("session-{n:02}")).collect();
    // Created last to first, so that no file system lists them sorted by
    // the order they were made in.
    for name in names.iter().rev() {
        machine.write_log(name, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    }
    let one = fs::metadata(machine.log("session-00")).unwrap().len();
    assert_eq!(machine.usage(&credit_pot(), Some(4 * one)), None);
    let cache = machine.cache(&credit_pot());
    let read: Vec<&String> = names
        .iter()
        .filter(|name| cache.logs[*name].offset > 0)
        .collect();
    assert_eq!(read, names.iter().take(4).collect::<Vec<_>>());
}

#[cfg(unix)]
#[test]
fn a_log_behind_a_symbolic_link_is_not_read() {
    let machine = Machine::new();
    let elsewhere = machine.root.path().join("elsewhere.jsonl");
    fs::write(&elsewhere, text(&[checkpoint(THIS_MONTH, 9 * CREDIT, 1)])).unwrap();
    fs::create_dir_all(machine.sessions().join(SESSION)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, machine.log(SESSION)).unwrap();
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(1.0));
}

#[cfg(unix)]
#[test]
fn a_session_directory_behind_a_symbolic_link_is_not_read() {
    let machine = Machine::new();
    let elsewhere = machine.root.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let line = checkpoint(THIS_MONTH, 9 * CREDIT, 1);
    fs::write(elsewhere.join(EVENT_LOG), text(&[line])).unwrap();
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    std::os::unix::fs::symlink(&elsewhere, machine.sessions().join(SESSION)).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_log_that_is_not_a_regular_file_is_not_read() {
    let machine = Machine::new();
    fs::create_dir_all(machine.log(SESSION)).unwrap();
    machine.write_log(OTHER_SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    assert_eq!(machine.share(), of_limit(1.0));
    let cache = machine.cache(&credit_pot());
    assert_eq!(cache.logs.keys().collect::<Vec<_>>(), [OTHER_SESSION]);
}

#[test]
fn a_file_directly_in_session_state_is_not_a_session() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, CREDIT, 1)]);
    let stray = machine.sessions().join(EVENT_LOG);
    fs::write(stray, text(&[checkpoint(THIS_MONTH, 9 * CREDIT, 1)])).unwrap();
    assert_eq!(machine.share(), of_limit(1.0));
}

#[test]
fn a_cache_that_cannot_be_read_is_built_again() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    let file = machine.cache_file(&credit_pot());
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{ not json").unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
    assert_eq!(machine.cache(&credit_pot()).logs[SESSION].credits, 3.0);
}

#[test]
fn a_scan_that_learned_nothing_leaves_the_cache_file_alone() {
    let machine = Machine::new();
    machine.write_log(SESSION, &[checkpoint(THIS_MONTH, 3 * CREDIT, 1)]);
    machine.share();
    // The same cache in another spelling: a write would bring back the
    // store's own.
    let file = machine.cache_file(&credit_pot());
    let compact = serde_json::to_string(&machine.cache(&credit_pot())).unwrap();
    fs::write(&file, &compact).unwrap();
    assert_eq!(machine.share(), of_limit(3.0));
    assert_eq!(fs::read_to_string(&file).unwrap(), compact);
}

// ---- usage command ----

#[test]
fn the_client_has_no_usage_command() {
    let home = Path::new("/home/example-user");
    assert_eq!(Copilot.usage_command(&credit_pot(), home), None);
}

#[test]
fn output_of_a_usage_command_holds_no_usage() {
    let machine = Machine::new();
    let ctx = SourceCtx {
        store: &machine.store,
        home: &machine.home(),
        now: now(),
        max_bytes: None,
    };
    let absorbed = Copilot.absorb_usage(&credit_pot(), "Example output", &ctx);
    assert_eq!(absorbed.unwrap(), None);
}

// ---- handing over a task ----

/// The home directory of the fixtures that touch no file.
fn home() -> &'static Path {
    Path::new("/home/example-user")
}

#[test]
fn a_task_goes_to_the_program_copilot() {
    assert_eq!(Copilot.program(), "copilot");
    let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    assert_eq!(plan.program, "copilot");
}

#[test]
fn the_prompt_is_handed_over_on_standard_input_and_not_as_an_argument() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    assert_eq!(plan.stdin.as_deref(), Some(PROMPT));
    assert!(!plan.args.iter().any(|arg| arg.contains(PROMPT)));
}

#[test]
fn a_reading_task_may_neither_run_commands_nor_write() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    assert_eq!(
        plan.args,
        [
            "--no-ask-user",
            "-s",
            "--deny-tool=shell",
            "--deny-tool=write"
        ]
    );
}

#[test]
fn a_writing_task_may_write_and_not_run_commands() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Write, PROMPT, home());
    assert_eq!(
        plan.args,
        [
            "--no-ask-user",
            "-s",
            "--allow-tool=write",
            "--deny-tool=shell"
        ]
    );
}

#[test]
fn a_full_task_may_use_every_tool() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Full, PROMPT, home());
    assert_eq!(plan.args, ["--no-ask-user", "-s", "--allow-all-tools"]);
}

#[test]
fn the_arguments_of_the_pot_come_last_with_the_home_directory_filled_in() {
    let pot = pot("args = [\"--model\", \"example-model\", \"--agent\", \"~/shared\"]");
    let plan = Copilot.exec_plan(&pot, RunMode::Full, PROMPT, home());
    let shared = home().join("shared").to_string_lossy().into_owned();
    let tail: Vec<&str> = plan.args.iter().skip(3).map(String::as_str).collect();
    assert_eq!(tail, ["--model", "example-model", "--agent", &shared]);
}

#[test]
fn a_task_always_gets_the_directory_of_its_pot() {
    let own = Copilot.exec_plan(
        &pot("home = \"~/.copilot-work\""),
        RunMode::Read,
        PROMPT,
        home(),
    );
    let default = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    let variable = |dir: &str| {
        let dir = home().join(dir).to_string_lossy().into_owned();
        BTreeMap::from([("COPILOT_HOME".to_string(), dir)])
    };
    assert_eq!(own.env, variable(".copilot-work"));
    assert_eq!(default.env, variable(DEFAULT_HOME));
}

#[test]
fn a_plan_removes_no_variable_itself() {
    let plan = Copilot.exec_plan(&pot(""), RunMode::Read, PROMPT, home());
    assert_eq!(plan.env_remove, Vec::<String>::new());
}

// ---- accounts and sessions ----

#[test]
fn the_account_variables_are_tokens_hosts_the_directory_and_the_provider() {
    let expected = [
        "COPILOT_GITHUB_TOKEN",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "COPILOT_HOME",
        "GH_HOST",
        "COPILOT_GH_HOST",
        "COPILOT_PROVIDER_BASE_URL",
        "COPILOT_PROVIDER_TYPE",
        "COPILOT_PROVIDER_API_KEY",
        "COPILOT_PROVIDER_API_KEY_COMMAND",
        "COPILOT_PROVIDER_BEARER_TOKEN",
        "COPILOT_PROVIDERS_CONFIG",
        "COPILOT_ALLOW_ALL",
    ];
    assert_eq!(Copilot.account_env(), expected);
}

#[test]
fn a_providers_file_chooses_the_provider_and_is_removed_like_the_provider_variables() {
    assert!(Copilot.account_env().contains(&"COPILOT_PROVIDERS_CONFIG"));
}

#[test]
fn a_task_does_not_inherit_the_permission_to_run_every_tool() {
    assert!(Copilot.account_env().contains(&"COPILOT_ALLOW_ALL"));
}

#[test]
fn a_command_inside_a_session_learns_the_session_from_the_agent_session_variable() {
    assert_eq!(Copilot.session_env(), Some("COPILOT_AGENT_SESSION_ID"));
}

/// An environment in which `COPILOT_HOME` has this value and nothing else
/// is set.
fn copilot_home(value: &'static str) -> impl Fn(&str) -> Option<String> {
    move |name| (name == "COPILOT_HOME").then(|| value.to_string())
}

/// An environment without any variable.
fn nothing_set(_: &str) -> Option<String> {
    None
}

#[test]
fn the_directory_variable_is_copilot_home() {
    assert_eq!(Copilot.dir_env(), Some("COPILOT_HOME"));
}

#[test]
fn a_session_without_the_variable_draws_from_the_pot_in_the_default_directory() {
    assert!(Copilot.owns_session(&pot(""), &nothing_set, home()));
    let elsewhere = pot("home = \"~/.copilot-work\"");
    assert!(!Copilot.owns_session(&elsewhere, &nothing_set, home()));
}

#[test]
fn a_session_draws_from_the_pot_whose_directory_the_variable_names() {
    let env = copilot_home("/home/example-user/.copilot-work");
    assert!(Copilot.owns_session(&pot("home = \"~/.copilot-work\""), &env, home()));
    assert!(!Copilot.owns_session(&pot(""), &env, home()));
}

#[test]
fn the_two_directories_are_compared_in_normalized_form() {
    let env = copilot_home("/home/example-user/./.copilot-work/");
    assert!(Copilot.owns_session(&pot("home = \"~/.copilot-work\""), &env, home()));
}

#[test]
fn an_empty_variable_counts_as_unset() {
    assert!(Copilot.owns_session(&pot(""), &copilot_home(""), home()));
}

#[test]
fn on_windows_two_directories_are_the_same_whatever_their_case() {
    let (one, other) = (
        Path::new("C:\\Users\\Example\\.copilot"),
        Path::new("c:/users/example/.COPILOT"),
    );
    assert!(same_dir(one, other, true));
}

#[test]
fn off_windows_case_tells_two_directories_apart() {
    let (one, other) = (
        Path::new("/home/example-user/.copilot"),
        Path::new("/home/example-user/.Copilot"),
    );
    assert!(!same_dir(one, other, false));
    assert!(same_dir(one, one, false));
}

// ---- the hook file ----

/// Where the program is installed in the fixtures.
fn exe() -> &'static Path {
    Path::new("/usr/local/bin/tokendealer")
}

/// The hook file for a configuration that refuses nothing.
const HOOK_FILE_TEXT: &str = r#"{
  "version": 1,
  "hooks": {
    "userPromptSubmitted": [
      {
        "type": "command",
        "bash": "/usr/local/bin/tokendealer hook copilot userPromptSubmitted",
        "powershell": "/usr/local/bin/tokendealer hook copilot userPromptSubmitted",
        "timeoutSec": 5
      }
    ]
  }
}
"#;

/// The plans for installing into `home`.
fn install(config: &Config, home: &Path) -> Vec<FilePlan> {
    Copilot.install_plan(config, exe(), home, false).unwrap()
}

/// The names of the events a planned hook file asks for, in file order.
fn hooked(plan: &FilePlan) -> Vec<String> {
    let file: Value = serde_json::from_str(&plan.content).unwrap();
    file["hooks"].as_object().unwrap().keys().cloned().collect()
}

#[test]
fn without_a_copilot_pot_the_hook_file_goes_into_the_default_directory() {
    let plans = install(&config(""), home());
    let expected = home().join(DEFAULT_HOME).join("hooks").join(HOOK_FILE);
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].path, expected);
}

#[test]
fn each_distinct_directory_of_the_copilot_pots_gets_one_hook_file() {
    let pots = [
        pot_table("copilot-work", "home = \"~/.copilot-work\""),
        pot_table("copilot-other", "home = \"~/.copilot-other\""),
        // The same directory as the first, written another way.
        pot_table("copilot-again", "home = \"~/.copilot-work/\""),
    ];
    let plans = install(&config(&pots.concat()), home());
    let paths: Vec<PathBuf> = plans.into_iter().map(|plan| plan.path).collect();
    let hook_file = |dir: &str| home().join(dir).join("hooks").join(HOOK_FILE);
    assert_eq!(
        paths,
        [hook_file(".copilot-work"), hook_file(".copilot-other")]
    );
}

#[test]
fn the_pots_of_other_clients_get_no_copilot_hook_file() {
    let kiro = "[[pot]]\nid = \"kiro-work\"\nclient = \"kiro\"\nprofiles = [\"work\"]\nhome = \"~/.kiro-work\"\n";
    let plans = install(&config(kiro), home());
    let expected = home().join(DEFAULT_HOME).join("hooks").join(HOOK_FILE);
    assert_eq!(
        plans.into_iter().map(|plan| plan.path).collect::<Vec<_>>(),
        [expected]
    );
}

#[test]
fn the_hook_file_is_pretty_json_with_both_shells_and_a_final_newline() {
    let plans = install(&config(""), home());
    assert_eq!(plans[0].content, HOOK_FILE_TEXT);
}

#[test]
fn each_command_is_quoted_for_the_shell_that_will_read_it() {
    let exe = Path::new("/home/example user/bin/tokendealer");
    let plans = Copilot
        .install_plan(&config(""), exe, home(), false)
        .unwrap();
    let file: Value = serde_json::from_str(&plans[0].content).unwrap();
    let entry = &file["hooks"]["userPromptSubmitted"][0];
    let command = |shell| {
        let event = Some("userPromptSubmitted");
        install::hook_command(exe, shell, ClientKind::Copilot, event).unwrap()
    };
    assert_eq!(entry["bash"], command(Shell::Posix));
    assert_eq!(entry["powershell"], command(Shell::PowerShell));
    assert_ne!(entry["bash"], entry["powershell"]);
}

#[test]
fn a_configuration_that_refuses_nothing_gets_no_tool_hook() {
    let plans = install(&config(""), home());
    assert_eq!(hooked(&plans[0]), ["userPromptSubmitted"]);
}

#[test]
fn every_hook_that_is_installed_can_say_something_or_refuse_something() {
    // A session-start hook can do neither: what it answers reaches nobody.
    let settings = "[settings]\non_mismatch = \"block\"\n";
    for config in [config(""), config(settings)] {
        for name in hooked(&install(&config, home())[0]) {
            let kind = Copilot.parse_event(Some(&name), "{}").unwrap().kind;
            assert!(
                Copilot.takes_context(kind) || Copilot.can_block(kind),
                "{name}"
            );
        }
    }
}

#[test]
fn blocking_without_a_profile_adds_the_tool_hook() {
    let settings = "[settings]\nunknown_profile = \"block\"\n";
    let plans = install(&config(settings), home());
    assert_eq!(hooked(&plans[0]), ["userPromptSubmitted", "preToolUse"]);
}

#[test]
fn blocking_on_a_mismatch_adds_the_tool_hook() {
    let settings = "[settings]\non_mismatch = \"block\"\n";
    let plans = install(&config(settings), home());
    assert_eq!(hooked(&plans[0]), ["userPromptSubmitted", "preToolUse"]);
}

#[test]
fn every_event_the_hook_file_names_is_read_back_as_that_event() {
    let settings = "[settings]\non_mismatch = \"block\"\n";
    let plans = install(&config(settings), home());
    let file: Value = serde_json::from_str(&plans[0].content).unwrap();
    let kinds = [EventKind::PromptSubmit, EventKind::PreToolUse];
    for ((name, entries), kind) in file["hooks"].as_object().unwrap().iter().zip(kinds) {
        let command = entries[0]["bash"].as_str().unwrap();
        let event_arg = command.split(' ').next_back();
        assert_eq!(event_arg, Some(name.as_str()));
        let event = Copilot.parse_event(event_arg, "{}").unwrap();
        assert_eq!(event.kind, kind);
    }
}

#[test]
fn a_plan_for_a_missing_file_was_computed_from_nothing() {
    let machine = Machine::new();
    let plans = install(&config(""), &machine.home());
    assert_eq!(plans[0].before, None);
}

#[test]
fn a_plan_carries_the_content_the_file_has() {
    let machine = Machine::new();
    let file = machine
        .home()
        .join(DEFAULT_HOME)
        .join("hooks")
        .join(HOOK_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{\"version\":1,\"hooks\":{}}\n").unwrap();
    let plans = install(&config(""), &machine.home());
    assert_eq!(
        plans[0].before.as_deref(),
        Some("{\"version\":1,\"hooks\":{}}\n")
    );
}

#[test]
fn the_hook_file_is_ours_alone_and_gets_no_backup() {
    let plans = install(&config(""), home());
    assert!(!plans[0].backup);
}

#[test]
fn a_plan_says_in_one_line_what_the_file_is_for() {
    let plans = install(&config(""), home());
    assert!(!plans[0].what.is_empty());
    assert_eq!(plans[0].what.lines().count(), 1);
}

#[test]
fn installing_twice_changes_nothing_the_second_time() {
    let machine = Machine::new();
    for plan in install(&config(""), &machine.home()) {
        assert!(install::apply(&plan, now()).unwrap().changed);
    }
    let again = install(&config(""), &machine.home());
    assert_eq!(again[0].before.as_deref(), Some(HOOK_FILE_TEXT));
    assert!(!install::apply(&again[0], now()).unwrap().changed);
}

#[test]
fn removing_deletes_the_hook_file() {
    let machine = Machine::new();
    let installed = install(&config(""), &machine.home());
    install::apply(&installed[0], now()).unwrap();
    let removal = Copilot
        .install_plan(&config(""), exe(), &machine.home(), true)
        .unwrap();
    assert_eq!(removal.len(), 1);
    assert_eq!(
        (removal[0].content.as_str(), removal[0].backup),
        ("", false)
    );
    assert_eq!(removal[0].before.as_deref(), Some(HOOK_FILE_TEXT));
    assert!(install::apply(&removal[0], now()).unwrap().changed);
    assert!(!installed[0].path.exists());
}

#[test]
fn removing_a_hook_file_that_is_not_there_is_no_plan_at_all() {
    let machine = Machine::new();
    let removal = Copilot
        .install_plan(&config(""), exe(), &machine.home(), true)
        .unwrap();
    assert_eq!(removal, []);
}

#[test]
fn a_program_path_no_hook_file_can_hold_is_a_usage_error() {
    let error = Copilot
        .install_plan(&config(""), Path::new(""), home(), false)
        .unwrap_err();
    assert!(matches!(error, Error::Usage(_)));
}
