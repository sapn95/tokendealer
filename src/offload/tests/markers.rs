//! Collecting markers from repositories and writing them into the table.

use std::fs;

use super::super::markers::{
    Collected, add_repository, apply, branches, public_forge, summary, ticket_prefixes,
};
use crate::config::{Config, Offload};

/// A configuration with a private pot that work may offload to, and the
/// `[offload]` lines given.
fn config_text(offload: &str) -> String {
    format!(
        "version = 1\n\n[[profile]]\nname = \"work\"\n\n[[profile]]\nname = \"private\"\n\n\
         [[pot]]\nid = \"claude-max\"\nclient = \"claude-code\"\nprofiles = [\"private\"]\n\
         {offload}"
    )
}

/// Strings, owned.
fn owned(list: &[&str]) -> Vec<String> {
    list.iter().map(|entry| (*entry).to_string()).collect()
}

#[test]
fn hosts_domains_and_project_names_come_from_remotes() {
    let mut collected = Collected::default();
    add_repository(
        &mut collected,
        &owned(&[
            "git.example.com/scm/example-team/example-repo.git",
            "git.example.com/projects/12345/~ab",
            "localhost/repo/x",
        ]),
        &[],
    );
    let hosts: Vec<&str> = collected.hosts.iter().map(String::as_str).collect();
    assert_eq!(hosts, ["example.com", "git.example.com"]);
    let names: Vec<&str> = collected.names.iter().map(String::as_str).collect();
    assert_eq!(names, ["example-repo", "example-team"]);
}

#[test]
fn a_public_forge_gives_names_and_its_tenant_but_no_host() {
    let mut collected = Collected::default();
    add_repository(
        &mut collected,
        &owned(&[
            "github.com/example-team/example-repo.git",
            "GitLab.com/example-group/example-tool",
            "pages.github.io/example-site",
            "example-tenant.github.io/example-docs",
            "api.github.com/example-api",
        ]),
        &[],
    );
    assert!(collected.hosts.is_empty(), "{:?}", collected.hosts);
    let names: Vec<&str> = collected.names.iter().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "example-api",
            "example-docs",
            "example-group",
            "example-repo",
            "example-site",
            "example-team",
            "example-tenant",
            "example-tool"
        ]
    );
}

#[test]
fn a_forge_is_told_by_whole_labels() {
    for host in ["github.com", "GITHUB.COM", "api.github.com", "x.sr.ht"] {
        assert!(public_forge(host), "{host}");
    }
    for host in [
        "notgithub.com",
        "github.com.example.com",
        "example.com",
        "ht",
    ] {
        assert!(!public_forge(host), "{host}");
    }
}

#[test]
fn a_prefix_counts_from_two_branches_on() {
    let mut collected = Collected::default();
    let branches = owned(&[
        "feature/ABC-123-thing",
        "abc-9",
        "XYZ-1",
        "feature-1",
        "renovate/x-1",
    ]);
    add_repository(&mut collected, &[], &branches);
    let prefixes: Vec<&str> = collected.prefixes.iter().map(String::as_str).collect();
    assert_eq!(prefixes, ["ABC"]);
}

#[test]
fn ticket_prefixes_are_letters_before_a_dash_and_a_digit() {
    assert_eq!(ticket_prefixes("feature/ABC-123-x"), ["ABC"]);
    assert_eq!(ticket_prefixes("bugfix/ab2-7 and DE-1"), ["AB2", "DE"]);
    for branch in [
        "main",
        "a-1",
        "1AB-2",
        "ABCDEFGHIJK-1",
        "fix-2",
        "ABC-x",
        "ä-1",
    ] {
        assert!(ticket_prefixes(branch).is_empty(), "{branch}");
    }
}

#[test]
fn branches_are_read_from_loose_and_packed_refs() {
    let dir = tempfile::tempdir().unwrap();
    let git = dir.path().join(".git");
    fs::create_dir_all(git.join("refs/heads/feature")).unwrap();
    fs::create_dir_all(git.join("refs/remotes/origin")).unwrap();
    fs::write(git.join("refs/heads/feature/ABC-1"), "0\n").unwrap();
    fs::write(git.join("refs/remotes/origin/ABC-2"), "0\n").unwrap();
    fs::write(
        git.join("packed-refs"),
        "# pack-refs\n0 refs/heads/ABC-3\n0 refs/tags/v1\n^0\n",
    )
    .unwrap();
    let mut found = branches(dir.path());
    found.sort();
    assert_eq!(found, ["ABC-3", "feature/ABC-1", "origin/ABC-2"]);
    assert!(branches(&dir.path().join("none")).is_empty());
}

/// What `apply` collected in the tests below.
fn collected() -> Collected {
    Collected {
        hosts: ["example.com".to_string()].into(),
        prefixes: ["ABC".to_string()].into(),
        names: ["example-repo".to_string()].into(),
    }
}

#[test]
fn a_file_without_the_table_gets_one_switched_off() {
    let text = config_text("");
    let config = Config::parse(&text).unwrap();
    let applied = apply(&text, &config, &collected()).unwrap();
    assert!(applied.starts_with(text.trim_end()));
    assert!(applied.ends_with(
        "\n\n[offload]\nenabled = false\nhosts = [\"example.com\"]\n\
         ticket_prefixes = [\"ABC\"]\ncollected_markers = [\"example-repo\"]\n"
    ));
    let offload = Config::parse(&applied).unwrap().offload.unwrap();
    assert!(!offload.enabled);
}

#[test]
fn the_table_keeps_its_own_lines_and_its_lists_are_joined() {
    let text = config_text(
        "\n[offload]\nenabled = false\nhosts = [\"example.org\"]\n\
         collected_markers = [\"old\"]\nmarkers = [\"mine\"]\n",
    );
    let config = Config::parse(&text).unwrap();
    let applied = apply(&text, &config, &collected()).unwrap();
    let offload = Config::parse(&applied).unwrap().offload.unwrap();
    assert_eq!(offload.hosts, ["example.org", "example.com"]);
    assert_eq!(offload.ticket_prefixes, ["ABC"]);
    assert_eq!(offload.collected_markers, ["example-repo"]);
    assert_eq!(offload.markers, ["mine"]);
    assert!(applied.contains("[[pot]]"));
}

#[test]
fn a_table_before_another_ends_at_its_header() {
    let text = format!(
        "{}\n[offload]\nenabled = false\n\n[[pot]]\nid = \"other\"\nclient = \"kiro\"\n\
         profiles = [\"work\"]\n",
        config_text("")
    );
    let config = Config::parse(&text).unwrap();
    let applied = apply(&text, &config, &collected()).unwrap();
    let parsed = Config::parse(&applied).unwrap();
    assert_eq!(parsed.offload.unwrap().hosts, ["example.com"]);
    assert_eq!(parsed.pots.len(), 2);
}

#[test]
fn a_list_over_several_lines_is_not_edited() {
    let text = config_text("\n[offload]\nhosts = [\n  \"example.org\",\n]\n");
    let config = Config::parse(&text).unwrap();
    assert_eq!(apply(&text, &config, &collected()), None);
}

#[test]
fn a_result_that_would_not_parse_is_not_written() {
    let text = config_text("");
    let config = Config::parse(&text).unwrap();
    let bad = Collected {
        hosts: [" padded".to_string()].into(),
        ..Collected::default()
    };
    assert_eq!(apply(&text, &config, &bad), None);
}

#[test]
fn the_summary_says_counts_and_no_name() {
    let line = summary(3, &collected(), &Offload::default());
    assert_eq!(
        line,
        "3 repositories matched; found 1 host names, 1 ticket prefixes and 1 names \
         (offload.markers keeps 0 of your own)"
    );
}
