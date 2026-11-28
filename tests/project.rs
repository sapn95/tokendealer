//! End to end: the project file, `.tokendealer.toml`, through the built
//! binary.

// Test code may fail loudly; that is what it is for.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use common::{Bench, Client, Event, POTS, Ran, lines};

/// The name of a project file.
const FILE: &str = ".tokendealer.toml";

/// The end of a path that names a project file, in the spelling the binary
/// prints a path in: the separator of the platform, then the file name.
fn file_end() -> String {
    format!("{}{FILE}", std::path::MAIN_SEPARATOR)
}

/// A project file in `dir`, for its owner alone.
fn project_file(dir: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let file = dir.join(FILE);
    fs::write(&file, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    }
    file
}

/// The context of a Claude Code answer; empty without one.
fn context_of(ran: &Ran) -> String {
    if ran.out.is_empty() {
        return String::new();
    }
    let context = &ran.json()["hookSpecificOutput"]["additionalContext"];
    context.as_str().unwrap().to_string()
}

#[test]
fn config_init_project_writes_a_file_that_config_check_reads_back() {
    let bench = Bench::standard();
    let repo = bench.dir("elsewhere/repo");
    let init = bench
        .call(&["config", "init", "--project"])
        .dir(&repo)
        .run();
    assert_eq!(init.code, 0, "{init:?}");
    assert!(
        init.out.contains("written; edit it, then run: "),
        "{init:?}"
    );
    let written = fs::read_to_string(repo.join(FILE)).unwrap();
    assert_eq!(written, tokendealer::project::EXAMPLE);
    let check = bench.call(&["config", "check"]).dir(&repo).run();
    assert_eq!(check.code, 0, "{check:?}");
    let report = lines(&check.out);
    assert!(
        report
            .last()
            .unwrap()
            .ends_with(&format!("{} applies", file_end())),
        "{check:?}"
    );
}

#[test]
fn config_init_project_refuses_to_write_over_a_file() {
    let bench = Bench::standard();
    let repo = bench.dir("elsewhere/repo");
    project_file(&repo, "# mine\n");
    let init = bench
        .call(&["config", "init", "--project"])
        .dir(&repo)
        .run();
    assert_eq!(init.code, 4, "{init:?}");
    assert!(
        init.err
            .contains("is there already and is not written over"),
        "{init:?}"
    );
    assert_eq!(fs::read_to_string(repo.join(FILE)).unwrap(), "# mine\n");
}

#[test]
fn config_check_names_the_file_that_applies_in_the_current_directory() {
    let bench = Bench::standard();
    let repo = bench.dir("elsewhere/repo");
    project_file(
        &repo,
        "profile = \"work\"\n[settings]\non_mismatch = \"handover\"\n",
    );
    let deep = bench.dir("elsewhere/repo/src");
    let check = bench.call(&["config", "check"]).dir(&deep).run();
    let report = lines(&check.out);
    let at = report
        .iter()
        .position(|line| line.starts_with("project file: "))
        .unwrap();
    assert!(
        report[at].ends_with(&format!("{} applies", file_end())),
        "{check:?}"
    );
    assert_eq!(
        report[at + 1..],
        ["  profile = work", "  on_mismatch = handover"]
    );
}

#[test]
fn config_check_fails_for_a_file_with_a_key_it_may_not_have() {
    let bench = Bench::standard();
    let repo = bench.dir("elsewhere/repo");
    project_file(&repo, "[settings]\n\n[settings.texts]\nask = \"Example\"\n");
    let check = bench.call(&["config", "check"]).dir(&repo).run();
    assert_eq!(check.code, 4, "{check:?}");
    assert!(check.out.contains("line 3: unknown key"), "{check:?}");
    assert!(check.err.contains("line 3: unknown key"), "{check:?}");
}

#[test]
fn doctor_says_which_project_file_applies() {
    let bench = Bench::standard();
    let repo = bench.dir("elsewhere/repo");
    project_file(&repo, "[settings]\nbrief = false\n");
    let doctor = bench.call(&["doctor"]).dir(&repo).run();
    let said = lines(&doctor.out)
        .into_iter()
        .find(|line| line.contains("the project file "))
        .unwrap();
    assert!(said.starts_with("ok the project file "), "{doctor:?}");
    assert!(said.ends_with("applies: brief = false"), "{doctor:?}");
}

#[test]
fn doctor_fails_for_a_project_file_that_is_not_valid() {
    let bench = Bench::standard();
    let repo = bench.dir("elsewhere/repo");
    project_file(&repo, "pot = 1\n");
    let doctor = bench.call(&["doctor"]).dir(&repo).run();
    assert_eq!(doctor.code, 1, "{doctor:?}");
    assert!(doctor.out.contains("!! the project file "), "{doctor:?}");
}

#[test]
fn a_hook_takes_the_profile_from_the_project_file() {
    let bench = Bench::new("brief = false", POTS);
    let repo = bench.dir("elsewhere/repo");
    project_file(&bench.dir("elsewhere"), "profile = \"work\"\n");
    let ran = bench.hook(Client::Claude, Event::Prompt, &repo, "Example prompt");
    let context = context_of(&ran);
    assert!(
        context.contains("which the profile work (named by "),
        "{context}"
    );
    assert!(
        context.contains(&format!("{}) may not use", file_end())),
        "{context}"
    );
}

#[test]
fn a_rule_in_the_configuration_beats_the_profile_of_the_project_file() {
    let bench = Bench::new("brief = false", POTS);
    let repo = bench.dir("work/repo");
    project_file(&bench.dir("work"), "profile = \"private\"\n");
    let ran = bench.hook(Client::Claude, Event::Prompt, &repo, "Example prompt");
    // Claude Code draws from the pot of `private`, so under the rule's
    // profile `work` it is a mismatch.
    assert!(
        context_of(&ran).contains("(directory matches ~/work/*)"),
        "{ran:?}"
    );
}

#[test]
fn a_project_file_can_switch_a_tree_to_handover_and_the_rest_stays_as_it_was() {
    let bench = Bench::new("brief = false", POTS);
    let tree = bench.dir("work/handover");
    project_file(&tree, "[settings]\non_mismatch = \"handover\"\n");
    let inside = bench.dir("work/handover/src");
    let beside = bench.dir("work/beside");
    let refused = bench.hook(Client::Claude, Event::Tool, &inside, "ls");
    let output = &refused.json()["hookSpecificOutput"];
    assert_eq!(output["permissionDecision"], json!("deny"), "{refused:?}");
    let allowed = bench.hook(Client::Claude, Event::Tool, &beside, "ls");
    assert_eq!((allowed.out.as_str(), allowed.code), ("", 0), "{allowed:?}");
}

/// A project file that raises `on_mismatch` above a global `warn` denies the
/// Claude Code tool call of a session on a pot outside its profile, and
/// leaves a tree beside it with the warning alone.
fn assert_project_denies_a_mismatched_tool_call(level: &str) {
    let bench = Bench::new("on_mismatch = \"warn\"\nbrief = false", POTS);
    let tree = bench.dir("work/tree");
    project_file(&tree, &format!("[settings]\non_mismatch = \"{level}\"\n"));
    let inside = bench.dir("work/tree/src");
    let beside = bench.dir("work/beside");
    let refused = bench.hook(Client::Claude, Event::Tool, &inside, "ls");
    let output = &refused.json()["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], json!("PreToolUse"), "{refused:?}");
    assert_eq!(output["permissionDecision"], json!("deny"), "{refused:?}");
    let allowed = bench.hook(Client::Claude, Event::Tool, &beside, "ls");
    assert_eq!((allowed.out.as_str(), allowed.code), ("", 0), "{allowed:?}");
}

#[test]
fn a_project_block_denies_a_mismatched_claude_tool_call_under_a_global_warn() {
    assert_project_denies_a_mismatched_tool_call("block");
}

#[test]
fn a_project_handover_denies_a_mismatched_claude_tool_call_under_a_global_warn() {
    assert_project_denies_a_mismatched_tool_call("handover");
}

#[test]
fn a_project_file_that_is_not_valid_does_not_stand_in_the_way_of_a_hook() {
    let bench = Bench::new("brief = false", POTS);
    let repo = bench.dir("work/repo");
    project_file(&repo, "[settings]\non_mismatch = \"block\"\ntexts = 1\n");
    let ran = bench.hook(Client::Claude, Event::Prompt, &repo, "Example prompt");
    assert_eq!(ran.code, 0, "{ran:?}");
    // The warning of the configuration, not the refusal the file asked for.
    assert!(context_of(&ran).contains("may not use"), "{ran:?}");
    assert!(!ran.out.contains("\"decision\""), "{ran:?}");
}

#[cfg(unix)]
#[test]
fn a_project_file_that_others_can_write_is_not_read() {
    use std::os::unix::fs::PermissionsExt;
    let bench = Bench::new("brief = false", POTS);
    let repo = bench.dir("work/repo");
    let file = project_file(&repo, "[settings]\non_mismatch = \"block\"\n");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
    let ran = bench.hook(Client::Claude, Event::Prompt, &repo, "Example prompt");
    assert!(!ran.out.contains("\"decision\""), "{ran:?}");
    let check = bench.call(&["config", "check"]).dir(&repo).run();
    assert!(
        check
            .out
            .contains("is not read: group or others may write to it"),
        "{check:?}"
    );
    let doctor = bench.call(&["doctor"]).dir(&repo).run();
    assert!(doctor.out.contains("-- the project file "), "{doctor:?}");
}

#[test]
fn profile_show_and_status_use_the_profile_of_the_project_file() {
    let bench = Bench::standard();
    let repo = bench.dir("elsewhere/repo");
    project_file(&bench.dir("elsewhere"), "profile = \"private\"\n");
    let shown = bench.call(&["profile", "show"]).dir(&repo).run();
    assert_eq!(shown.code, 0, "{shown:?}");
    assert!(shown.out.starts_with("private"), "{shown:?}");
    assert!(shown.out.contains("named by "), "{shown:?}");
    let status = bench.call(&["status", "--json"]).dir(&repo).run();
    assert_eq!(
        status.json()["profile"]["name"],
        json!("private"),
        "{status:?}"
    );
}

#[test]
fn run_refuses_a_task_a_project_file_has_lowered_the_mode_for() {
    let bench = Bench::new("max_mode = \"write\"", POTS);
    let repo = bench.dir("work/repo");
    project_file(&repo, "[settings]\nmax_mode = \"read\"\n");
    let ran = bench
        .call(&["run", "--mode", "write", "--", "Example task"])
        .dir(&repo)
        .run();
    assert_eq!((ran.code, ran.out.as_str()), (3, ""), "{ran:?}");
    assert!(
        ran.err
            .contains("the mode write is above settings.max_mode, which is read"),
        "{ran:?}"
    );
}

#[test]
fn run_refuses_for_a_project_file_that_raises_the_mode() {
    let bench = Bench::standard();
    let repo = bench.dir("work/repo");
    project_file(&repo, "[settings]\nmax_mode = \"full\"\n");
    let ran = bench.call(&["run", "--", "Example task"]).dir(&repo).run();
    assert_eq!((ran.code, ran.out.as_str()), (4, ""), "{ran:?}");
    assert!(ran.err.contains("only lower it"), "{ran:?}");
}

#[cfg(unix)]
#[test]
fn config_check_and_doctor_fail_for_a_file_of_its_own_that_cannot_be_opened() {
    use std::os::unix::fs::PermissionsExt;
    let bench = Bench::standard();
    let repo = bench.dir("elsewhere/repo");
    let file = project_file(&repo, "[settings]\nmax_mode = \"read\"\n");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o200)).unwrap();
    if fs::File::open(&file).is_ok() {
        // Root opens everything.
        return;
    }
    let check = bench.call(&["config", "check"]).dir(&repo).run();
    assert_eq!(check.code, 4, "{check:?}");
    assert!(
        check.out.contains("cannot be opened by its owner"),
        "{check:?}"
    );
    assert!(
        check.err.contains("run does not go on without it"),
        "{check:?}"
    );
    let doctor = bench.call(&["doctor"]).dir(&repo).run();
    assert_eq!(doctor.code, 1, "{doctor:?}");
    assert!(doctor.out.contains("!! the project file "), "{doctor:?}");
    assert!(
        doctor.out.contains("run refuses until it can be"),
        "{doctor:?}"
    );
}

#[cfg(unix)]
#[test]
fn config_check_and_doctor_only_note_a_file_that_others_can_write() {
    use std::os::unix::fs::PermissionsExt;
    let bench = Bench::standard();
    let repo = bench.dir("elsewhere/repo");
    let file = project_file(&repo, "[settings]\nmax_mode = \"read\"\n");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
    let check = bench.call(&["config", "check"]).dir(&repo).run();
    assert_eq!(check.code, 0, "{check:?}");
    assert!(
        check.out.contains("group or others may write to it"),
        "{check:?}"
    );
    let doctor = bench.call(&["doctor"]).dir(&repo).run();
    assert!(!doctor.out.contains("!! the project file "), "{doctor:?}");
}

#[test]
fn a_project_that_blocks_unknown_profiles_refuses_a_claude_tool_call_the_global_setting_lets_pass()
{
    // The whole way: the PreToolUse payload of Claude Code, its event, the
    // settings of the session's directory, and the answer a hook gives.
    let bench = Bench::new("brief = false\nunknown_profile = \"ignore\"", POTS);
    let repo = bench.dir("elsewhere/repo");
    let beside = bench.dir("elsewhere/beside");
    project_file(&repo, "[settings]\nunknown_profile = \"block\"\n");
    let refused = bench.hook(Client::Claude, Event::Tool, &repo, "ls");
    let output = &refused.json()["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], json!("PreToolUse"), "{refused:?}");
    assert_eq!(output["permissionDecision"], json!("deny"), "{refused:?}");
    let reason = output["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.starts_with("tokendealer: "), "{reason}");
    let left_alone = bench.hook(Client::Claude, Event::Tool, &beside, "ls");
    assert_eq!(
        (left_alone.out.as_str(), left_alone.code),
        ("", 0),
        "{left_alone:?}"
    );
}
