//! The project file of a tree, which counts as a pin on its own directory.

use super::*;
use crate::config::ProjectScope;

/// The project file of the examples, in the directory `/home/example-user/work`.
const FILE: &str = "/home/example-user/work/.tokendealer.toml";

/// The [`RULES`] with a project file that names `profile` in `dir`.
fn with_project(dir: &str, profile: Option<&str>) -> Config {
    let mut config = rules();
    config.project = Some(ProjectScope {
        file: FILE.to_string(),
        dir: dir.to_string(),
        profile: profile.map(str::to_string),
        max_mode: None,
    });
    config
}

/// A case in a directory that no rule covers, with a project file.
fn in_tree(cwd: &'static str, dir: &str, profile: &str) -> Case {
    let mut case = Case::in_dir(cwd);
    case.config = with_project(dir, Some(profile));
    case
}

fn named_by_the_file() -> Source {
    Source::Project(FILE.to_string())
}

#[test]
fn the_project_file_names_the_profile_of_its_directory_and_of_everything_below() {
    for cwd in [
        "/srv/example",
        "/srv/example/sub",
        "/srv/example/sub/deeper",
    ] {
        let case = in_tree(cwd, "/srv/example", "private");
        assert_eq!(
            case.answer(),
            ("private".to_string(), named_by_the_file()),
            "{cwd}"
        );
    }
}

#[test]
fn the_project_file_does_not_reach_a_sibling_or_the_directory_above() {
    for cwd in ["/srv/example-two", "/srv", "/srv/other/example"] {
        let case = in_tree(cwd, "/srv/example", "private");
        assert_eq!(case.resolve(), None, "{cwd}");
    }
}

#[test]
fn a_rule_beats_the_project_file() {
    let mut case = in_tree(
        "/home/example-user/work/repo",
        "/home/example-user/work",
        "private",
    );
    assert_eq!(case.answer().0, "work");
    case.remotes = vec![PRIVATE_REMOTE.to_string()];
    assert_eq!(case.answer().0, "work");
}

#[test]
fn a_rule_by_remote_beats_the_project_file_too() {
    let case = in_tree("/srv/example", "/srv/example", "private").remotes(&[WORK_REMOTE]);
    assert_eq!(
        case.answer(),
        (
            "work".to_string(),
            by_remote("git.example.com/*", WORK_REMOTE)
        )
    );
}

#[test]
fn a_session_pin_beats_the_project_file() {
    let mut case = in_tree("/srv/example", "/srv/example", "private");
    case.session = Some(pinned_session("work"));
    assert_eq!(case.answer(), ("work".to_string(), Source::SessionPin));
}

#[test]
fn a_pin_on_a_directory_nearer_than_the_file_beats_it() {
    let mut case = in_tree("/srv/example/sub/deep", "/srv/example", "private");
    case.pins = pins(&[("/srv/example/sub", "work")]);
    let pinned = Source::DirPin("/srv/example/sub".to_string());
    assert_eq!(case.answer(), ("work".to_string(), pinned));
}

#[test]
fn a_pin_on_the_directory_of_the_file_beats_it() {
    let mut case = in_tree("/srv/example/sub", "/srv/example", "private");
    case.pins = pins(&[("/srv/example", "work")]);
    let pinned = Source::DirPin("/srv/example".to_string());
    assert_eq!(case.answer(), ("work".to_string(), pinned));
}

#[test]
fn a_pin_on_a_directory_farther_than_the_file_loses_to_it() {
    let mut case = in_tree("/srv/example/sub", "/srv/example", "private");
    case.pins = pins(&[("/srv", "work")]);
    assert_eq!(case.answer(), ("private".to_string(), named_by_the_file()));
}

#[test]
fn the_project_file_beats_the_default_profile() {
    let mut case = in_tree("/srv/example", "/srv/example", "private");
    case.config.settings.default_profile = Some("work".to_string());
    assert_eq!(case.answer(), ("private".to_string(), named_by_the_file()));
}

#[test]
fn a_project_file_without_a_profile_answers_nothing() {
    let mut case = Case::in_dir("/srv/example");
    case.config = with_project("/srv/example", None);
    assert_eq!(case.resolve(), None);
}

#[test]
fn a_project_file_that_names_a_removed_profile_answers_nothing() {
    let case = in_tree("/srv/example", "/srv/example", "removed");
    assert_eq!(case.resolve(), None);
}

#[test]
fn the_project_file_is_named_in_the_reason_and_in_an_error() {
    let resolved = Resolved {
        profile: "private".to_string(),
        source: named_by_the_file(),
    };
    assert_eq!(resolved.because(), format!("named by {FILE}"));
}

#[test]
fn the_rules_alone_ignore_the_project_file() {
    let case = in_tree("/srv/example", "/srv/example", "private");
    assert_eq!(case.by_rule(), None);
}

#[test]
fn windows_compares_the_directory_of_the_file_without_regard_to_case() {
    let config = with_project("c:/Example", Some("private"));
    assert!(project_pin(&config, "C:/EXAMPLE", true).is_some());
    assert!(project_pin(&config, "C:/EXAMPLE", false).is_none());
}
