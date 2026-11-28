//! The stand-ins for clients and the words for where a profile comes from:
//! what the other tests rely on being true.

use super::*;
use crate::clients::HookOutput;
use crate::dealer::fixtures::fakes;

#[test]
fn a_stand_in_names_the_client_it_stands_for() {
    for kind in ClientKind::ALL {
        assert_eq!(fakes(kind).kind(), kind);
    }
}

#[test]
fn a_stand_in_reads_no_payload_and_writes_nothing() {
    let machine = machine();
    let repo = machine.dir("work/repo");
    for kind in ClientKind::ALL {
        let client = fakes(kind);
        assert!(client.parse_event(None, "{}").is_err());
        let hook = event(kind, EventKind::PromptSubmit, &repo);
        assert_eq!(
            client.render(&hook, &Decision::nothing()),
            HookOutput::default()
        );
    }
}

#[test]
fn a_stand_in_has_no_client_directories_and_no_files_to_install() {
    let machine = machine();
    for kind in ClientKind::ALL {
        let client = fakes(kind);
        assert!(
            client
                .client_dirs(&machine.config, &machine.dirs.home)
                .is_empty()
        );
        let exe = Path::new("/usr/bin/tokendealer");
        let plan = client.install_plan(&machine.config, exe, &machine.dirs.home, false);
        assert!(plan.unwrap().is_empty());
    }
}

#[test]
fn a_stand_in_finds_no_usage_in_the_output_of_a_command() {
    let machine = machine();
    let pot = machine.config.pots.first().unwrap();
    let client = fakes(pot.client);
    let found = machine.with(|world| client.absorb_usage(pot, "5h 10% used", &source_ctx(world)));
    assert_eq!(found.unwrap(), None);
}

#[test]
fn only_tool_use_and_prompts_can_be_refused_by_a_stand_in() {
    let client = fakes(ClientKind::ClaudeCode);
    assert!(client.can_block(EventKind::PreToolUse));
    assert!(client.can_block(EventKind::PromptSubmit));
    assert!(!client.can_block(EventKind::SessionStart));
}

#[test]
fn only_prompts_and_session_starts_reach_the_assistant_of_a_stand_in() {
    let client = fakes(ClientKind::ClaudeCode);
    assert!(client.takes_context(EventKind::PromptSubmit));
    assert!(client.takes_context(EventKind::SessionStart));
    assert!(!client.takes_context(EventKind::PreToolUse));
}

#[test]
fn every_source_of_a_profile_has_its_own_words_for_an_error() {
    let words = |source| source_name(&source);
    assert_eq!(
        words(Source::Remote {
            pattern: "git.example.com/*".to_string(),
            remote: "git.example.com/team/repo".to_string(),
        }),
        "the remotes rule \"git.example.com/*\""
    );
    assert_eq!(
        words(Source::Path {
            pattern: "~/work/*".to_string()
        }),
        "the paths rule \"~/work/*\""
    );
    assert_eq!(words(Source::SessionPin), "the pin of the session");
    assert_eq!(
        words(Source::DirPin("/home/example-user/src".to_string())),
        "a pin on the directory"
    );
    assert_eq!(words(Source::Default), "settings.default_profile");
}
