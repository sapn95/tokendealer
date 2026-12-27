//! The scan of a task: one test per rule, the ways around it that it
//! catches, and tasks it lets through.

use super::super::scan::{Finding, Words, code_lines, described, scan};

/// The words of a configuration that lists one host, one ticket prefix, a
/// marker of its own and a collected one.
fn words<'a>(lists: &'a [Vec<String>; 4]) -> Words<'a> {
    Words {
        hosts: &lists[0],
        ticket_prefixes: &lists[1],
        markers: &lists[2],
        collected: &lists[3],
        max_task_bytes: 8000,
        max_code_lines: 10,
    }
}

/// The lists [`words`] borrows.
fn lists() -> [Vec<String>; 4] {
    [
        vec!["example.com".to_string()],
        vec!["ABC".to_string()],
        vec!["example-team".to_string()],
        vec!["Example-Repo".to_string()],
    ]
}

/// The ids of the rules that fire on `task`.
fn rules(task: &str) -> Vec<&'static str> {
    let lists = lists();
    scan(task, &words(&lists))
        .into_iter()
        .map(|finding| finding.rule)
        .collect()
}

/// Whether `rule` fires on `task`.
fn fires(task: &str, rule: &str) -> bool {
    rules(task).contains(&rule)
}

#[test]
fn a_character_outside_the_allowed_set_refuses_on_its_own() {
    let lists = lists();
    let found = scan("use a\u{200b}b and ABC-1", &words(&lists));
    assert_eq!(
        found,
        vec![Finding {
            rule: "charset",
            hits: 1
        }]
    );
}

#[test]
fn a_configured_host_fires_work_host() {
    assert_eq!(rules("deploy to example.com now"), ["work_host"]);
}

#[test]
fn a_url_fires_url() {
    assert_eq!(rules("fetch https://docs.rs/serde first"), ["url"]);
    assert!(fires("see www dot rust", "url"));
}

#[test]
fn a_local_path_fires_local_path() {
    for task in [
        "read ~/notes.txt",
        "open /etc/passwd",
        "look at ../secrets",
        "open C:\\temp\\a.txt",
        "C:/temp at the start",
        "a share \\\\server\\x",
        "in $HOME/x",
    ] {
        assert_eq!(rules(task), ["local_path"], "{task}");
    }
}

#[test]
fn a_configured_ticket_key_fires_ticket_key() {
    assert_eq!(rules("fix ABC-123 quickly"), ["ticket_key"]);
    assert!(!fires("fix XABC-123 and ABC-x", "ticket_key"));
}

#[test]
fn a_twelve_digit_number_fires_aws_id() {
    assert_eq!(rules("account 123456789012 here"), ["aws_id"]);
    assert!(!fires("number 1234567890123", "aws_id"));
}

#[test]
fn an_arn_fires_arn() {
    assert_eq!(rules("the bucket arn:aws:s3:::bucket"), ["arn"]);
}

#[test]
fn an_address_fires_ip() {
    assert_eq!(rules("connect to 192.0.2.10 now"), ["ip"]);
    assert_eq!(rules("connect to 2001:db8::1 now"), ["ip"]);
    assert_eq!(rules("connect to fe80::abcd now"), ["ip"]);
    assert!(!fires("call a::b or std::fs", "ip"));
}

#[test]
fn an_address_with_a_port_or_a_prefix_fires_ip() {
    assert!(fires("connect to 192.0.2.10:8443 now", "ip"));
    assert!(fires("allow 192.0.2.0/24 here", "ip"));
    assert!(!fires("version v192.0.2.4 of it", "ip"));
}

#[test]
fn base64_after_an_equals_sign_is_decoded_too() {
    // `example.com` in base64, as the value of an assignment.
    assert!(fires("set host=ZXhhbXBsZS5jb20= here", "work_host"));
}

#[test]
fn an_internal_or_long_host_name_fires_host() {
    assert_eq!(rules("ping build.corp please"), ["host"]);
    assert_eq!(rules("ping api.service.ch please"), ["host"]);
    assert!(!fires("read main.rs and docs.rs", "host"));
}

#[test]
fn a_secret_fires_secret() {
    for task in [
        "password = hunter2hunter2",
        "use ghp_abcdef",
        "the token eyJhbGciOi.eyJzdWIi.c2lnbmF0dXJl",
        "key 0123456789abcdef0123456789abcdef",
        "api_key: \"abcdefgh12345\"",
    ] {
        assert_eq!(rules(task), ["secret"], "{task}");
    }
    assert!(!fires("a token: str", "secret"));
    assert!(!fires(
        "the_texts_the_example_comments_out_are_the",
        "secret"
    ));
}

#[test]
fn personal_data_fires_personal() {
    for task in [
        "mail someone@mail.test",
        "call +41 79 123 45 67",
        "call 0041791234567",
        "number 756.1234.5678.97",
        "pay to CH93 0076 2011 6238 5295 7",
        "ask @someone about it",
    ] {
        assert_eq!(rules(task), ["personal"], "{task}");
    }
    assert!(!fires("@Override\nfoo", "personal"));
}

#[test]
fn too_much_code_or_text_fires_code_size() {
    let code = "let x = 1;\n".repeat(11);
    assert_eq!(rules(&code), ["code_size"]);
    let fenced = format!("```\n{}```\n", "a\n".repeat(11));
    assert_eq!(rules(&fenced), ["code_size"]);
    assert_eq!(rules(&"a".repeat(8001)), ["code_size"]);
    assert!(!fires(&"let x = 1;\n".repeat(10), "code_size"));
}

#[test]
fn lines_of_code_are_counted() {
    let task = "plain words\n    indented\n\tindented\nfn main() {\nx == y\ndef f\n]\nend";
    assert_eq!(code_lines(task), 6);
}

#[test]
fn a_marker_fires_marker() {
    assert!(fires("ask example-team about it", "marker"));
    assert!(fires("in the Example-Repo", "marker"));
}

#[test]
fn infrastructure_files_count_only_with_another_hit() {
    assert!(rules("edit main.tf and vars.tfvars").is_empty());
    assert_eq!(
        rules("edit main.tf for ABC-1"),
        ["ticket_key", "infra_file"]
    );
}

#[test]
fn hidden_characters_and_other_scripts_are_refused() {
    for task in [
        "exam\u{200b}ple.com",
        "\u{0435}xample.com",
        "\u{ff45}xample.com",
        "\u{202e}moc.elpmaxe",
        "exam%E2%80%8Bple.com",
    ] {
        assert_eq!(rules(task), ["charset"], "{task:?}");
    }
}

#[test]
fn encoded_and_defanged_hosts_are_found() {
    for task in [
        "go to example%2Ecom",
        "go to example&#46;com",
        "go to Z2l0LmV4YW1wbGUuY29t",
        "go to example[.]com",
        "go to example(dot)com",
    ] {
        assert!(fires(task, "work_host"), "{task}");
    }
    assert!(fires("get hxxp://foo", "url"));
}

#[test]
fn encoded_split_and_cased_markers_are_found() {
    for task in [
        "from 6578616d706c652d7465616d",
        "from ZXhhbXBsZS10ZWFt",
        "from e-x-a-m-p-l-e-t-e-a-m",
        "from EXAMPLE-TEAM",
    ] {
        assert!(fires(task, "marker"), "{task}");
    }
}

#[test]
fn generic_tasks_pass() {
    for task in [
        "How do I declare a variable with a default value in a Terraform module?",
        "Explain the difference between UTF-8, SHA-256 and ISO-8601.",
        "Should I use std::fs::read or read_to_string for a small file?",
        "Write a Python function that returns the n-th Fibonacci number, with tests.",
        "Grüezi: schreib es Skript, wo «Hallo» usgit – merci…",
    ] {
        assert!(rules(task).is_empty(), "{task}: {:?}", rules(task));
    }
}

#[test]
fn the_description_names_rules_and_counts_and_never_what_matched() {
    let lists = lists();
    let found = scan("ABC-123 and ABC-124 for example-team", &words(&lists));
    let text = described(&found);
    assert!(text.contains("ticket_key (2 hits)"), "{text}");
    assert!(text.contains("marker (1 hit)"), "{text}");
    assert!(!text.contains("123") && !text.contains("team"), "{text}");
}

#[test]
fn an_iban_is_found_after_other_words_and_not_inside_one() {
    assert!(fires("pay CH9300762011623852957 today", "personal"));
    assert!(!fires("such9300762011623852957", "personal"));
    assert!(!fires("ch93 short", "personal"));
}
